//! Сервер MCP: агенты (Claude Code, Claude Desktop, Cursor…) делают через него то же, что человек
//! через меню значка, - смотрят состояние машин и кластеров, журналы, файлы, поды.
//!
//! Запускает его сам клиент агента: `tray-remote-control-settings --mcp`; разговор идёт строками
//! JSON-RPC через ввод и вывод процесса, порт не открывается. Доступ складывается из трёх правил:
//! общий выключатель (`agents::enabled_for`, пункт меню значка; он включается для одного файла
//! настроек), уровень `mcp` у машины или кластера (`read` / `act`, по умолчанию нет никакого) и
//! того, чего у агентов нет никогда (инструментов питания машины, команд на этом компьютере, ключей
//! и kubeconfig этого компьютера). Каждый вызов записывается в журнал агентов.
//! Настройки перечитываются при каждом вызове: изменения в окне настроек действуют сразу.

use crate::config::{Access, Cluster, Config, Machine};
use crate::{agents, files, kube, platform, poll, ssh};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Версия протокола MCP, которую сервер знает; клиенту отвечаем его же версией, если она из этих.
const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
/// Самый большой ответ инструмента агенту.
const MAX_TEXT: usize = 1 << 20;

type Slot = Arc<Mutex<Option<kube::Socks>>>;

pub struct Server {
    cfg_file: PathBuf,
    /// Прокси через машины для кластеров с `via`: живут, пока живёт сервер.
    socks: HashMap<String, Slot>,
}

/// Ошибка инструмента: текст для агента.
type Res = Result<Value, String>;

fn arg<'a>(a: &'a Value, k: &str) -> &'a str {
    a[k].as_str().unwrap_or("").trim()
}

fn need(a: &Value, k: &str) -> Result<String, String> {
    let v = arg(a, k);
    if v.is_empty() {
        Err(format!("the argument \"{k}\" is required"))
    } else {
        Ok(v.to_string())
    }
}

fn level_name(a: Access) -> &'static str {
    match a {
        Access::None => "none",
        Access::Read => "read",
        Access::Act => "act",
    }
}

impl Server {
    pub fn new(cfg_file: &str) -> Server {
        Server { cfg_file: PathBuf::from(cfg_file), socks: HashMap::new() }
    }

    fn config(&self) -> Config {
        crate::config::load(&self.cfg_file, false)
    }

    /// Файл настроек ssh: общий со значком - только для его же файла настроек; для другого файла
    /// настроек - свой, чтобы не переписывать то, чем пользуется значок.
    fn ssh_cfg(&self, c: &Config) -> Result<PathBuf, String> {
        let default = std::fs::canonicalize(platform::config_file()).ok();
        if default.is_some() && default == std::fs::canonicalize(&self.cfg_file).ok() {
            return ssh::write_config(c).map_err(|e| e.to_string());
        }
        let file = ssh::config_path().with_file_name("ssh_config.mcp");
        std::fs::write(&file, ssh::build_config(c, &file)).map_err(|e| e.to_string())?;
        Ok(file)
    }

