//! Кластеры Kubernetes: встроенный kubectl, проверка имён, разбор списка подов и вход в кластер
//! через машину (прокси SOCKS поверх ssh -D).
//!
//! kubectl лежит рядом с программой (его версия закреплена в packaging/kubectl.sha256) и запускается
//! без оболочки: аргументы передаются списком. Всё, что пришло от кластера и идёт дальше в командную
//! строку (пространство имён, под, контейнер), сначала проходит проверку по правилам Kubernetes.

use crate::config::Cluster;
use crate::ssh::{self, Output};
use serde_json::Value;
use std::io::Read;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Самое большее подов в ответе: больше в меню всё равно не поместится.
const MAX_PODS: usize = 3000;
/// Самый большой ответ kubectl, который разбирается.
const MAX_ANSWER: usize = 16 << 20;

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
        return Output { code: -1, out: String::new(), err: tr!("kubectl не найден рядом с программой: {}", "kubectl was not found next to the program: {}", kubectl().display()) };
    }
    ssh::run_limited(command(c, port, args), timeout, MAX_ANSWER)
}

/// Текст от кластера для меню и окна: без управляющих знаков и знаков, меняющих направление
/// письма (ими можно выдать один текст за другой).
pub fn clean_text(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() && !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')).take(max).collect()
}

/// Понятная причина отказа kubectl.
pub fn explain(err: &str) -> String {
    let e = err.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    if has(&["kubectl was not found", "kubectl не найден"]) {
        ssh::first_line(err)
    } else if has(&["socks connect", "proxyconnect", "socks5"]) {
        crate::lang::t("не удалось пройти к кластеру через машину: она не достаёт до сервера API", "could not reach the cluster through the machine: it cannot reach the API server").into()
    } else if has(&["unauthorized", "must be logged in", "provide credentials"]) {
        crate::lang::t("кластер не принял учётные данные из kubeconfig (токен истёк или отозван?)", "the cluster did not accept the credentials from kubeconfig (has the token expired or been revoked?)").into()
    } else if has(&["forbidden"]) {
        tr!("нет прав: {}", "access denied: {}", short(err))
    } else if has(&["context was not found", "does not exist", "no context exists"]) {
        crate::lang::t("в kubeconfig нет такого контекста", "there is no such context in kubeconfig").into()
    } else if has(&["error loading config file", "unable to read", "cannot find the file", "no such file"]) {
        crate::lang::t("файл kubeconfig не читается", "the kubeconfig file cannot be read").into()
    } else if has(&["x509", "certificate"]) {
        crate::lang::t("сертификат сервера API не прошёл проверку", "the API server certificate did not pass the check").into()
    } else if has(&["no such host", "server misbehaving"]) {
        crate::lang::t("адрес сервера API не найден - сеть (VPN) включена?", "the API server address was not found - is the network (VPN) on?").into()
    } else if has(&["connection refused"]) {
        crate::lang::t("сервер API не принимает соединения", "the API server refuses connections").into()
    } else if has(&["i/o timeout", "deadline exceeded", "client.timeout", "tls handshake timeout", "no response within", "нет ответа", "network is unreachable", "no route to host"]) {
        crate::lang::t("сервер API не отвечает - сеть (VPN) включена?", "the API server is not answering - is the network (VPN) on?").into()
    } else {
        short(err)
    }
}

/// Первая строка ошибки без служебного «error:» и подробностей в скобках сервера.
fn short(err: &str) -> String {
    let line = ssh::first_line(err);
    let line = line.strip_prefix("error: ").or_else(|| line.strip_prefix("Error from server ")).unwrap_or(&line).to_string();
    clean_text(&line, 200)
}

// ---------------------------------------------------------------- имена

/// Имя по DNS-1123 (label): строчные латинские буквы, цифры и дефис, до 63 знаков. Так называются
/// пространства имён и контейнеры.
pub fn label_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 63 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !s.starts_with('-') && !s.ends_with('-')
}

/// Имя по DNS-1123 (subdomain): ещё и точки, до 253 знаков. Так называются поды.
pub fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.split('.').all(label_ok)
}

/// Фильтр имён подов: те же знаки и звёздочка - «что угодно».
pub fn pattern_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.*".contains(&b))
}

/// Имя контекста из kubeconfig: оно идёт в командную строку, поэтому без кавычек, пробелов и процентов.
pub fn context_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-:@/+=".contains(c))
}

