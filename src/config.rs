//! Файл настроек `tray-remote-control.json`: машины, ключи, службы и туннели.
//!
//! Всё, что из настроек попадёт в командную строку `ssh`, оболочки или браузера, проверяется здесь по
//! строгим правилам. Непонятные и опасные записи не ломают загрузку: они пропускаются, а объяснение
//! попадает в `Config::problems` и показывается в начале меню.

use serde_json::{Map, Value};
use std::path::Path;

pub struct Service {
    pub id: String,
    pub label: String,
    /// Служба systemd; пусто - состояние видно только по интерфейсу.
    pub unit: String,
    /// Сетевой интерфейс, который служба создаёт; пусто - состояние только по службе systemd.
    pub iface: String,
    /// Сценарии включения и выключения. «{SUDO}» заменяется на `sudo -n` или `sudo`.
    pub on: String,
    pub off: String,
    /// Демон включается своей командой: запущенная служба без интерфейса - это «выключено».
    pub idle: bool,
}

/// Своя команда: пункт меню открывает терминал на машине и сразу её выполняет.
pub struct Cmd {
    pub id: String,
    pub label: String,
    pub run: String,
    /// Значок перед названием в меню (уже сам знак, не имя); пусто - без значка.
    pub icon: String,
}

/// Значки для команд: имя в настройках и знак в меню. Только знаки, которые есть в шрифтах меню
/// всех трёх систем.
pub const ICONS: &[(&str, &str)] = &[
    ("terminal", ">_"),
    ("edit", "✎"),
    ("gear", "⚙"),
    ("play", "▶"),
    ("stop", "■"),
    ("refresh", "↻"),
    ("star", "★"),
    ("bolt", "⚡"),
    ("check", "✔"),
    ("cross", "✖"),
    ("warn", "⚠"),
    ("list", "☰"),
    ("home", "⌂"),
    ("heart", "♥"),
    ("mail", "✉"),
    ("tools", "⚒"),
    ("keyboard", "⌨"),
    ("cloud", "☁"),
    ("flag", "⚑"),
    ("anchor", "⚓"),
    ("recycle", "♻"),
    ("skull", "☠"),
    ("radiation", "☢"),
    ("plus", "✚"),
    ("arrow", "➜"),
    ("up", "⬆"),
    ("down", "⬇"),
    ("clock", "⌚"),
    ("hourglass", "⌛"),
    ("scissors", "✂"),
    ("plane", "✈"),
    ("phone", "☎"),
    ("coffee", "☕"),
    ("sun", "☀"),
    ("snow", "❄"),
    ("music", "♫"),
    ("dot", "●"),
    ("diamond", "◆"),
    ("none", ""),
];

pub struct Tunnel {
    pub id: String,
    pub label: String,
    pub socks: bool,
    pub port: u16,
    pub remote_host: String,
    pub remote_port: u16,
    pub url: String,
    pub profile: String,
    pub browser: String,
    pub requires: Vec<String>,
}

pub struct Machine {
    pub id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// Полный путь к файлу ключа; пусто - ssh выберет сам.
    pub identity: String,
    /// Имя машины, через которую идёт вход; пусто - напрямую.
    pub jump: String,
    pub docker: bool,
    /// Этот компьютер: команды выполняются прямо здесь, без ssh.
    pub local: bool,
    /// Контейнеры показываются, только если docker на этом компьютере есть (встроенная запись).
    pub docker_auto: bool,
    pub services: Vec<Service>,
    pub commands: Vec<Cmd>,
    pub tunnels: Vec<Tunnel>,
}

impl Machine {
    /// Имя записи в файле настроек ssh.
    pub fn alias(&self) -> String {
        format!("trc-{}", self.id)
    }
}

/// Название программы: в подсказке значка, шапке меню, заголовках вопросов и уведомлений.
pub const APP: &str = "Tray Remote Control";

