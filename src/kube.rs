//! Кластеры Kubernetes: встроенный kubectl, проверка имён, разбор списка подов и вход в кластер
//! через машину (прокси SOCKS поверх ssh -D).
//!
//! kubectl лежит рядом с программой (его версия закреплена в packaging/kubectl.sha256) и запускается
//! без оболочки: аргументы передаются списком. Всё, что пришло от кластера и идёт дальше в командную
//! строку (пространство имён, под, контейнер), сначала проходит проверку по правилам Kubernetes.

pub use trc_core::kube::*;
use crate::config::Cluster;
use crate::ssh::{self, Output};
use serde_json::Value;
use std::io::Read;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- kubectl

/// Путь к встроенному kubectl: рядом с исполняемым файлом программы.
pub fn kubectl() -> PathBuf {
    std::env::current_exe().unwrap_or_default().with_file_name(if cfg!(windows) { "kubectl.exe" } else { "kubectl" })
}

/// Папка кэша kubectl: своя, чтобы не трогать ~/.kube пользователя.
fn cache_dir() -> PathBuf {
    ssh::config_path().with_file_name("kube-cache")
}

/// Адрес прокси для kubectl: запросы к серверу API идут через машину.
pub fn proxy_url(port: u16) -> String {
    format!("socks5://127.0.0.1:{port}")
}