/// Подходит ли имя под фильтр со звёздочками (весь текст целиком).
pub fn glob(pattern: &str, name: &str) -> bool {
    let (p, n) = (pattern.as_bytes(), name.as_bytes());
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && p[pi] != b'*' && p[pi] == n[ni] {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&b| b == b'*')
}

// ---------------------------------------------------------------- поды

#[derive(Clone, Debug, PartialEq)]
pub struct Pod {
    pub ns: String,
    pub name: String,
    /// Состояние, как его пишет kubectl: Running, CrashLoopBackOff, Completed, Init:0/1…
    pub status: String,
    pub ready: (u32, u32),
    pub restarts: u32,
    /// Время создания, секунд от 1970 года; 0 - неизвестно.
    pub created: i64,
    pub node: String,
    pub containers: Vec<String>,
    /// Готовый фильтр для этого пода: имя его рабочей нагрузки со звёздочкой.
    pub family: String,
}

/// Насколько всё хорошо с подом.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Health {
    Good,
    Done,
    Wait,
    Bad,
}

impl Pod {
    pub fn health(&self) -> Health {
        let s = self.status.as_str();
        if s == "Running" && self.ready.0 == self.ready.1 && self.ready.1 > 0 {
            Health::Good
        } else if s == "Completed" || s == "Succeeded" {
            Health::Done
        } else if ["Err", "BackOff", "Failed", "Error", "OOM", "Evicted", "Unknown", "Invalid", "Signal:", "ExitCode:", "DeadlineExceeded", "NodeLost"].iter().any(|w| s.contains(w)) {
            Health::Bad
        } else {
            Health::Wait
        }
    }
}

fn str_at<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    let mut cur = v;
    for p in path {
        cur = &cur[*p];
    }
    cur.as_str().unwrap_or("")
}

/// Время вида 2026-12-10T12:00:00Z в секундах от 1970 года.
pub fn parse_time(s: &str) -> i64 {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' {
        return 0;
    }
    let n = |a: usize, z: usize| s.get(a..z).and_then(|x| x.parse::<i64>().ok());
    let (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(se)) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19)) else { return 0 };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return 0;
    }
    // дни от 1970-01-01 по известной формуле для григорианского календаря
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86400 + h * 3600 + mi * 60 + se
}

/// Состояние пода так, как его показывает `kubectl get pods`.
fn pod_status(p: &Value) -> String {
    let st = &p["status"];
    let mut reason = str_at(st, &["reason"]).to_string();
    if reason.is_empty() {
        reason = str_at(st, &["phase"]).to_string();
    }
    let empty = Vec::new();
    let inits = st["initContainerStatuses"].as_array().unwrap_or(&empty);
    let specs = p["spec"]["initContainers"].as_array().unwrap_or(&empty);
    let mut initializing = false;
    for (i, c) in inits.iter().enumerate() {
        let term = &c["state"]["terminated"];
        if term.is_object() && term["exitCode"].as_i64() == Some(0) {
            continue;
        }
        // «родной» sidecar (init-контейнер с restartPolicy: Always) работает всё время жизни пода
        let name = str_at(c, &["name"]);
        let sidecar = specs.iter().any(|s| str_at(s, &["name"]) == name && str_at(s, &["restartPolicy"]) == "Always");
        if sidecar && c["started"].as_bool() == Some(true) {
            continue;
        }
        initializing = true;
        let waiting = str_at(c, &["state", "waiting", "reason"]);
                reason = if term.is_object() {
            let r = str_at(term, &["reason"]);
            if let Some(sig) = term["signal"].as_i64().filter(|s| *s != 0 && r.is_empty()) {
                format!("Init:Signal:{sig}")
            } else if r.is_empty() {
                format!("Init:ExitCode:{}", term["exitCode"].as_i64().unwrap_or(0))
            } else {
                format!("Init:{r}")
            }
        } else if !waiting.is_empty() && waiting != "PodInitializing" {
            format!("Init:{waiting}")
        } else {
            format!("Init:{}/{}", i, inits.len())
        };
        break;
    }
    if !initializing {
        let mut running = false;
        let list = st["containerStatuses"].as_array().unwrap_or(&empty);
        for c in list.iter().rev() {
            let waiting = str_at(c, &["state", "waiting", "reason"]);
            let term = &c["state"]["terminated"];
            if !waiting.is_empty() {
                reason = waiting.to_string();
            } else if term.is_object() {
                let r = str_at(term, &["reason"]);
                reason = if !r.is_empty() {
                    r.to_string()
                } else if let Some(sig) = term["signal"].as_i64().filter(|s| *s != 0) {
                    format!("Signal:{sig}")
                } else {
                    format!("ExitCode:{}", term["exitCode"].as_i64().unwrap_or(0))
                };
            } else if c["ready"].as_bool() == Some(true) && c["state"]["running"].is_object() {
                running = true;
            }
        }
        if reason == "Completed" && running {
            let ready = st["conditions"].as_array().map(|l| l.iter().any(|c| str_at(c, &["type"]) == "Ready" && str_at(c, &["status"]) == "True")).unwrap_or(true);
            reason = if ready { "Running".into() } else { "NotReady".into() };
        }
    }
    let phase = str_at(st, &["phase"]);
    if p["metadata"]["deletionTimestamp"].is_string() {
        if str_at(st, &["reason"]) == "NodeLost" {
            reason = "Unknown".into();
        } else if phase != "Succeeded" && phase != "Failed" {
            reason = "Terminating".into();
        }
    }
    if reason.is_empty() {
        "Unknown".into()
    } else {
        clean_text(&reason, 60)
    }
}