pub struct Config {
    pub refresh: u64,
    pub browser: String,
    /// Программа, которой открывается файл настроек для правки руками; пусто - редактор системы.
    pub editor: String,
    pub machines: Vec<Machine>,
    pub problems: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config { refresh: 30, browser: String::new(), editor: String::new(), machines: Vec::new(), problems: Vec::new() }
    }
}

pub const TEMPLATE: &str = r#"{
  // Настройки Tray Remote Control. После правки перезапустите программу.
  // Строки, которые начинаются с //, - комментарии. Кодировка файла - UTF-8.

  // Период опроса машин, секунд (10-600)
  "refresh": 30,

  // Редактор для правки этого файла руками (пункт меню «Открыть файл настроек в редакторе»):
  // полный путь к программе. Не задан - редактор системы.
  // "editor": "C:/Program Files/Sublime Text/sublime_text.exe",

  // Ключи SSH: имя и путь к файлу. У машины в identity указывается имя ключа отсюда.
  "keys": {
    // "work": "~/.ssh/id_ed25519"
  },

  // Машины. Обязательны только host и user. Образец (уберите // и подставьте своё):
  //
  //  "dev": {
  //    "label": "Сервер разработки",
  //    "host": "192.168.1.50",
  //    "user": "ivan",
  //    "identity": "work",
  //    "docker": true,
  //    "services": {
  //      "vpn": { "label": "WireGuard", "systemctl": "wg-quick@wg0", "iface": "wg0" },
  //      "mesh": { "label": "NetBird", "systemctl": "netbird", "iface": "wt0",
  //                "toggle": { "on": "netbird up", "off": "netbird down" } }
  //    },
  //    "commands": {
  //      "hosts": { "label": "Править /etc/hosts", "run": "sudo vi /etc/hosts", "icon": "edit" },
  //      "top": "htop"
  //    },
  //    "tunnels": {
  //      "admin": { "label": "Админка", "port": 8080, "to": "10.0.5.1:80", "path": "/admin", "requires": ["vpn"] },
  //      "wiki":  { "label": "Wiki", "type": "socks", "port": 1080, "url": "https://wiki.example.com" }
  //    }
  //  },
  //
  //  Машина, до которой этот компьютер сам не достаёт: вход через машину dev
  //  "web1": { "host": "10.0.0.21", "user": "root", "jump": "dev" }
  //
  //  Этот компьютер есть в меню и без записи (контейнеры Docker видны, если docker установлен).
  //  Своя запись нужна, только чтобы его переименовать или настроить:
  //  "here": { "label": "Мой ноутбук", "local": true, "docker": true }
  //  Убрать его из меню совсем - строка  "local": false  рядом с refresh.
  "machines": {
  }
}
"#;

// ---------------------------------------------------------------- проверки