/// Переменные окружения kubectl для входа через прокси; второй список - что убрать (исключения
/// из прокси у пользователя могли бы пустить запрос мимо машины).
pub fn proxy_env(port: Option<u16>) -> (Vec<(&'static str, String)>, Vec<&'static str>) {
    match port {
        Some(p) => {
            let url = proxy_url(p);
            (["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"].iter().map(|k| (*k, url.clone())).collect(), vec!["NO_PROXY", "no_proxy"])
        }
        None => (Vec::new(), Vec::new()),
    }
}

/// Общие аргументы: файл kubeconfig, контекст, свой кэш.
pub fn base_args(c: &Cluster) -> Vec<String> {
    let mut a = vec!["--kubeconfig".to_string(), c.kubeconfig.clone()];
    if !c.context.is_empty() {
        a.push("--context".into());
        a.push(c.context.clone());
    }
    a.push("--cache-dir".into());
    a.push(cache_dir().display().to_string());
    a
}

/// Команда kubectl без окна, с прокси, если вход через машину.
pub fn command(c: &Cluster, port: Option<u16>, args: &[String]) -> Command {
    let mut cmd = Command::new(kubectl());
    cmd.args(base_args(c)).args(args);
    let (set, unset) = proxy_env(port);
    for k in unset {
        cmd.env_remove(k);
    }
    for (k, v) in set {
        cmd.env(k, v);
    }
    ssh::quiet(&mut cmd);
    cmd
}

/// Выполняет kubectl и ждёт не дольше `timeout`.
pub fn run(c: &Cluster, port: Option<u16>, args: &[String], timeout: Duration) -> Output {
    if !kubectl().is_file() {
        return Output { code: -1, out: String::new(), err: tr!("kube.kubectl_was_not_found_next", v1 = kubectl().display()) };
    }
    ssh::run_limited(command(c, port, args), timeout, MAX_ANSWER)
}

// ---------------------------------------------------------------- имена

// ---------------------------------------------------------------- поды

/// Шаблон ответа kubectl: по строке на под, только поля, нужные меню. Полный JSON подов весит
/// мегабайты (на кластере из сотни подов - больше мегабайта), а его разбор каждые полминуты
/// раздувал память значка; эти строки в десятки раз меньше.
pub const POD_FIELDS: &str = r#"jsonpath={range .items[*]}{.metadata.namespace}{"\t"}{.metadata.name}{"\t"}{.metadata.deletionTimestamp}{"\t"}{.metadata.creationTimestamp}{"\t"}{.metadata.labels.pod-template-hash}{"\t"}{.metadata.ownerReferences[*].kind}{"\t"}{.metadata.ownerReferences[*].name}{"\t"}{.spec.nodeName}{"\t"}{.status.phase}{"\t"}{.status.reason}{"\t"}{.status.conditions[?(@.type=="Ready")].status}{"\t"}{range .spec.containers[*]}{.name}{","}{end}{"\t"}{range .spec.initContainers[*]}{.name}{"="}{.restartPolicy}{","}{end}{"\t"}{.status.containerStatuses}{"\t"}{.status.initContainerStatuses}{"\n"}{end}"#;

/// Разбирает ответ по шаблону `POD_FIELDS`: из каждой строки собирается маленький JSON пода с
/// теми же полями, что в полном ответе, и дальше работает тот же разбор.
pub fn parse_compact(text: &str) -> Result<Vec<Pod>, String> {
    if text.len() > MAX_ANSWER {
        return Err(crate::lang::t("kube.the_cluster_answer_is_too").into());
    }
    let mut pods = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()).take(MAX_PODS) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 15 {
            return Err(crate::lang::t("kube.unexpected_answer_from_the_cluster").into());
        }
        let list = |s: &str| -> Value { if s.trim().is_empty() { Value::Array(Vec::new()) } else { serde_json::from_str(s).unwrap_or(Value::Array(Vec::new())) } };
        let mut meta = serde_json::Map::new();
        meta.insert("namespace".into(), f[0].into());
        meta.insert("name".into(), f[1].into());
        if !f[2].is_empty() {
            meta.insert("deletionTimestamp".into(), f[2].into());
        }
        meta.insert("creationTimestamp".into(), f[3].into());
        meta.insert("labels".into(), serde_json::json!({ "pod-template-hash": f[4] }));
        // владельцев kubectl перечисляет через пробел; нужен первый
        let (kind, owner) = (f[5].split(' ').next().unwrap_or(""), f[6].split(' ').next().unwrap_or(""));
        meta.insert("ownerReferences".into(), if owner.is_empty() { serde_json::json!([]) } else { serde_json::json!([{ "kind": kind, "name": owner }]) });
        let containers: Vec<Value> = f[11].split(',').filter(|n| !n.is_empty()).map(|n| serde_json::json!({ "name": n })).collect();
        let inits: Vec<Value> = f[12].split(',').filter(|n| !n.is_empty()).map(|n| { let (name, policy) = n.split_once('=').unwrap_or((n, "")); serde_json::json!({ "name": name, "restartPolicy": policy }) }).collect();
        let conditions = if f[10].is_empty() { serde_json::json!([]) } else { serde_json::json!([{ "type": "Ready", "status": f[10] }]) };
        let p = serde_json::json!({
            "metadata": Value::Object(meta),
            "spec": { "nodeName": f[7], "containers": containers, "initContainers": inits },
            "status": { "phase": f[8], "reason": f[9], "conditions": conditions, "containerStatuses": list(f[13]), "initContainerStatuses": list(f[14]) },
        });
        if let Some(pod) = pod_from(&p) {
            pods.push(pod);
        }
    }
    pods.sort_by(|a, b| a.ns.cmp(&b.ns).then_with(|| a.name.cmp(&b.name)));
    Ok(pods)
}

/// Спрашивает у кластера поды: все сразу или по каждому выбранному пространству имён.
pub fn poll(c: &Cluster, port: Option<u16>) -> Result<Answer, String> {
    // ошибка: (запрет именно на это пространство имён, понятный текст)
    let ask = |ns: Option<&str>| -> Result<Vec<Pod>, (bool, String)> {
        let mut args: Vec<String> = vec!["get".into(), "pods".into()];
        match ns {
            Some(n) => {
                args.push("-n".into());
                args.push(n.into());
            }
            None => args.push("--all-namespaces".into()),
        }
        args.extend(["-o".into(), POD_FIELDS.into(), "--request-timeout=20s".into()]);
        let out = run(c, port, &args, Duration::from_secs(30));
        if out.code != 0 {
            let raw = if out.err.is_empty() { &out.out } else { &out.err };
            return Err((raw.to_lowercase().contains("forbidden"), explain(raw)));
        }
        parse_compact(&out.out).map_err(|e| (false, e))
    };
    let mut answer = Answer::default();
    match &c.only {
        None => {
            answer.pods = ask(None).map_err(|(denied, e)| if denied { tr!("kube.e_choose_the_namespaces_in", e = e) } else { e })?;
        }
        Some(list) => {
            for (ns, _) in list {
                match ask(Some(ns)) {
                    Ok(p) => answer.pods.extend(p),
                    Err((true, e)) => answer.warnings.push(format!("{ns}: {e}")),
                    // нет связи с кластером: остальные пространства имён спрашивать бесполезно
                    Err((false, e)) => return Err(e),
                }
            }
            if !list.is_empty() && answer.warnings.len() == list.len() {
                return Err(answer.warnings[0].clone());
            }
        }
    }
    if answer.pods.len() >= MAX_PODS {
        answer.warnings.push(tr!("kube.more_than_max_pods_pods", MAX_PODS = MAX_PODS));
    }
    answer.pods.retain(|p| wanted(c, p));
    Ok(answer)
}