/// Готовый фильтр «вся рабочая нагрузка»: Deployment → его имя, StatefulSet, DaemonSet, Job → имя
/// владельца; у пода без владельца - его собственное имя.
fn family(p: &Value, name: &str) -> String {
    let owner = &p["metadata"]["ownerReferences"][0];
    let (kind, owner_name) = (str_at(owner, &["kind"]), str_at(owner, &["name"]));
    if owner_name.is_empty() || !name_ok(owner_name) {
        return name.to_string();
    }
    let base = if kind == "ReplicaSet" {
        // ReplicaSet от Deployment называется <deployment>-<pod-template-hash>
        let hash = str_at(p, &["metadata", "labels", "pod-template-hash"]);
        if !hash.is_empty() {
            owner_name.strip_suffix(&format!("-{hash}")).unwrap_or(owner_name)
        } else {
            owner_name
        }
    } else if kind == "Job" {
        // Job от CronJob называется <cronjob>-<номер запуска>
        match owner_name.rsplit_once('-') {
            Some((head, tail)) if tail.len() >= 6 && tail.bytes().all(|b| b.is_ascii_digit()) => head,
            _ => owner_name,
        }
    } else if kind == "Node" {
        // статический под узла называется <имя>-<узел>
        match name.strip_suffix(&format!("-{owner_name}")) {
            Some(head) if !head.is_empty() => head,
            _ => return name.to_string(),
        }
    } else {
        owner_name
    };
    format!("{base}-*")
}

/// Разбирает ответ `kubectl get pods -o json`. Поды с непригодными именами пропускаются.
pub fn parse_pods(text: &str) -> Result<Vec<Pod>, String> {
    if text.len() > MAX_ANSWER {
        return Err(crate::lang::t("ответ кластера слишком большой", "the cluster answer is too large").into());
    }
    let v: Value = serde_json::from_str(text).map_err(|_| crate::lang::t("непонятный ответ кластера", "unexpected answer from the cluster").to_string())?;
    let items = v["items"].as_array().ok_or_else(|| crate::lang::t("непонятный ответ кластера", "unexpected answer from the cluster").to_string())?;
    let mut pods: Vec<Pod> = items.iter().take(MAX_PODS).filter_map(pod_from).collect();
    pods.sort_by(|a, b| a.ns.cmp(&b.ns).then_with(|| a.name.cmp(&b.name)));
    Ok(pods)
}

/// Шаблон ответа kubectl: по строке на под, только поля, нужные меню. Полный JSON подов весит
/// мегабайты (на кластере из сотни подов - больше мегабайта), а его разбор каждые полминуты
/// раздувал память значка; эти строки в десятки раз меньше.
pub const POD_FIELDS: &str = r#"jsonpath={range .items[*]}{.metadata.namespace}{"\t"}{.metadata.name}{"\t"}{.metadata.deletionTimestamp}{"\t"}{.metadata.creationTimestamp}{"\t"}{.metadata.labels.pod-template-hash}{"\t"}{.metadata.ownerReferences[*].kind}{"\t"}{.metadata.ownerReferences[*].name}{"\t"}{.spec.nodeName}{"\t"}{.status.phase}{"\t"}{.status.reason}{"\t"}{.status.conditions[?(@.type=="Ready")].status}{"\t"}{range .spec.containers[*]}{.name}{","}{end}{"\t"}{range .spec.initContainers[*]}{.name}{"="}{.restartPolicy}{","}{end}{"\t"}{.status.containerStatuses}{"\t"}{.status.initContainerStatuses}{"\n"}{end}"#;