fn alnum(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

/// Первый знак - латинская буква или цифра, дальше - они же и знаки из `extra`; длина не больше `max`.
fn word(s: &str, extra: &str, max: usize) -> bool {
    let mut it = s.chars();
    match it.next() {
        Some(c) if alnum(c) => {}
        _ => return false,
    }
    s.len() <= max && it.all(|c| alnum(c) || extra.contains(c))
}

pub fn safe_name(s: &str) -> bool {
    word(s, "._-", 63)
}
fn safe_host(s: &str) -> bool {
    word(s, ".-", 253)
}
fn safe_user(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && (alnum(s.chars().next().unwrap()) || s.starts_with('_')) && s.chars().all(|c| alnum(c) || "._-".contains(c))
}
fn safe_unit(s: &str) -> bool {
    word(s, "@_.-", 64)
}
fn safe_iface(s: &str) -> bool {
    word(s, "_.-", 15)
}
/// Имя контейнера приходит от машины и идёт в командную строку - только по этому правилу.
pub fn safe_container(s: &str) -> bool {
    word(s, "_.-", 128)
}

/// Обычный адрес http(s) без пробелов, кавычек и прочего, что опасно в командной строке.
fn safe_url(s: &str) -> bool {
    let rest = match s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")) {
        Some(r) => r,
        None => return false,
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (host, port) = match authority.rfind(':') {
        Some(i) => (&authority[..i], &authority[i + 1..]),
        None => (authority, ""),
    };
    safe_host(host)
        && (port.is_empty() && !authority.ends_with(':') || (!port.is_empty() && port.len() <= 5 && port.chars().all(|c| c.is_ascii_digit())))
        && path.chars().all(|c| alnum(c) || "._~/?=&%+-".contains(c))
}

fn safe_path_part(s: &str) -> bool {
    s.starts_with('/') && s.chars().all(|c| alnum(c) || "._~/?=&%+-".contains(c))
}

/// Команда из настроек уходит в оболочку машины внутри кавычек - поэтому без кавычек и процентов.
fn command_ok(s: &str) -> bool {
    s.len() <= 300 && !s.chars().any(|c| "\"'%`".contains(c) || c.is_control())
}

/// Путь к файлу на этом компьютере: `~` раскрывается, кавычки и управляющие знаки не допускаются.
fn local_path(v: &str) -> Option<String> {
    let mut p = v.trim().to_string();
    if let Some(rest) = p.strip_prefix('~') {
        let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
        p = format!("{home}{rest}");
    }
    if cfg!(windows) {
        p = p.replace('/', "\\");
    }
    if p.is_empty() || p.chars().any(|c| c == '"' || c == '%' || c.is_control()) || p.ends_with('\\') {
        None
    } else {
        Some(p)
    }
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(max).collect()
}

/// Значение JSON как текст: строка или число; всё остальное - пусто.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn port_of(v: &Value) -> Option<u16> {
    text(v).parse::<u16>().ok().filter(|p| *p > 0)
}

// ---------------------------------------------------------------- готовые описания служб

/// Готовые описания (`"type"`): netbird, kerio и `unit:ИМЯ` / `unit:ИМЯ:ИНТЕРФЕЙС`.
fn preset(kind: &str) -> Option<(String, String, String, String, bool)> {
    match kind {
        "netbird" => Some((
            "netbird".into(),
            "wt0".into(),
            "systemctl is-active --quiet netbird || {SUDO} systemctl start netbird; sleep 1; netbird up".into(),
            "netbird down".into(),
            true,
        )),
        "kerio" => Some((
            "kerio-kvc".into(),
            "kvnet".into(),
            "{SUDO} systemctl restart kerio-kvc || exit 1; i=0; while [ ! -d /sys/class/net/kvnet ] && [ $i -lt 25 ]; do sleep 1; i=$((i+1)); done; {SUDO} ip link set dev kvnet mtu 1200".into(),
            "{SUDO} systemctl stop kerio-kvc".into(),
            false,
        )),
        _ => {
            let mut parts = kind.strip_prefix("unit:")?.splitn(2, ':');
            let unit = parts.next().unwrap_or("");
            let iface = parts.next().unwrap_or("");
            if !safe_unit(unit) || (!iface.is_empty() && !safe_iface(iface)) {
                return None;
            }
            Some((unit.into(), iface.into(), String::new(), String::new(), false))
        }
    }
}

// ---------------------------------------------------------------- разбор

/// Убирает строки-комментарии (начинаются с `//`), сохраняя номера остальных строк.
pub fn strip_comments(text: &str) -> String {
    text.lines().map(|l| if l.trim_start().starts_with("//") { "" } else { l }).collect::<Vec<_>>().join("\n")
}