/// Пространства имён из ответа `kubectl get namespaces -o name` (строки namespace/ИМЯ).
pub fn parse_namespaces(text: &str) -> Vec<String> {
    let mut v: Vec<String> = text.lines().filter_map(|l| l.trim().strip_prefix("namespace/")).filter(|n| label_ok(n)).map(String::from).collect();
    v.sort();
    v.dedup();
    v
}

/// Контексты из kubeconfig (`kubectl config get-contexts -o name`).
pub fn contexts(kubeconfig: &str) -> Result<(Vec<String>, String), String> {
    let probe = Cluster { kubeconfig: kubeconfig.into(), ..Default::default() };
    let out = run(&probe, None, &["config".into(), "get-contexts".into(), "-o".into(), "name".into()], Duration::from_secs(15));
    if out.code != 0 {
        return Err(explain(if out.err.is_empty() { &out.out } else { &out.err }));
    }
    let list: Vec<String> = out.out.lines().map(str::trim).filter(|l| context_ok(l)).map(String::from).collect();
    let cur = run(&probe, None, &["config".into(), "current-context".into()], Duration::from_secs(15));
    let current = cur.out.trim().to_string();
    Ok((list, if context_ok(&current) { current } else { String::new() }))
}

// ---------------------------------------------------------------- вход через машину

/// Последний порт прокси по имени машины в ssh: повторный запуск берёт его же, чтобы открытое окно
/// браузера продолжало работать. Пока порта не было, там лежит порт из настроек (`prefer_port`).
static LAST_PORT: std::sync::Mutex<Vec<(String, u16)>> = std::sync::Mutex::new(Vec::new());

/// Запоминает желаемый порт прокси машины `alias` (0 - любой свободный).
pub fn prefer_port(alias: &str, port: u16) {
    if let Ok(mut l) = LAST_PORT.lock() {
        l.retain(|(a, _)| a != alias);
        if port != 0 {
            l.push((alias.to_string(), port));
        }
    }
}

/// Закреплённые порты прокси по имени машины в ssh: у машины один порт навсегда, чтобы адрес,
/// вписанный в другие программы, работал и после перезапуска.
fn ports_file() -> PathBuf {
    ssh::config_path().with_file_name("proxy-ports.json")
}