/// Разбирает ответ по шаблону `POD_FIELDS`: из каждой строки собирается маленький JSON пода с
/// теми же полями, что в полном ответе, и дальше работает тот же разбор.
pub fn parse_compact(text: &str) -> Result<Vec<Pod>, String> {
    if text.len() > MAX_ANSWER {
        return Err(crate::lang::t("ответ кластера слишком большой", "the cluster answer is too large").into());
    }
    let mut pods = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()).take(MAX_PODS) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 15 {
            return Err(crate::lang::t("непонятный ответ кластера", "unexpected answer from the cluster").into());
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

/// Под из его описания в JSON; `None` - имя пространства имён или пода непригодно.
fn pod_from(p: &Value) -> Option<Pod> {
    {
        let (ns, name) = (str_at(p, &["metadata", "namespace"]), str_at(p, &["metadata", "name"]));
        if !label_ok(ns) || !name_ok(name) {
            return None;
        }
        let empty = Vec::new();
        let statuses = p["status"]["containerStatuses"].as_array().unwrap_or(&empty);
        let containers: Vec<String> = p["spec"]["containers"].as_array().unwrap_or(&empty).iter().map(|c| str_at(c, &["name"]).to_string()).filter(|n| label_ok(n)).take(16).collect();
        let ready = statuses.iter().filter(|c| c["ready"].as_bool() == Some(true)).count() as u32;
        let restarts = statuses.iter().map(|c| c["restartCount"].as_u64().unwrap_or(0)).sum::<u64>().min(u32::MAX as u64) as u32;
        let node = str_at(p, &["spec", "nodeName"]);
        Some(Pod {
            ns: ns.into(),
            name: name.into(),
            status: pod_status(p),
            ready: (ready, containers.len() as u32),
            restarts,
            created: parse_time(str_at(p, &["metadata", "creationTimestamp"])),
            node: if name_ok(node) { node.into() } else { String::new() },
            containers,
            family: family(p, name),
        })
    }
}

/// Подходит ли под под фильтры кластера; пустой список фильтров - все поды пространства имён.
pub fn wanted(c: &Cluster, pod: &Pod) -> bool {
    match &c.only {
        None => true,
        Some(list) => list.iter().any(|(ns, pats)| *ns == pod.ns && (pats.is_empty() || pats.iter().any(|p| glob(p, &pod.name)))),
    }
}

/// Итог опроса кластера.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub pods: Vec<Pod>,
    /// Пространства имён, которые не удалось прочитать, с причиной.
    pub warnings: Vec<String>,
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
            answer.pods = ask(None).map_err(|(denied, e)| if denied { tr!("{e} - выберите пространства имён в настройках кластера", "{e} - choose the namespaces in the cluster settings") } else { e })?;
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
        answer.warnings.push(tr!("в ответе больше {MAX_PODS} подов - показаны не все, выберите пространства имён", "more than {MAX_PODS} pods in the answer - not all are shown, choose the namespaces"));
    }
    answer.pods.retain(|p| wanted(c, p));
    Ok(answer)
}

/// Готовые фильтры по подам пространства имён: имена рабочих нагрузок со звёздочкой, без повторов.
pub fn suggestions(pods: &[Pod]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in pods {
        if !out.contains(&p.family) {
            out.push(p.family.clone());
        }
    }
    out.sort();
    out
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

/// Желаемый порт, если он свободен, иначе любой свободный.
fn pick_port(alias: &str) -> std::io::Result<u16> {
    let want = LAST_PORT.lock().ok().and_then(|l| l.iter().find(|(a, _)| a == alias).map(|(_, p)| *p)).unwrap_or(0);
    let bind = |p: u16| TcpListener::bind(("127.0.0.1", p)).and_then(|l| l.local_addr()).map(|a| a.port());
    bind(want).or_else(|_| bind(0))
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
        let port = pick_port(alias).map_err(|e| tr!("нет свободного порта: {e}", "no free port: {e}"))?;
        let forward = format!("127.0.0.1:{port}");
        let mut cmd = Command::new(ssh::exe());
        cmd.args(["-F", &ssh_cfg.display().to_string(), "-N", "-T", "-D", &forward])
            .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "-o", "LogLevel=ERROR", alias])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = ssh::quiet(&mut cmd).spawn().map_err(|e| tr!("не удалось запустить ssh: {e}", "could not start ssh: {e}"))?;
        crate::platform::tie_to_us(&child);
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                let mut err = String::new();
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_string(&mut err);
                }
                return Err(tr!("вход на машину не удался: {}", "could not log in to the machine: {}", ssh::explain(&err)));
            }
            if socks_ready(port) && matches!(child.try_wait(), Ok(None)) {
                // дальше сообщения ssh только вычитываются: иначе он встанет на полном канале
                if let Some(mut pipe) = child.stderr.take() {
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
                    });
                }
                prefer_port(alias, port);
                return Ok(Socks { child, port });
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        let _ = child.kill();
        let _ = child.wait();
        Err(crate::lang::t("машина не ответила за 20 секунд", "the machine did not answer within 20 seconds").into())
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