impl Config {
    /// Читает файл настроек; если его нет и `create` - создаёт файл с образцом. Никогда не падает.
    pub fn load(path: &Path, create: bool) -> Config {
        let mut c = Config::default();
        let raw = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                crate::lang::set("auto");
                if create {
                    let _ = std::fs::write(path, TEMPLATE);
                }
                "{}".to_string() // настроек ещё нет, но этот компьютер в меню быть должен
            }
            Err(e) => {
                c.problems.push(format!("файл не читается: {e}"));
                return c;
            }
        };
        let parsed: Result<Value, _> = serde_json::from_str(&strip_comments(raw.trim_start_matches('\u{feff}')));
        // язык выбирается первым: замечания к настройкам пишутся уже на нём
        crate::lang::set(parsed.as_ref().ok().and_then(|v| v.get("language")).and_then(Value::as_str).unwrap_or("auto"));
        let root: Map<String, Value> = match parsed {
            Ok(Value::Object(m)) => m,
            Ok(_) => {
                c.problems.push("ожидались фигурные скобки с настройками".into());
                return c;
            }
            Err(e) => {
                c.problems.push(format!("ошибка в разметке: проверьте запятые, кавычки и скобки (строка {}, позиция {})", e.line(), e.column()));
                return c;
            }
        };

        let mut keys: Vec<(String, String)> = Vec::new();
        let mut show_local = true;
        for (k, v) in &root {
            match k.as_str() {
                "refresh" => match text(v).parse::<u64>() {
                    Ok(n) if n > 0 => c.refresh = n.clamp(10, 600),
                    _ => c.problems.push("refresh должен быть числом".into()),
                },
                "title" => {} // раньше так задавалось название в подсказке значка; теперь оно всегда одно
                "browser" => match local_path(&text(v)) {
                    _ if text(v).is_empty() => {}
                    Some(p) => c.browser = p,
                    None => c.problems.push("browser: нужен полный путь к программе браузера".into()),
                },
                "editor" => match local_path(&text(v)) {
                    _ if text(v).is_empty() => {}
                    Some(p) => {
                        if !Path::new(&p).exists() {
                            c.problems.push(format!("editor: программа не найдена: {p}"));
                        }
                        c.editor = p;
                    }
                    None => c.problems.push("editor: нужен полный путь к программе редактора".into()),
                },
                "keys" => match v {
                    Value::Object(m) => {
                        for (name, pv) in m {
                            match local_path(&text(pv)) {
                                _ if !safe_name(name) => c.problems.push(format!("keys: недопустимое имя ключа «{}»", clean(name, 20))),
                                None => c.problems.push(format!("keys.{name}: недопустимый путь к файлу ключа")),
                                Some(p) => {
                                    if !Path::new(&p).is_file() {
                                        c.problems.push(format!("keys.{name}: файл ключа не найден: {p}"));
                                    }
                                    keys.push((name.clone(), p));
                                }
                            }
                        }
                    }
                    _ => c.problems.push("keys: ожидались фигурные скобки с ключами".into()),
                },
                "machines" => {}
                "local" => show_local = v.as_bool().unwrap_or(true),
                "language" => {
                    if !matches!(text(v).as_str(), "auto" | "ru" | "en" | "") {
                        c.problems.push(tr!("language: допустимо auto, ru или en", "language: use auto, ru or en"));
                    }
                }
                other => c.problems.push(format!("неизвестный ключ «{}»", clean(other, 20))),
            }
        }

        match root.get("machines") {
            Some(Value::Object(ms)) => {
                for (id, v) in ms {
                    let pre = format!("[{}] ", clean(id, 20));
                    let Value::Object(d) = v else {
                        c.problems.push(format!("{pre}ожидались фигурные скобки с настройками машины"));
                        continue;
                    };
                    if !safe_name(id) {
                        c.problems.push(format!("{pre}недопустимое имя машины"));
                        continue;
                    }
                    if c.machines.iter().any(|m| m.id.eq_ignore_ascii_case(id)) {
                        c.problems.push(format!("{pre}машина повторяется"));
                        continue;
                    }
                    let m = parse_machine(id, d, &keys, &pre, &mut c.problems);
                    if m.host.is_empty() || m.user.is_empty() {
                        c.problems.push(format!("{pre}не заданы host или user - машина пропущена"));
                        continue;
                    }
                    c.machines.push(m);
                }
            }
            Some(_) => c.problems.push("machines: ожидались фигурные скобки с машинами".into()),
            None => {}
        }

        // Этот компьютер есть в меню всегда, даже если в настройках о нём ни слова: контейнеры покажутся,
        // если на нём есть docker. Своя запись с "local": true заменяет встроенную, "local": false в корне
        // настроек её убирает.
        if show_local && !c.machines.iter().any(|m| m.local) {
            let id = if c.machines.iter().any(|m| m.id.eq_ignore_ascii_case("local")) { "this-computer" } else { "local" };
            let mut me = parse_machine(id, &Map::new(), &keys, "", &mut c.problems);
            me.label = "Этот компьютер".into();
            me.local = true;
            me.docker = true;
            me.docker_auto = true;
            me.host = "localhost".into();
            me.user = "local".into();
            c.machines.insert(0, me);
        }

        // вход «через»: такая машина должна быть, и сама она должна быть доступна напрямую
        let direct: Vec<(String, bool)> = c.machines.iter().map(|m| (m.id.clone(), m.jump.is_empty() && !m.local)).collect();
        for m in &mut c.machines {
            if m.jump.is_empty() {
                continue;
            }
            match direct.iter().find(|(id, _)| id.eq_ignore_ascii_case(&m.jump)) {
                Some((id, true)) if *id != m.id => m.jump = id.clone(),
                _ => {
                    c.problems.push(format!("[{}] jump={}: такой машины нет, либо она сама входит через другую - вход будет напрямую", m.id, m.jump));
                    m.jump.clear();
                }
            }
        }
        c
    }
}