    /// Запись по имени: сперва точное имя, потом без учёта регистра или по названию, но только
    /// если такая одна - иначе действие могло бы уйти не на ту машину.
    fn find<'a, T>(list: &'a [T], name: &str, id: impl Fn(&T) -> &str, label: impl Fn(&T) -> &str) -> Result<Option<&'a T>, String> {
        if let Some(x) = list.iter().find(|x| id(x) == name) {
            return Ok(Some(x));
        }
        let all: Vec<&T> = list.iter().filter(|x| id(x).eq_ignore_ascii_case(name) || label(x).eq_ignore_ascii_case(name)).collect();
        match all.len() {
            0 => Ok(None),
            1 => Ok(Some(all[0])),
            _ => Err(format!("\"{name}\" matches several entries; use the exact name from list_targets")),
        }
    }

    /// Машина по имени, если агентам разрешено с ней хотя бы `want`.
    fn machine<'a>(&self, c: &'a Config, name: &str, want: Access) -> Result<&'a Machine, String> {
        let m = Self::find(&c.machines, name, |m| &m.id, |m| &m.label)?.ok_or_else(|| format!("there is no machine \"{name}\"; call list_targets"))?;
        if m.mcp == Access::None {
            return Err(format!("machine \"{}\" is not open to agents: the person can set \"Agent access\" for it in the settings window", m.id));
        }
        if want == Access::Act && m.mcp != Access::Act {
            return Err(format!("machine \"{}\" is open to agents for reading only", m.id));
        }
        Ok(m)
    }

    /// Кластер по имени и порт прокси, если вход через машину.
    fn cluster(&mut self, c: &Config, name: &str, want: Access) -> Result<(Cluster, Option<u16>), String> {
        let k = Self::find(&c.clusters, name, |k| &k.id, |k| &k.label)?.cloned().ok_or_else(|| format!("there is no cluster \"{name}\"; call list_targets"))?;
        if k.mcp == Access::None {
            return Err(format!("cluster \"{}\" is not open to agents: the person can set \"Agent access\" for it in the settings window", k.id));
        }
        if want == Access::Act && k.mcp != Access::Act {
            return Err(format!("cluster \"{}\" is open to agents for reading only", k.id));
        }
        let port = match c.machines.iter().find(|m| m.id == k.via && !m.local) {
            Some(m) => {
                let ssh_cfg = self.ssh_cfg(c)?;
                let slot = self.socks.entry(m.alias()).or_insert_with(|| Arc::new(Mutex::new(None))).clone();
                Some(kube::ensure(&slot, &ssh_cfg, &m.alias())?)
            }
            None => None,
        };
        Ok((k, port))
    }

    fn remote(&self, c: &Config, m: &Machine) -> Result<files::Remote, String> {
        if m.local {
            return Err("this tool works with remote machines, not with this computer".into());
        }
        let ssh_cfg = self.ssh_cfg(c)?;
        Ok(files::Remote { ssh_cfg, alias: m.alias(), pod: None })
    }

    // ------------------------------------------------------------ инструменты

    fn list_targets(&self) -> Res {
        let c = self.config();
        let open = |id: &str| c.machines.iter().any(|m| m.id == id && m.mcp != Access::None);
        let machines: Vec<Value> = c
            .machines
            .iter()
            .filter(|m| m.mcp != Access::None)
            .map(|m| {
                json!({
                    "name": m.id, "label": m.label, "access": level_name(m.mcp), "this_computer": m.local,
                    "via": if m.jump.is_empty() { Value::Null } else if open(&m.jump) { json!(m.jump) } else { json!("(a machine not open to agents)") },
                    "docker": m.docker,
                    "services": m.services.iter().map(|s| json!({ "name": s.id, "label": s.label })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let clusters: Vec<Value> = c
            .clusters
            .iter()
            .filter(|k| k.mcp != Access::None)
            .map(|k| {
                json!({
                    "name": k.id, "label": k.label, "access": level_name(k.mcp),
                    "via": if k.via.is_empty() { Value::Null } else if open(&k.via) { json!(k.via) } else { json!("(a machine not open to agents)") },
                    "namespaces": match &k.only { None => json!("all"), Some(l) => json!(l.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>()) },
                })
            })
            .collect();
        let hidden = c.machines.iter().filter(|m| m.mcp == Access::None).count() + c.clusters.iter().filter(|k| k.mcp == Access::None).count();
        Ok(json!({ "machines": machines, "clusters": clusters, "not_open_to_agents": hidden }))
    }

    fn machine_status(&self, a: &Value) -> Res {
        let c = self.config();
        let m = self.machine(&c, &need(a, "machine")?, Access::Read)?;
        let out = if m.local {
            match poll::local_command(m) {
                Some((program, args)) => ssh::run_program(&program, &args, Duration::from_secs(25)),
                None => ssh::Output { code: 0, out: String::new(), err: String::new() },
            }
        } else {
            let ssh_cfg = self.ssh_cfg(&c)?;
            let args = ssh::script_args(&ssh_cfg, m, &poll::script(m)).ok_or("the poll script could not be built")?;
            ssh::run_program(&ssh::exe(), &args, Duration::from_secs(25))
        };
        let st = if m.local && cfg!(windows) { Some(poll::local_windows(m, out.code, &out.out, &out.err, None)) } else { poll::parse(&out.out, m, None) };
        let Some(st) = st else {
            return Err(if out.err.is_empty() { format!("unexpected answer from the machine (code {})", out.code) } else { ssh::explain(&out.err) });
        };
        let services: Vec<Value> = m
            .services
            .iter()
            .map(|s| {
                let (state, ip) = match st.services.get(&s.id) {
                    Some(x) => (
                        match x.state {
                            poll::SvcState::On => "on",
                            poll::SvcState::Starting => "connecting",
                            poll::SvcState::Off => "off",
                        },
                        x.ip.clone(),
                    ),
                    None => ("unknown", String::new()),
                };
                json!({ "name": s.id, "label": s.label, "state": state, "address": ip })
            })
            .collect();
        let containers = st.containers.as_ref().map(|l| l.iter().map(|x| json!({ "name": x.name, "image": x.image, "state": x.state, "status": x.status })).collect::<Vec<_>>());
        Ok(json!({
            "machine": m.id, "host_name": st.name, "os": st.os, "cpus": st.cpus,
            "load_average_1m": if st.has_load { json!(st.load1) } else { Value::Null },
            "memory_gb": { "total": st.mem_gb, "free": st.mem_free_gb },
            "disk_gb": { "label": st.disk_label, "total": st.disk_gb, "free": st.disk_free_gb, "used_percent": st.root_used_pct },
            "uptime_seconds": st.uptime_s,
            "services": services,
            "containers": containers,
            "docker_error": if st.docker_error.is_empty() { Value::Null } else { json!(st.docker_error) },
        }))
    }

    fn list_dir(&self, a: &Value) -> Res {
        let c = self.config();
        let m = self.machine(&c, &need(a, "machine")?, Access::Read)?;
        let r = self.remote(&c, m)?;
        let path = if arg(a, "path").is_empty() { "~" } else { arg(a, "path") };
        let path = path.to_string();
        let (real, entries) = bounded(60, move || files::list(&r, &path))?;
        let list: Vec<Value> = entries
            .iter()
            .take(2000)
            .map(|e| json!({ "name": e.name, "type": match e.kind { 'd' => "dir", 'f' => "file", _ => "other" }, "size": e.size, "modified_unix": e.mtime }))
            .collect();
        Ok(json!({ "path": real, "entries": list, "total": entries.len() }))
    }

    fn read_file(&self, a: &Value) -> Res {
        let c = self.config();
        let m = self.machine(&c, &need(a, "machine")?, Access::Read)?;
        let r = self.remote(&c, m)?;
        let path = need(a, "path")?;
        let limit = a["max_bytes"].as_u64().unwrap_or(100_000).clamp(1, MAX_TEXT as u64) as usize;
        // с машины идёт только начало файла, и только обычного: ни /dev/zero, ни многогигабайтный
        // журнал не попадают ни на диск, ни в память этого компьютера
        let p = path.clone();
        let (size, bytes) = bounded(60, move || files::read_head(&r, &p, limit))?;
        if bytes.iter().take(8192).any(|b| *b == 0) {
            return Ok(json!({ "path": path, "size": size, "binary": true }));
        }
        Ok(json!({ "path": path, "size": size, "truncated": size > bytes.len() as u64, "text": String::from_utf8_lossy(&bytes) }))
    }

    fn container_logs(&self, a: &Value) -> Res {
        let c = self.config();
        let m = self.machine(&c, &need(a, "machine")?, Access::Read)?;
        let name = need(a, "container")?;
        if !crate::config::safe_container(&name) {
            return Err("invalid container name".into());
        }
        if !m.docker {
            return Err(format!("Docker is not enabled for machine \"{}\"", m.id));
        }
        let tail = a["tail"].as_u64().unwrap_or(200).clamp(1, 5000);
        let line = format!("docker logs --tail {tail} {name} 2>&1");
        let out = if m.local {
            let mut cmd = Command::new("docker");
            cmd.args(["logs", "--tail", &tail.to_string(), &name]);
            ssh::quiet(&mut cmd);
            ssh::run_limited(cmd, Duration::from_secs(30), MAX_TEXT)
        } else {
            let ssh_cfg = self.ssh_cfg(&c)?;
            let mut cmd = Command::new(ssh::exe());
            cmd.args(ssh::command_args(&ssh_cfg, m, &line));
            ssh::quiet(&mut cmd);
            ssh::run_limited(cmd, Duration::from_secs(30), MAX_TEXT)
        };
        if out.code != 0 {
            return Err(if out.out.trim().is_empty() { ssh::explain(&out.err) } else { ssh::first_line(&out.out) });
        }
        Ok(json!({ "machine": m.id, "container": name, "logs": format!("{}{}", out.out, out.err) }))
    }

    /// Подходит ли имя объекта (рабочей нагрузки, пода, ReplicaSet) под фильтры подов пространства
    /// имён: фильтр shop-app-* пропускает и сам Deployment shop-app.
    fn in_filters(k: &Cluster, ns: &str, name: &str) -> bool {
        match k.only.as_ref().and_then(|l| l.iter().find(|(n, _)| n == ns)) {
            Some((_, pats)) if !pats.is_empty() => pats.iter().any(|p| kube::glob(p, name) || kube::glob(p, &format!("{name}-"))),
            _ => true,
        }
    }

    /// Пространство имён: допустимое и открытое в настройках кластера.
    fn namespace(k: &Cluster, ns: &str) -> Result<(), String> {
        if !kube::label_ok(ns) {
            return Err("invalid namespace".into());
        }
        if let Some(list) = &k.only {
            if !list.iter().any(|(n, _)| n == ns) {
                return Err(format!("namespace \"{ns}\" is not among the namespaces chosen for cluster \"{}\"", k.id));
            }
        }
        Ok(())
    }

    fn cluster_pods(&mut self, a: &Value) -> Res {
        let c = self.config();
        let (k, port) = self.cluster(&c, &need(a, "cluster")?, Access::Read)?;
        let ns = arg(a, "namespace").to_string();
        if !ns.is_empty() {
            Self::namespace(&k, &ns)?;
        }
        let answer = kube::poll(&k, port)?;
        let now = kube::now();
        let pods: Vec<Value> = answer
            .pods
            .iter()
            .filter(|p| ns.is_empty() || p.ns == ns)
            .map(|p| json!({ "namespace": p.ns, "name": p.name, "status": p.status, "ready": format!("{}/{}", p.ready.0, p.ready.1), "restarts": p.restarts, "age": kube::age(p.created, now), "node": p.node, "containers": p.containers }))
            .collect();
        Ok(json!({ "cluster": k.id, "pods": pods, "warnings": answer.warnings }))
    }

    fn cluster_workloads(&mut self, a: &Value) -> Res {
        let c = self.config();
        let (k, port) = self.cluster(&c, &need(a, "cluster")?, Access::Read)?;
        let ns = need(a, "namespace")?;
        Self::namespace(&k, &ns)?;
        let out = kube::run(&k, port, &["get".into(), "deployments,statefulsets,daemonsets".into(), "-n".into(), ns.clone(), "-o".into(), "json".into(), "--request-timeout=20s".into()], Duration::from_secs(30));
        if out.code != 0 {
            return Err(kube::explain(if out.err.is_empty() { &out.out } else { &out.err }));
        }
        let v: Value = serde_json::from_str(&out.out).map_err(|_| "unexpected answer from the cluster".to_string())?;
        let n = |x: &Value| x.as_u64().unwrap_or(0);
        let list: Vec<Value> = v["items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter(|w| Self::in_filters(&k, &ns, w["metadata"]["name"].as_str().unwrap_or("")))
                    .take(500)
                    .map(|w| {
                        let kind = w["kind"].as_str().unwrap_or("");
                        let st = &w["status"];
                        let (desired, ready, updated, available) = if kind == "DaemonSet" {
                            (n(&st["desiredNumberScheduled"]), n(&st["numberReady"]), n(&st["updatedNumberScheduled"]), n(&st["numberAvailable"]))
                        } else {
                            (w["spec"]["replicas"].as_u64().unwrap_or(1), n(&st["readyReplicas"]), n(&st["updatedReplicas"]), n(&st["availableReplicas"]))
                        };
                        let observed = n(&st["observedGeneration"]) >= n(&w["metadata"]["generation"]);
                        let progressing = st["conditions"].as_array().and_then(|l| l.iter().find(|c| c["type"] == "Progressing")).map(|c| json!({ "status": c["status"], "reason": c["reason"], "message": c["message"], "last_update": c["lastUpdateTime"] }));
                        let images: Vec<Value> = w["spec"]["template"]["spec"]["containers"].as_array().map(|cs| cs.iter().map(|c| json!({ "container": c["name"], "image": c["image"] })).collect()).unwrap_or_default();
                        json!({
                            "kind": kind, "name": w["metadata"]["name"], "replicas_desired": desired, "ready": ready, "updated": updated, "available": available,
                            "rollout_complete": observed && updated == desired && ready == desired && available == desired,
                            "progressing": progressing, "images": images, "created": w["metadata"]["creationTimestamp"],
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(json!({ "cluster": k.id, "namespace": ns, "workloads": list }))
    }

    fn pod_logs(&mut self, a: &Value) -> Res {
        let c = self.config();
        let (k, port) = self.cluster(&c, &need(a, "cluster")?, Access::Read)?;
        let ns = need(a, "namespace")?;
        Self::namespace(&k, &ns)?;
        let want = need(a, "pod")?;
        if !kube::pattern_ok(&want) {
            return Err("invalid pod name or filter".into());
        }
        let pods = kube::poll(&k, port)?.pods;
        let found: Vec<&kube::Pod> = pods.iter().filter(|p| p.ns == ns && kube::glob(&want, &p.name)).collect();
        let pod = found.iter().find(|p| p.status == "Running").or(found.first()).copied().ok_or_else(|| format!("no pod \"{want}\" in namespace \"{ns}\" among the pods shown for this cluster"))?;
        let container = if arg(a, "container").is_empty() { pod.containers.first().cloned().unwrap_or_default() } else { arg(a, "container").to_string() };
        if !pod.containers.contains(&container) {
            return Err(format!("pod {} has no container \"{container}\"; containers: {}", pod.name, pod.containers.join(", ")));
        }
        let tail = a["tail"].as_u64().unwrap_or(200).clamp(1, 5000);
        let mut args = vec!["logs".to_string(), format!("--tail={tail}"), "-n".into(), ns.clone(), pod.name.clone(), "-c".into(), container.clone(), "--request-timeout=20s".into()];
        if a["previous"].as_bool() == Some(true) {
            args.push("--previous".into());
        }
        let out = kube::run(&k, port, &args, Duration::from_secs(40));
        if out.code != 0 {
            return Err(kube::explain(if out.err.is_empty() { &out.out } else { &out.err }));
        }
        let others: Vec<&str> = found.iter().filter(|p| p.name != pod.name).map(|p| p.name.as_str()).collect();
        Ok(json!({ "cluster": k.id, "namespace": ns, "pod": pod.name, "container": container, "other_matching_pods": others, "logs": out.out }))
    }

    fn cluster_events(&mut self, a: &Value) -> Res {
        let c = self.config();
        let (k, port) = self.cluster(&c, &need(a, "cluster")?, Access::Read)?;
        let ns = need(a, "namespace")?;
        Self::namespace(&k, &ns)?;
        let limit = a["limit"].as_u64().unwrap_or(50).clamp(1, 500) as usize;
        let out = kube::run(&k, port, &["get".into(), "events".into(), "-n".into(), ns.clone(), "-o".into(), "json".into(), "--request-timeout=20s".into()], Duration::from_secs(30));
        if out.code != 0 {
            return Err(kube::explain(if out.err.is_empty() { &out.out } else { &out.err }));
        }
        let v: Value = serde_json::from_str(&out.out).map_err(|_| "unexpected answer from the cluster".to_string())?;
        let when = |e: &Value| e["lastTimestamp"].as_str().or(e["eventTime"].as_str()).or(e["metadata"]["creationTimestamp"].as_str()).unwrap_or("").to_string();
        let mut list: Vec<&Value> = v["items"].as_array().map(|l| l.iter().filter(|e| Self::in_filters(&k, &ns, e["involvedObject"]["name"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
        list.sort_by_key(|e| std::cmp::Reverse(when(e)));
        let events: Vec<Value> = list
            .iter()
            .take(limit)
            .map(|e| json!({ "time": when(e), "type": e["type"], "reason": e["reason"], "object": format!("{}/{}", e["involvedObject"]["kind"].as_str().unwrap_or(""), e["involvedObject"]["name"].as_str().unwrap_or("")), "message": e["message"], "count": e["count"] }))
            .collect();
        Ok(json!({ "cluster": k.id, "namespace": ns, "events": events }))
    }

    // ------------------------------------------------------------ действия (уровень act)

    /// Сколько ждать команду: от агента, по умолчанию 2 минуты, не больше 15.
    fn timeout(a: &Value) -> Duration {
        Duration::from_secs(a["timeout_seconds"].as_u64().unwrap_or(120).clamp(5, 900))
    }

    fn ssh_command(c: &Config, m: &Machine, line: &str, timeout: Duration) -> Result<ssh::Output, String> {
        let ssh_cfg = ssh::write_config(c).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(ssh::exe());
        cmd.args(ssh::command_args(&ssh_cfg, m, line));
        ssh::quiet(&mut cmd);
        Ok(ssh::run_limited(cmd, timeout, MAX_TEXT))
    }

    fn run_command(&self, a: &Value) -> Res {
        let c = self.config();
        let m = self.machine(&c, &need(a, "machine")?, Access::Act)?;
        if m.local {
            return Err("commands run on remote machines only, not on this computer".into());
        }
        let command = need(a, "command")?;
        if command.len() > 8000 || command.contains('\0') {
            return Err("the command is too long or contains a NUL character".into());
        }
        // команда - как в терминале: её разбирает оболочка входа на машине; ввод закрыт, поэтому
        // sudo с паролем сразу откажет, а не повиснет
        let out = Self::ssh_command(&c, m, &command, Self::timeout(a))?;
        if out.code == 255 {
            return Err(ssh::explain(&out.err));
        }
        Ok(json!({ "machine": m.id, "exit_code": out.code, "stdout": out.out, "stderr": out.err, "timed_out": out.code == -1 }))
    }

    fn write_file(&self, a: &Value) -> Res {
        let c = self.config();
        let m = self.machine(&c, &need(a, "machine")?, Access::Act)?;
        let r = self.remote(&c, m)?;
        let path = need(a, "path")?;
        let content = a["content"].as_str().ok_or("the argument \"content\" is required")?;
        if content.len() > MAX_TEXT {
            return Err("the content is larger than 1 MB".into());
        }
        let (data, p) = (content.as_bytes().to_vec(), path.clone());
        bounded(120, move || files::upload_bytes(&r, data, &p))?;
        Ok(json!({ "machine": m.id, "path": path, "bytes": content.len() }))
    }

    fn container_action(&self, a: &Value) -> Res {
        let c = self.config();
        let m = self.machine(&c, &need(a, "machine")?, Access::Act)?;
        let name = need(a, "container")?;
        let action = need(a, "action")?;
        if !crate::config::safe_container(&name) {
            return Err("invalid container name".into());
        }
        if !["start", "stop", "restart"].contains(&action.as_str()) {
            return Err("action must be start, stop or restart".into());
        }
        if !m.docker {
            return Err(format!("Docker is not enabled for machine \"{}\"", m.id));
        }
        let out = if m.local {
            let mut cmd = Command::new("docker");
            cmd.args([action.as_str(), name.as_str()]);
            ssh::quiet(&mut cmd);
            ssh::run_limited(cmd, Duration::from_secs(120), MAX_TEXT)
        } else {
            Self::ssh_command(&c, m, &format!("docker {action} {name}"), Duration::from_secs(120))?
        };
        if out.code != 0 {
            return Err(if out.err.is_empty() { format!("docker exited with code {}", out.code) } else { ssh::explain(&out.err) });
        }
        Ok(json!({ "machine": m.id, "container": name, "action": action, "done": true }))
    }

    fn service_action(&self, a: &Value) -> Res {
        let c = self.config();
        let m = self.machine(&c, &need(a, "machine")?, Access::Act)?;
        if m.local {
            return Err("services are switched on remote machines only".into());
        }
        let id = need(a, "service")?;
        let action = need(a, "action")?;
        let svc = m.services.iter().find(|s| s.id == id).ok_or_else(|| format!("machine \"{}\" has no service \"{id}\" in the settings", m.id))?;
        let on = match action.as_str() {
            "on" => true,
            "off" => false,
            _ => return Err("action must be on or off".into()),
        };
        let ssh_cfg = self.ssh_cfg(&c)?;
        let gateway = c.machines.iter().any(|x| x.jump == m.id) || c.clusters.iter().any(|k| k.via == m.id);
        if !on && gateway && !svc.iface.is_empty() {
            return Err(format!("machine \"{}\" is the way to other machines or clusters; turning off \"{}\" could cut them off - only the person can do that from the tray menu", m.id, svc.label));
        }
        if !on && !svc.iface.is_empty() {
            // выключить сеть, через которую программа ходит на машину, - потерять машину: агентам нельзя
            let args = ssh::script_args(&ssh_cfg, m, &poll::script(m)).ok_or("the poll script could not be built")?;
            let st = poll::parse(&ssh::run_program(&ssh::exe(), &args, Duration::from_secs(25)).out, m, None);
            if st.map(|s| s.via_iface == svc.iface).unwrap_or(true) {
                return Err(format!("turning off \"{}\" would cut the connection to the machine (or its state is unknown); only the person can do that from the tray menu", svc.label));
            }
        }
        let script = if on { &svc.on } else { &svc.off }.replace("{SUDO}", "sudo -n");
        let args = ssh::script_args(&ssh_cfg, m, &script).ok_or("the service command could not be built")?;
        let out = ssh::run_program(&ssh::exe(), &args, Duration::from_secs(120));
        if out.code != 0 {
            let e = out.err.to_lowercase();
            if e.contains("password is required") || e.contains("a terminal is required") {
                return Err("sudo needs a password on this machine; agents cannot enter it - the person can switch the service from the tray menu".into());
            }
            return Err(if out.err.is_empty() { format!("the command exited with code {}", out.code) } else { ssh::explain(&out.err) });
        }
        Ok(json!({ "machine": m.id, "service": id, "action": action, "done": true }))
    }

    fn pod_exec(&mut self, a: &Value) -> Res {
        let c = self.config();
        let (k, port) = self.cluster(&c, &need(a, "cluster")?, Access::Act)?;
        let ns = need(a, "namespace")?;
        Self::namespace(&k, &ns)?;
        let want = need(a, "pod")?;
        if !kube::pattern_ok(&want) {
            return Err("invalid pod name or filter".into());
        }
        let command = need(a, "command")?;
        if command.len() > 8000 || command.contains('\0') {
            return Err("the command is too long or contains a NUL character".into());
        }
        let pods = kube::poll(&k, port)?.pods;
        let found: Vec<&kube::Pod> = pods.iter().filter(|p| p.ns == ns && kube::glob(&want, &p.name) && (p.status == "Running" || p.status == "NotReady")).collect();
        let pod = *found.first().ok_or_else(|| format!("no running pod \"{want}\" in namespace \"{ns}\" among the pods shown for this cluster"))?;
        let container = if arg(a, "container").is_empty() { pod.containers.first().cloned().unwrap_or_default() } else { arg(a, "container").to_string() };
        if !pod.containers.contains(&container) {
            return Err(format!("pod {} has no container \"{container}\"; containers: {}", pod.name, pod.containers.join(", ")));
        }
        let args: Vec<String> = ["exec", "-i", "-n", &ns, &pod.name, "-c", &container, "--", "sh", "-c", &command].iter().map(|x| x.to_string()).collect();
        let out = kube::run(&k, port, &args, Self::timeout(a));
        let lower = out.err.to_lowercase();
        if out.code != 0 && (lower.contains("unable to upgrade") || lower.contains("forbidden") || lower.contains("executable file not found") || lower.contains("unable to connect")) {
            return Err(kube::explain(&out.err));
        }
        let others: Vec<&str> = found.iter().skip(1).map(|p| p.name.as_str()).collect();
        Ok(json!({ "cluster": k.id, "namespace": ns, "pod": pod.name, "container": container, "other_matching_pods": others, "exit_code": out.code, "stdout": out.out, "stderr": out.err, "timed_out": out.code == -1 }))
    }

    // ------------------------------------------------------------ протокол

    fn tools() -> Value {
        let s = |props: Value, req: &[&str]| json!({ "type": "object", "properties": props, "required": req });
        let ro = json!({ "readOnlyHint": true, "openWorldHint": true });
        let act = json!({ "readOnlyHint": false, "destructiveHint": true, "openWorldHint": true });
        json!([
            { "name": "list_targets", "description": "Machines and Kubernetes clusters that the person opened to agents in Tray Remote Control, with the access level (read or act), jump/via machines, services and namespaces. Call this first.", "inputSchema": s(json!({}), &[]), "annotations": ro },
            { "name": "machine_status", "description": "State of a machine over SSH: OS, CPU, load, memory, disk, uptime, its configured services (on/off/connecting) and Docker containers.", "inputSchema": s(json!({ "machine": { "type": "string", "description": "machine name from list_targets" } }), &["machine"]), "annotations": ro },
            { "name": "list_dir", "description": "List a folder on a remote machine.", "inputSchema": s(json!({ "machine": { "type": "string" }, "path": { "type": "string", "description": "absolute path; empty or ~ = home folder" } }), &["machine"]), "annotations": ro },
            { "name": "read_file", "description": "Read a text file on a remote machine (up to max_bytes, default 100000, at most 1 MB). Binary files are reported, not returned.", "inputSchema": s(json!({ "machine": { "type": "string" }, "path": { "type": "string" }, "max_bytes": { "type": "integer" } }), &["machine", "path"]), "annotations": ro },
            { "name": "container_logs", "description": "Last lines of a Docker container's log on a machine.", "inputSchema": s(json!({ "machine": { "type": "string" }, "container": { "type": "string" }, "tail": { "type": "integer", "description": "lines, default 200, at most 5000" } }), &["machine", "container"]), "annotations": ro },
            { "name": "cluster_pods", "description": "Pods of a cluster (only the namespaces and pod filters the person chose): status as kubectl shows it, ready containers, restarts, age, node.", "inputSchema": s(json!({ "cluster": { "type": "string" }, "namespace": { "type": "string", "description": "optional: only this namespace" } }), &["cluster"]), "annotations": ro },
            { "name": "cluster_workloads", "description": "Deployments, StatefulSets and DaemonSets of a namespace: desired/ready/updated/available replicas, images, and rollout_complete - use it to tell whether a CI/CD rollout has finished.", "inputSchema": s(json!({ "cluster": { "type": "string" }, "namespace": { "type": "string" } }), &["cluster", "namespace"]), "annotations": ro },
            { "name": "pod_logs", "description": "Last lines of a pod container's log. pod may be an exact name or a filter with * (e.g. shop-app-*): pod names change on every deploy; a running match is preferred.", "inputSchema": s(json!({ "cluster": { "type": "string" }, "namespace": { "type": "string" }, "pod": { "type": "string" }, "container": { "type": "string", "description": "default: the first container" }, "tail": { "type": "integer" }, "previous": { "type": "boolean", "description": "log of the previous (crashed) container" } }), &["cluster", "namespace", "pod"]), "annotations": ro },
            { "name": "cluster_events", "description": "Recent Kubernetes events of a namespace, newest first (failed scheduling, image pulls, restarts, rollouts).", "inputSchema": s(json!({ "cluster": { "type": "string" }, "namespace": { "type": "string" }, "limit": { "type": "integer", "description": "default 50" } }), &["cluster", "namespace"]), "annotations": ro },
            { "name": "run_command", "description": "Run a shell command on a remote machine opened with access \"act\" (e.g. systemctl status nginx). Ask the person before destructive or production changes. Input is closed: use sudo -n; a password prompt fails instead of waiting. Returns exit code, stdout, stderr.", "inputSchema": s(json!({ "machine": { "type": "string" }, "command": { "type": "string" }, "timeout_seconds": { "type": "integer", "description": "default 120, at most 900" } }), &["machine", "command"]), "annotations": act },
            { "name": "write_file", "description": "Write (replace) a text file on a remote machine opened with access \"act\".", "inputSchema": s(json!({ "machine": { "type": "string" }, "path": { "type": "string", "description": "absolute path" }, "content": { "type": "string" } }), &["machine", "path", "content"]), "annotations": act },
            { "name": "container_action", "description": "Start, stop or restart a Docker container on a machine opened with access \"act\".", "inputSchema": s(json!({ "machine": { "type": "string" }, "container": { "type": "string" }, "action": { "type": "string", "enum": ["start", "stop", "restart"] } }), &["machine", "container", "action"]), "annotations": act },
            { "name": "service_action", "description": "Turn a service from the machine's settings on or off (machine with access \"act\"). Turning off the network the program reaches the machine (or other machines and clusters) through is refused.", "inputSchema": s(json!({ "machine": { "type": "string" }, "service": { "type": "string", "description": "service name from list_targets" }, "action": { "type": "string", "enum": ["on", "off"] } }), &["machine", "service", "action"]), "annotations": act },
            { "name": "pod_exec", "description": "Run a shell command inside a running pod container (cluster with access \"act\"), e.g. ls /app. Ask the person before destructive or production changes. pod may be a filter with * (e.g. shop-toolbox-*); the first running match is used.", "inputSchema": s(json!({ "cluster": { "type": "string" }, "namespace": { "type": "string" }, "pod": { "type": "string" }, "container": { "type": "string" }, "command": { "type": "string" }, "timeout_seconds": { "type": "integer", "description": "default 120, at most 900" } }), &["cluster", "namespace", "pod", "command"]), "annotations": act },
        ])
    }

    /// Вызов инструмента: проверка выключателя, выполнение, запись в журнал.
    fn call(&mut self, name: &str, a: &Value) -> Value {
        let target = [arg(a, "machine"), arg(a, "cluster"), arg(a, "namespace"), arg(a, "pod"), arg(a, "container"), arg(a, "path")].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" ");
        // что именно агент делал: команда или действие - в журнал
        let details = [arg(a, "action"), arg(a, "service"), arg(a, "command")].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" ");
        let acts = ["run_command", "write_file", "container_action", "service_action", "pod_exec"].contains(&name);
        let on = agents::enabled_for(&self.cfg_file);
        if on && acts {
            // действие записывается до выполнения: долгая или оборванная команда тоже видна
            agents::log(name, &target, "start", &details);
        }
        let res = if !on {
            Err("agent access is turned off in Tray Remote Control; the person can turn it on in the tray menu (Agent access (MCP))".to_string())
        } else {
            match name {
                "list_targets" => self.list_targets(),
                "machine_status" => self.machine_status(a),
                "list_dir" => self.list_dir(a),
                "read_file" => self.read_file(a),
                "container_logs" => self.container_logs(a),
                "cluster_pods" => self.cluster_pods(a),
                "cluster_workloads" => self.cluster_workloads(a),
                "pod_logs" => self.pod_logs(a),
                "cluster_events" => self.cluster_events(a),
                "run_command" => self.run_command(a),
                "write_file" => self.write_file(a),
                "container_action" => self.container_action(a),
                "service_action" => self.service_action(a),
                "pod_exec" => self.pod_exec(a),
                _ => Err(format!("unknown tool \"{name}\"")),
            }
        };
        match res {
            Ok(v) => {
                let outcome = match v["exit_code"].as_i64() {
                    Some(0) | None => "ok".to_string(),
                    Some(-1) => "timed out".to_string(),
                    Some(code) => format!("exit {code}"),
                };
                agents::log(name, &target, &outcome, &details);
                let mut text = serde_json::to_string_pretty(&v).unwrap_or_default();
                if text.len() > MAX_TEXT {
                    let mut end = MAX_TEXT;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.truncate(end);
                    text.push_str("\n… (cut: the answer was larger than 1 MB)");
                }
                json!({ "content": [{ "type": "text", "text": text }], "isError": false })
            }
            Err(e) => {
                agents::log(name, &target, &format!("error: {e}"), &details);
                json!({ "content": [{ "type": "text", "text": e }], "isError": true })
            }
        }
    }

    /// Ответ на одно сообщение клиента; `None` - ответа не нужно (уведомление).
    pub fn handle(&mut self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        // ответ клиента на наш запрос (у сервера их нет) - не сообщение для нас
        let Some(method) = msg["method"].as_str() else { return None };
        let result = match method {
            "initialize" => {
                let asked = msg["params"]["protocolVersion"].as_str().unwrap_or("");
                let version = if PROTOCOLS.contains(&asked) { asked } else { PROTOCOLS[0] };
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "tray-remote-control", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": "Tray Remote Control: Linux machines over SSH and Kubernetes clusters of this person. Call list_targets first: it shows what the person opened to agents and the access level (read or act); everything else is refused. There are no tools for machine power and none run commands on this computer; the keys and kubeconfig of this computer are never sent. On a remote machine, read can return any file the SSH user can read, and act can run anything that user can - ask the person before destructive or production changes. sudo works only without a password (sudo -n). Every call is written to the agent log the person can read from the tray menu.",
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": Self::tools() })),
            "tools/call" => {
                let p = &msg["params"];
                match p["name"].as_str() {
                    Some(name) => Ok(self.call(name, &p["arguments"])),
                    None => Err((-32602, "tools/call needs params.name".to_string())),
                }
            }
            m if m.starts_with("notifications/") => return None,
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        let id = id?; // уведомление без номера - без ответа
        Some(match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err((code, text)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text } }),
        })
    }
}

/// Выполняет работу в отдельном потоке и ждёт не дольше `secs`: зависший сетевой диск на машине
/// не должен вешать весь сервер.
fn bounded<T: Send + 'static>(secs: u64, f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(secs)).unwrap_or_else(|_| Err(format!("no answer within {secs} s")))
}

/// Цикл сервера: по сообщению JSON на строку, ответы - так же. Завершается, когда клиент
/// закрывает ввод.
pub fn run(cfg_file: &str) -> i32 {
    let mut server = Server::new(cfg_file);
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout().lock();
    loop {
        // строка не длиннее 4 МБ: длиннее - ошибка в ответ, а не память без предела
        let mut buf = Vec::new();
        match (&mut input).take(4 << 20).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if !buf.ends_with(b"\n") && buf.len() >= 4 << 20 {
            let mut rest = Vec::new();
            let _ = input.read_until(b'\n', &mut rest);
            let _ = writeln!(out, "{}", json!({ "jsonrpc": "2.0", "id": Value::Null, "error": { "code": -32600, "message": "message too large" } }));
            let _ = out.flush();
            continue;
        }
        let line = String::from_utf8_lossy(&buf);
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) if msg.is_object() => server.handle(&msg),
            _ => Some(json!({ "jsonrpc": "2.0", "id": Value::Null, "error": { "code": -32700, "message": "parse error" } })),
        };
        if let Some(r) = reply {
            if writeln!(out, "{r}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
    for slot in server.socks.values() {
        if let Ok(mut g) = slot.lock() {
            g.take();
        }
    }
    0
}