fn saved_ports() -> serde_json::Map<String, Value> {
    std::fs::read_to_string(ports_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Свои порты для прокси: первый свободный из них, не закреплённый за другой машиной.
const PORTS: std::ops::RangeInclusive<u16> = 10800..=10999;

/// Порт прокси сменился, потому что прежний занят: (машина в ssh, был, стал). Забирает `take_moved`.
static MOVED: std::sync::Mutex<Vec<(String, u16, u16)>> = std::sync::Mutex::new(Vec::new());

/// Смены порта с прошлого вызова - их показывают человеку: где адрес вписан, там его надо поправить.
pub fn take_moved() -> Vec<(String, u16, u16)> {
    MOVED.lock().map(|mut m| std::mem::take(&mut *m)).unwrap_or_default()
}

/// Порт из настроек сайта, иначе закреплённый за машиной; занят - первый свободный из `PORTS`.
fn pick_port(alias: &str) -> std::io::Result<u16> {
    let saved = saved_ports();
    let fixed = LAST_PORT.lock().ok().and_then(|l| l.iter().find(|(a, _)| a == alias).map(|(_, p)| *p)).unwrap_or(0);
    let want = if fixed != 0 { fixed } else { saved.get(alias).and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).unwrap_or(0) };
    let bind = |p: u16| TcpListener::bind(("127.0.0.1", p)).and_then(|l| l.local_addr()).map(|a| a.port());
    if want != 0 {
        if let Ok(p) = bind(want) {
            return Ok(p);
        }
    }
    let taken: Vec<u64> = saved.iter().filter(|(a, _)| *a != alias).filter_map(|(_, p)| p.as_u64()).collect();
    let port = PORTS.filter(|p| !taken.contains(&u64::from(*p))).find_map(|p| bind(p).ok()).map(Ok).unwrap_or_else(|| bind(0))?;
    if want != 0 {
        if let Ok(mut m) = MOVED.lock() {
            m.push((alias.to_string(), want, port));
        }
    }
    Ok(port)
}

/// Закрепляет порт `port` за машиной `alias` (файл пишется, только если порт другой).
fn save_port(alias: &str, port: u16) {
    let mut all = saved_ports();
    if all.get(alias).and_then(Value::as_u64) != Some(u64::from(port)) {
        all.insert(alias.to_string(), port.into());
        let _ = std::fs::write(ports_file(), serde_json::to_string_pretty(&Value::Object(all)).unwrap_or_default());
    }
}

/// Прокси SOCKS через машину: `ssh -D` на порту этого компьютера. Закрывается вместе с
/// этим значением.
pub struct Socks {
    child: Child,
    pub port: u16,
}

fn port_open(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(400)).is_ok()
}

/// На порту отвечает именно прокси SOCKS5 (а не чужая программа, успевшая занять порт).
fn socks_ready(port: u16) -> bool {
    use std::io::Write;
    let Ok(mut s) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(400)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
    let mut answer = [0u8; 2];
    s.write_all(&[5, 1, 0]).is_ok() && s.read_exact(&mut answer).is_ok() && answer == [5, 0]
}

impl Socks {
    /// Поднимает прокси через машину `alias` из файла настроек ssh `ssh_cfg`.
    pub fn start(ssh_cfg: &Path, alias: &str) -> Result<Socks, String> {
        let port = pick_port(alias).map_err(|e| tr!("kube.no_free_port_e", e = e))?;
        let forward = format!("127.0.0.1:{port}");
        let mut cmd = Command::new(ssh::exe());
        cmd.args(["-F", &ssh_cfg.display().to_string(), "-N", "-T", "-D", &forward])
            .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "-o", "LogLevel=ERROR", alias])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = ssh::quiet(&mut cmd).spawn().map_err(|e| tr!("kube.could_not_start_ssh_e", e = e))?;
        crate::platform::tie_to_us(&child);
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                let mut err = String::new();
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_string(&mut err);
                }
                return Err(tr!("kube.could_not_log_in_to", v1 = ssh::explain(&err)));
            }
            if socks_ready(port) && matches!(child.try_wait(), Ok(None)) {
                // дальше сообщения ssh только вычитываются: иначе он встанет на полном канале
                if let Some(mut pipe) = child.stderr.take() {
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
                    });
                }
                prefer_port(alias, port);
                save_port(alias, port);
                return Ok(Socks { child, port });
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        let _ = child.kill();
        let _ = child.wait();
        Err(crate::lang::t("kube.the_machine_did_not_answer").into())
    }

    /// Прокси ещё работает.
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None)) && port_open(self.port)
    }
}

impl Drop for Socks {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Работающий прокси из ячейки, а если его нет или он умер - новый.
pub fn ensure(slot: &std::sync::Mutex<Option<Socks>>, ssh_cfg: &Path, alias: &str) -> Result<u16, String> {
    let mut g = slot.lock().map_err(|_| "lock".to_string())?;
    if let Some(s) = g.as_mut() {
        if s.alive() {
            return Ok(s.port);
        }
    }
    *g = None;
    let s = Socks::start(ssh_cfg, alias)?;
    let port = s.port;
    *g = Some(s);
    Ok(port)
}

/// Ошибка опроса - сетевая (кластер или машина не ответили), а не доступ или настройки: её стоит повторить.
pub fn network_error(e: &str) -> bool {
    e == crate::lang::t("kube.the_api_server_is_not") || e == crate::lang::t("kube.could_not_reach_the_cluster")
}

// ---------------------------------------------------------------- консоль в поде