fn parse_machine(id: &str, d: &Map<String, Value>, keys: &[(String, String)], pre: &str, problems: &mut Vec<String>) -> Machine {
    let mut m = Machine {
        id: id.into(),
        label: id.into(),
        host: String::new(),
        port: 22,
        user: String::new(),
        identity: String::new(),
        jump: String::new(),
        docker: false,
        local: false,
        docker_auto: false,
        services: Vec::new(),
        commands: Vec::new(),
        tunnels: Vec::new(),
    };
    for (k, v) in d {
        let s = text(v);
        match k.as_str() {
            "label" => {
                if !clean(&s, 40).is_empty() {
                    m.label = clean(&s, 40);
                }
            }
            "host" if safe_host(&s) => m.host = s,
            "host" => problems.push(format!("{pre}недопустимый host")),
            "port" => match port_of(v) {
                Some(p) => m.port = p,
                None => problems.push(format!("{pre}недопустимый port")),
            },
            "user" if safe_user(&s) => m.user = s,
            "user" => problems.push(format!("{pre}недопустимый user")),
            "jump" if s.is_empty() || safe_name(&s) => m.jump = s,
            "jump" => problems.push(format!("{pre}недопустимый jump")),
            "docker" => m.docker = v.as_bool().unwrap_or(false),
            "local" => m.local = v.as_bool().unwrap_or(false),
            "vmctl" => problems.push(format!("{pre}vmctl больше не используется - эту строку можно удалить")),
            "identity" if s.is_empty() => {}
            "identity" => {
                if let Some((_, p)) = keys.iter().find(|(name, _)| *name == s) {
                    m.identity = p.clone();
                } else if !s.contains(['/', '\\', ':', '~']) {
                    problems.push(format!("{pre}identity: в разделе keys нет ключа «{}»", clean(&s, 30)));
                } else {
                    match local_path(&s) {
                        Some(p) => {
                            if !Path::new(&p).is_file() {
                                problems.push(format!("{pre}identity: файл ключа не найден: {p}"));
                            }
                            m.identity = p;
                        }
                        None => problems.push(format!("{pre}недопустимый путь identity")),
                    }
                }
            }
            "services" => match v {
                Value::Object(map) => {
                    for (sid, sv) in map {
                        if let Some(svc) = parse_service(sid, sv, pre, problems) {
                            if m.services.iter().any(|x| x.id == svc.id) {
                                problems.push(format!("{pre}служба {sid}: такая служба у машины уже есть"));
                            } else {
                                m.services.push(svc);
                            }
                        }
                    }
                }
                _ => problems.push(format!("{pre}services: ожидались фигурные скобки")),
            },
            "commands" => match v {
                Value::Object(map) => {
                    for (cid, cv) in map {
                        let name = format!("{pre}команда {}: ", clean(cid, 20));
                        // короткая запись - просто строка с командой
                        let mut icon = ">_".to_string();
                        let (label, run) = match cv {
                            Value::String(run) => (String::new(), run.trim().to_string()),
                            Value::Object(o) => {
                                if let Some(k) = o.keys().find(|k| !["label", "run", "icon"].contains(&k.as_str())) {
                                    problems.push(format!("{name}неизвестный ключ «{}»", clean(k, 20)));
                                    continue;
                                }
                                if let Some(want) = o.get("icon").map(text).filter(|x| !x.is_empty()) {
                                    match ICONS.iter().find(|(n, _)| *n == want) {
                                        Some((_, sign)) => icon = sign.to_string(),
                                        None => {
                                            let names: Vec<&str> = ICONS.iter().map(|(n, _)| *n).collect();
                                            problems.push(format!("{name}нет значка «{}»; есть: {}", clean(&want, 20), names.join(", ")));
                                        }
                                    }
                                }
                                (o.get("label").map(text).unwrap_or_default(), o.get("run").map(text).unwrap_or_default().trim().to_string())
                            }
                            _ => (String::new(), String::new()),
                        };
                        // «{SUDO}» из описаний служб здесь означает обычный sudo: пароль спросит терминал
                        let run = run.replace("{SUDO}", "sudo");
                        if !safe_name(cid) {
                            problems.push(format!("{name}недопустимое имя"));
                        } else if run.is_empty() {
                            problems.push(format!("{name}не задана команда (run)"));
                        } else if !command_ok(&run) || run.ends_with('\\') || run.contains('{') {
                            problems.push(format!("{name}в команде нельзя кавычки, знак %, фигурные скобки и обратную черту в конце"));
                        } else {
                            let label = if label.is_empty() { run.clone() } else { clean(&label, 60) };
                            m.commands.push(Cmd { id: cid.clone(), label, run, icon });
                        }
                    }
                }
                _ => problems.push(format!("{pre}commands: ожидались фигурные скобки")),
            },
            "tunnels" => match v {
                Value::Object(map) => {
                    for (tid, tv) in map {
                        if let Some(t) = parse_tunnel(tid, tv, pre, problems) {
                            m.tunnels.push(t);
                        }
                    }
                }
                _ => problems.push(format!("{pre}tunnels: ожидались фигурные скобки")),
            },
            other => problems.push(format!("{pre}неизвестный ключ «{}»", clean(other, 20))),
        }
    }
    for t in &m.tunnels {
        for r in &t.requires {
            if !m.services.iter().any(|s| s.id == *r) {
                problems.push(format!("{pre}туннель {} требует службу «{r}», которой нет у машины", t.id));
            }
        }
    }
    if m.local {
        // этот компьютер: ssh не участвует, поэтому адрес, вход «через» и туннели не имеют смысла
        if !m.tunnels.is_empty() {
            problems.push(format!("{pre}туннели этому компьютеру не нужны - пропущены"));
            m.tunnels.clear();
        }
        if cfg!(windows) && !m.services.is_empty() {
            problems.push(format!("{pre}службы на этом компьютере поддерживаются только в Linux - пропущены"));
            m.services.clear();
        }
        m.jump.clear();
        m.host = "localhost".into();
        if m.user.is_empty() {
            m.user = "local".into();
        }
    }
    m
}