// ---------------------------------------------------------------- консоль в поде

/// Настройки bash в консоли пода: сначала ~/.bashrc образа, затем цвет - только там, где образ его
/// не задал сам (приглашение без цвета, ls и grep без --color).
const BASH_RC: &str = r#"[ -r ~/.bashrc ] && . ~/.bashrc
rm -f -- "$__trc_rc"; unset __trc_rc
case "$PS1" in *'\e['*|*'\033['*|*$'\e'*) ;; *) PS1='\[\e[1;32m\]\u@\h\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\$ ' ;; esac
alias ls >/dev/null 2>&1 || { ls --color=auto -d / >/dev/null 2>&1 && alias ls='ls --color=auto'; }
alias grep >/dev/null 2>&1 || { echo x | grep --color=auto x >/dev/null 2>&1 && alias grep='grep --color=auto'; }
"#;

/// То же для sh без bash (busybox ash понимает цветное приглашение, dash - нет).
const SH_RC: &str = r#"rm -f -- "$ENV"
alias ls >/dev/null 2>&1 || { ls --color=auto -d / >/dev/null 2>&1 && alias ls='ls --color=auto'; }
case "$(readlink -f /bin/sh 2>/dev/null)" in *busybox*) PS1='\[\e[1;32m\]\u@\h\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\$ ' ;; esac
"#;

fn b64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(A[(n >> 18) as usize & 63] as char);
        s.push(A[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    s
}

/// TERM для контейнера, где его нет (`kubectl exec` его не передаёт): xterm-256color, если в образе
/// есть его описание; если есть только xterm - xterm; без каталогов terminfo вовсе - xterm-256color
/// (описание тогда никто и не читает). Иначе `clear`, `top`, `less` ругались бы на неизвестный
/// терминал. Одна строка без кавычек и знака процента.
pub const PICK_TERM: &str = "case ${TERM:-dumb} in dumb) t=; for d in /usr/share/terminfo /lib/terminfo /etc/terminfo /usr/lib/terminfo; do { [ -e $d/x/xterm-256color ] || [ -e $d/78/xterm-256color ]; } && t=xterm-256color && break; [ -z $t ] && { [ -e $d/x/xterm ] || [ -e $d/78/xterm ]; } && t=xterm; done; export TERM=${t:-xterm-256color};; esac;";

/// Запуск оболочки в консоли пода. Сценарий - одна строка без кавычек и знака процента: на Windows
/// он проходит через командную строку cmd.exe. Настройки цвета едут в base64 и разворачиваются во
/// временный файл; нет base64 или mktemp - оболочка запускается как есть.
pub fn console_script() -> String {
    format!(
        "{PICK_TERM} if command -v bash >/dev/null 2>&1; then f=$(mktemp 2>/dev/null) && {{ echo {} | base64 -d > $f 2>/dev/null && export __trc_rc=$f && exec bash --rcfile $f -i; rm -f $f; }}; exec bash; else f=$(mktemp 2>/dev/null) && {{ echo {} | base64 -d > $f 2>/dev/null && export ENV=$f && exec sh -i; rm -f $f; }}; exec sh; fi",
        b64(BASH_RC.as_bytes()),
        b64(SH_RC.as_bytes())
    )
}

/// Возраст коротко: 45s, 12m, 3h, 5d.
pub fn age(created: i64, now: i64) -> String {
    if created <= 0 || now < created {
        return "?".into();
    }
    let s = now - created;
    if s < 120 {
        format!("{s}s")
    } else if s < 7200 {
        format!("{}m", s / 60)
    } else if s < 172800 {
        format!("{}h", s / 3600)
    } else {
        format!("{}d", s / 86400)
    }
}

/// Сейчас, секунд от 1970 года.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