fn parse_service(id: &str, v: &Value, pre: &str, problems: &mut Vec<String>) -> Option<Service> {
    let name = format!("{pre}служба {}: ", clean(id, 20));
    let mut fail = |why: &str| {
        problems.push(format!("{name}{why}"));
        None
    };
    if !safe_name(id) {
        return fail("недопустимое имя");
    }
    let mut s = Service { id: id.into(), label: id.into(), unit: String::new(), iface: String::new(), on: String::new(), off: String::new(), idle: false };
    let mut kind = String::new();
    let mut knobs = false;
    match v {
        Value::Object(d) => {
            for (k, val) in d {
                let t = text(val);
                match k.as_str() {
                    "label" => {
                        if !clean(&t, 40).is_empty() {
                            s.label = clean(&t, 40);
                        }
                    }
                    "type" => kind = t,
                    "systemctl" if safe_unit(&t) => {
                        knobs = true;
                        s.unit = t;
                    }
                    "systemctl" => return fail("systemctl: недопустимое имя службы"),
                    "iface" if safe_iface(&t) => {
                        knobs = true;
                        s.iface = t;
                    }
                    "iface" => return fail("iface: недопустимое имя интерфейса"),
                    "toggle" => {
                        knobs = true;
                        let Value::Object(tg) = val else { return fail("toggle: ожидались фигурные скобки с on и off") };
                        for (tk, tv) in tg {
                            let cmd = text(tv);
                            if tk != "on" && tk != "off" {
                                return fail("toggle: допустимы только on и off");
                            }
                            if !command_ok(&cmd) {
                                return fail("toggle: в команде нельзя кавычки, % и обратный апостроф (сложное положите в файл на машине)");
                            }
                            // sudo пишется как в терминале; программа сама решит, спрашивать ли пароль
                            let cmd = replace_sudo(&cmd);
                            if tk == "on" {
                                s.on = cmd
                            } else {
                                s.off = cmd
                            }
                        }
                    }
                    _ => return fail("неизвестный ключ"),
                }
            }
        }
        other => kind = text(other), // короткая запись: "docker": "unit:docker"
    }
    if !kind.is_empty() {
        if knobs {
            return fail("укажите либо type, либо systemctl / iface / toggle");
        }
        let Some((unit, iface, on, off, idle)) = preset(&kind) else { return fail("type может быть только netbird, kerio или unit:ИМЯ") };
        s.unit = unit;
        s.iface = iface;
        s.on = on;
        s.off = off;
        s.idle = idle;
    } else {
        if s.unit.is_empty() && s.iface.is_empty() {
            return fail("нужен systemctl или iface - иначе не узнать, включена ли служба");
        }
        if s.unit.is_empty() && (s.on.is_empty() || s.off.is_empty()) {
            return fail("без systemctl нужны обе команды toggle: on и off");
        }
        s.idle = !s.on.is_empty();
    }
    if s.on.is_empty() {
        s.on = format!("{{SUDO}} systemctl start {}", s.unit);
    }
    if s.off.is_empty() {
        s.off = format!("{{SUDO}} systemctl stop {}", s.unit);
    }
    Some(s)
}

/// Слово `sudo` (и `sudo -n`) в команде заменяется меткой «{SUDO}».
fn replace_sudo(cmd: &str) -> String {
    let mut out = Vec::new();
    let mut words = cmd.split(' ').peekable();
    while let Some(w) = words.next() {
        if w == "sudo" {
            out.push("{SUDO}");
            if words.peek() == Some(&"-n") {
                words.next();
            }
        } else {
            out.push(w);
        }
    }
    out.join(" ")
}

fn parse_tunnel(id: &str, v: &Value, pre: &str, problems: &mut Vec<String>) -> Option<Tunnel> {
    let name = format!("{pre}туннель {}: ", clean(id, 20));
    let mut fail = |why: &str| {
        problems.push(format!("{name}{why}"));
        None
    };
    let Value::Object(d) = v else { return fail("ожидались фигурные скобки") };
    if !safe_name(id) {
        return fail("недопустимое имя");
    }
    let mut t = Tunnel {
        id: id.into(),
        label: id.into(),
        socks: false,
        port: 0,
        remote_host: String::new(),
        remote_port: 0,
        url: String::new(),
        profile: String::new(),
        browser: String::new(),
        requires: Vec::new(),
    };
    let (mut kind, mut to, mut path, mut https) = (String::new(), String::new(), String::new(), false);
    for (k, val) in d {
        let s = text(val);
        match k.as_str() {
            "label" => {
                if !clean(&s, 40).is_empty() {
                    t.label = clean(&s, 40);
                }
            }
            "type" => kind = s,
            "port" => t.port = port_of(val).unwrap_or(0),
            "to" => to = s,
            "url" => t.url = s,
            "path" => path = s,
            "https" => https = val.as_bool().unwrap_or(false),
            "profile" => t.profile = s,
            "browser" if s.is_empty() => {}
            "browser" => match local_path(&s) {
                Some(p) => t.browser = p,
                None => return fail("browser: нужен полный путь к программе браузера"),
            },
            "requires" => match val {
                Value::String(list) => t.requires = list.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                Value::Array(a) => t.requires = a.iter().map(text).collect(),
                _ => {}
            },
            _ => return fail("неизвестный ключ"),
        }
    }
    if kind.is_empty() {
        kind = if to.is_empty() { "socks".into() } else { "forward".into() };
    }
    t.socks = match kind.as_str() {
        "socks" => true,
        "forward" => false,
        _ => return fail("type должен быть forward или socks"),
    };
    if t.port < 1024 {
        return fail("port (локальный) должен быть от 1024 до 65535");
    }
    if t.requires.iter().any(|r| !safe_name(r)) {
        return fail("недопустимое имя в requires");
    }
    if t.socks {
        if !path.is_empty() || https {
            return fail("path и https - только для проброса порта; для socks пишите url целиком");
        }
        if !safe_url(&t.url) {
            return fail("ссылка должна быть обычным адресом http(s) без пробелов и кавычек");
        }
        if !t.profile.is_empty() && !safe_name(&t.profile) {
            return fail("недопустимое имя профиля");
        }
    } else {
        match to.rsplit_once(':') {
            Some((h, p)) if safe_host(h) && p.parse::<u16>().map(|x| x > 0).unwrap_or(false) => {
                t.remote_host = h.into();
                t.remote_port = p.parse().unwrap();
            }
            _ => return fail("to: нужен адрес:порт за машиной"),
        }
        if !t.url.is_empty() && !path.is_empty() {
            return fail("укажите либо path, либо url");
        }
        if t.url.is_empty() {
            // ссылку на свой конец туннеля программа собирает сама
            if path.is_empty() {
                path = "/".into();
            }
            if !safe_path_part(&path) {
                return fail("path: должен начинаться с / и не содержать пробелов и кавычек");
            }
            t.url = format!("{}://localhost:{}{}", if https { "https" } else { "http" }, t.port, path);
        }
        // страница обязана вести на локальный конец этого же туннеля
        let local = ["http://localhost:", "https://localhost:", "http://127.0.0.1:", "https://127.0.0.1:"]
            .iter()
            .any(|p| t.url.strip_prefix(p).map(|r| r.starts_with(&format!("{}/", t.port))).unwrap_or(false));
        if !safe_url(&t.url) || !local {
            return fail(&format!("ссылка должна вести на http://localhost:{}/...", t.port));
        }
    }
    Some(t)
}
