//! Что показать в меню: чистая функция от настроек и состояния машин. Отдельно от самого меню,
//! чтобы тексты и доступность пунктов можно было проверить без окна (режим `--selftest`).

use crate::config::{Cluster, Config, Machine, Service, Tunnel};
use crate::kube::{self, Health, Pod};
use crate::icon::Color;
use crate::poll::{Container, Status, SvcState};

/// Состояние одной машины во время работы.
#[derive(Default)]
pub struct MState {
    /// Последний удачный ответ.
    pub status: Option<Status>,
    /// Почему нет связи; пусто - связь есть.
    pub error: String,
    /// «выключается» / «выключена» / «перезагружается» после нашей же команды.
    pub down_note: String,
    pub refreshing: bool,
    pub busy: bool,
    pub answered: bool,
    /// Время последнего удачного опроса, как показать в меню.
    pub last_ok: String,
}

impl MState {
    pub fn online(&self) -> bool {
        self.answered && self.error.is_empty() && self.status.is_some() && self.down_note.is_empty()
    }
}

/// Состояние кластера во время работы.
#[derive(Default)]
pub struct KState {
    /// Последний удачный ответ.
    pub answer: Option<kube::Answer>,
    /// Почему нет связи; пусто - связь есть.
    pub error: String,
    pub refreshing: bool,
    pub answered: bool,
    pub last_ok: String,
}

pub enum Kind {
    /// Серая строка со сведениями.
    Info,
    Action,
    Check(bool),
    Separator,
    Sub(Vec<Item>),
}

pub struct Item {
    /// Что сделать по щелчку (разбирается в `app`), для строк сведений - просто уникальная метка.
    pub id: String,
    pub text: String,
    pub enabled: bool,
    pub kind: Kind,
    pub dot: Option<Color>,
}

impl Item {
    fn info(id: String, text: String) -> Item {
        Item { id, text, enabled: false, kind: Kind::Info, dot: None }
    }
    fn action(id: String, text: String, enabled: bool) -> Item {
        Item { id, text, enabled, kind: Kind::Action, dot: None }
    }
    fn sep(id: String) -> Item {
        Item { id, text: String::new(), enabled: false, kind: Kind::Separator, dot: None }
    }
}

// ---------------------------------------------------------------- тексты

/// Число с запятой и одним знаком после неё, без лишнего нуля.
pub fn num(v: f64) -> String {
    let s = format!("{:.1}", v);
    let s = s.strip_suffix(".0").unwrap_or(&s);
    if crate::lang::ru() {
        s.replace('.', ",")
    } else {
        s.to_string()
    }
}

pub fn cores(n: u32) -> String {
    if !crate::lang::ru() {
        return format!("{n} {}", if n == 1 { "core" } else { "cores" });
    }
    let (a, b) = (n % 10, n % 100);
    let w = if a == 1 && b != 11 {
        "ядро"
    } else if (2..=4).contains(&a) && !(12..=14).contains(&b) {
        "ядра"
    } else {
        "ядер"
    };
    format!("{n} {w}")
}

fn uptime(s: u64) -> String {
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        tr!("{d} дн {h} ч", "{d} d {h} h")
    } else if h > 0 {
        tr!("{h} ч {m} мин", "{h} h {m} min")
    } else {
        tr!("{m} мин", "{m} min")
    }
}

pub fn state_text(s: &MState) -> &str {
    if !s.down_note.is_empty() {
        // пометка хранится по-русски (с ней сравнивают), показывается на языке интерфейса
        match s.down_note.as_str() {
            "выключается" => crate::lang::t("выключается", "shutting down"),
            "выключена" => crate::lang::t("выключена", "powered off"),
            "перезагружается" => crate::lang::t("перезагружается", "rebooting"),
            _ => &s.down_note,
        }
    } else if s.online() {
        crate::lang::t("работает", "running")
    } else if !s.error.is_empty() {
        crate::lang::t("недоступна", "unreachable")
    } else {
        crate::lang::t("проверяется…", "checking…")
    }
}

pub fn title(m: &Machine, s: &MState) -> String {
    let host = match &s.status {
        Some(st) if !st.name.is_empty() && !st.name.eq_ignore_ascii_case(&m.label) => format!(" · {}", st.name),
        _ => String::new(),
    };
    // «работает» не пишется: это и так видно по зелёной точке
    if s.online() && s.down_note.is_empty() {
        return format!("{}{}", m.label, host);
    }
    format!("{}{} — {}", m.label, host, state_text(s))
}

fn address(m: &Machine) -> String {
    format!("{}@{}{}", m.user, m.host, if m.port != 22 { format!(":{}", m.port) } else { String::new() })
}

fn info_lines(m: &Machine, s: &MState) -> Vec<String> {
    let mut l = Vec::new();
    if let Some(st) = &s.status {
        if st.cpus > 0 {
            if !st.os.is_empty() {
                l.push(st.os.clone());
            }
            let load = st.cpu_pct.map(|p| tr!(", загрузка {p} %", ", load {p} %")).unwrap_or_default();
            let avg = if st.has_load { tr!(", нагрузка {}", ", load average {}", num(st.load1)) } else { String::new() };
            l.push(tr!("ЦП: {}{}{}", "CPU: {}{}{}", cores(st.cpus), load, avg));
            l.push(tr!("Память: занято {} из {} ГБ", "Memory: {} of {} GB used", num((st.mem_gb - st.mem_free_gb).max(0.0)), num(st.mem_gb)));
            let used = st.root_used_pct.map(|p| tr!(" (занят на {p} %)", " ({p} % used)")).unwrap_or_default();
            l.push(tr!("Диск «{}»: свободно {} из {} ГБ{}", "Disk \"{}\": {} of {} GB free{}", st.disk_label, num(st.disk_free_gb), num(st.disk_gb), used));
            if let Some(u) = st.uptime_s {
                l.push(tr!("Без перезагрузки: {}", "Uptime: {}", uptime(u)));
            }
        }
    }
    if m.local {
        l.push(crate::lang::t("Этот компьютер, без SSH", "This computer, no SSH").into());
    } else {
        let via = if m.jump.is_empty() { String::new() } else { tr!(" (вход через {})", " (via {})", m.jump) };
        l.push(tr!("Адрес: {}{}", "Address: {}{}", address(m), via));
    }
    if !s.last_ok.is_empty() {
        l.push(tr!("Проверено в {}", "Checked at {}", s.last_ok));
    }
    l
}

pub fn svc_state(s: &MState, svc: &Service) -> Option<(SvcState, String)> {
    s.status.as_ref().and_then(|st| st.services.get(&svc.id)).map(|x| (x.state, x.ip.clone()))
}

fn svc_text(svc: &Service, state: Option<(SvcState, String)>) -> String {
    match state {
        None => tr!("⚠ {}: машина не сообщила состояние", "⚠ {}: the machine did not report its state", svc.label),
        Some((st, ip)) => {
            let word = match st {
                SvcState::On => crate::lang::t("включён", "on"),
                SvcState::Starting => crate::lang::t("подключается", "connecting"),
                SvcState::Off => crate::lang::t("выключен", "off"),
            };
            let addr = if st == SvcState::On && !ip.is_empty() { format!(" ({ip})") } else { String::new() };
            let act = if st == SvcState::Off { crate::lang::t("включить", "turn on") } else { crate::lang::t("выключить…", "turn off…") };
            format!("{}: {}{}  →  {}", svc.label, word, addr, act)
        }
    }
}

/// Названия служб, которые нужно включить для туннеля; пусто - всё готово.
pub fn missing(m: &Machine, s: &MState, t: &Tunnel) -> Vec<String> {
    t.requires
        .iter()
        .filter_map(|id| match m.services.iter().find(|x| x.id == *id) {
            None => Some(id.clone()),
            Some(svc) => match svc_state(s, svc) {
                Some((SvcState::On, _)) => None,
                _ => Some(svc.label.clone()),
            },
        })
        .collect()
}

pub fn container_state(c: &Container) -> &str {
    match c.state.as_str() {
        "running" => crate::lang::t("работает", "running"),
        "exited" => crate::lang::t("остановлен", "stopped"),
        "created" => crate::lang::t("создан, не запускался", "created, never started"),
        "paused" => crate::lang::t("на паузе", "paused"),
        "restarting" => crate::lang::t("перезапускается", "restarting"),
        "dead" => crate::lang::t("сбой", "failed"),
        "" => crate::lang::t("состояние неизвестно", "state unknown"),
        other => other,
    }
}

pub fn summary(c: &Config, states: &[MState]) -> String {
    tr!("{}: работает {} из {}", "{}: {} of {} online", crate::config::APP, states.iter().filter(|s| s.online()).count(), c.machines.len())
}

// ---------------------------------------------------------------- меню

fn machine_color(s: &MState) -> Color {
    if s.busy {
        Color::AMBER
    } else if !s.down_note.is_empty() {
        if s.down_note == "выключена" {
            Color::GRAY
        } else {
            Color::AMBER
        }
    } else if s.online() {
        Color::GREEN
    } else if s.error.is_empty() {
        Color::GRAY
    } else {
        Color::RED
    }
}

fn docker_menu(i: usize, s: &MState, st: &Status, list: &[Container]) -> Item {
    let can = s.online() && !s.busy;
    let mut items = Vec::new();
    if !st.docker_error.is_empty() {
        items.push(Item::info(format!("i:{i}:dk:err"), format!("⚠ {}", st.docker_error)));
    } else if list.is_empty() {
        items.push(Item::info(format!("i:{i}:dk:none"), crate::lang::t("Контейнеров нет", "No containers").into()));
    }
    for c in list {
        let id = |verb: &str| format!("m:{i}:ctr:{verb}:{}", c.name);
        let color = if c.running() {
            Color::GREEN
        } else if c.state == "restarting" || c.state == "paused" {
            Color::AMBER
        } else if c.state == "dead" {
            Color::RED
        } else {
            Color::GRAY
        };
        let mut sub = vec![
            Item::info(format!("i:{i}:c:{}:img", c.name), c.image.clone()),
            Item::info(format!("i:{i}:c:{}:st", c.name), c.status.clone()),
            Item::sep(format!("s:{i}:c:{}:1", c.name)),
            Item::action(id("start"), crate::lang::t("▶  Запустить", "▶  Start").into(), can && !c.running()),
            Item::action(id("stop"), crate::lang::t("■  Остановить…", "■  Stop…").into(), can && c.state != "exited" && c.state != "created"),
            Item::action(id("restart"), crate::lang::t("↻  Перезапустить…", "↻  Restart…").into(), can && c.running()),
            Item::sep(format!("s:{i}:c:{}:2", c.name)),
            Item::action(id("shell"), crate::lang::t("Открыть терминал в контейнере", "Open terminal in container").into(), s.online() && c.running()),
            Item::action(id("logs"), crate::lang::t("Показать журнал", "Show logs").into(), s.online()),
        ];
        if !c.dirs.is_empty() {
            let dirs = c.dirs.iter().enumerate().map(|(n, (here, inside))| Item::action(id(&format!("dir{n}")), format!("{inside}   →   {here}"), true)).collect();
            sub.push(Item { id: format!("sub:{i}:c:{}:dirs", c.name), text: crate::lang::t("Открыть папку", "Open folder").into(), enabled: true, kind: Kind::Sub(dirs), dot: None });
        }
        items.push(Item { id: format!("sub:{i}:c:{}", c.name), text: if c.state == "running" { c.name.clone() } else { format!("{} — {}", c.name, container_state(c)) }, enabled: true, kind: Kind::Sub(sub), dot: Some(color) });
    }
    let head = if !st.docker_error.is_empty() && list.is_empty() {
        crate::lang::t("Контейнеры Docker: нет данных", "Docker containers: no data").to_string()
    } else {
        tr!("Контейнеры Docker: работает {} из {}", "Docker containers: {} of {} running", list.iter().filter(|c| c.running()).count(), list.len())
    };
    Item { id: format!("sub:{i}:docker"), text: head, enabled: true, kind: Kind::Sub(items), dot: None }
}

fn machine_menu(i: usize, m: &Machine, s: &MState, open_tunnels: &[String], starting: &[String]) -> Item {
    let mut items = Vec::new();
    if !s.error.is_empty() {
        items.push(Item::info(format!("i:{i}:err"), format!("⚠ {}", s.error)));
        if s.status.is_some() {
            items.push(Item::info(format!("i:{i}:stale"), crate::lang::t("Ниже - данные последней удачной проверки", "Below: data from the last successful check").into()));
        }
    }
    for (n, l) in info_lines(m, s).into_iter().enumerate() {
        items.push(Item::info(format!("i:{i}:l{n}"), l));
    }
    let can = s.online() && !s.busy;
    if !m.local {
        // свой компьютер из программы не выключают
        items.push(Item::sep(format!("s:{i}:1")));
        items.push(Item::action(format!("m:{i}:stop"), crate::lang::t("■  Выключить…", "■  Shut down…").into(), can));
        items.push(Item::action(format!("m:{i}:reboot"), crate::lang::t("↻  Перезагрузить…", "↻  Reboot…").into(), can));
    }

    if !m.services.is_empty() || !m.tunnels.is_empty() || !m.commands.is_empty() {
        items.push(Item::sep(format!("s:{i}:2")));
    }
    for svc in &m.services {
        let state = svc_state(s, svc);
        let color = match state {
            None => Color::RED,
            Some((SvcState::On, _)) => Color::GREEN,
            Some((SvcState::Starting, _)) => Color::AMBER,
            Some((SvcState::Off, _)) => Color::GRAY,
        };
        items.push(Item { id: format!("m:{i}:svc:{}", svc.id), text: svc_text(svc, state.clone()), enabled: can && state.is_some(), kind: Kind::Action, dot: Some(color) });
    }
    // один прокси на машину: его состояние приходит в тех же списках, что и туннели ("proxy:<машина>[:<порт>]")
    if m.tunnels.iter().any(|t| t.socks) {
        let id = format!("m:{i}:proxy");
        let port = open_tunnels.iter().find_map(|k| k.strip_prefix(&format!("proxy:{}:", m.id)));
        if let Some(port) = port {
            items.push(Item { id, text: tr!("Прокси: включён (порт {port})  →  выключить", "Proxy: on (port {port})  →  turn off"), enabled: true, kind: Kind::Action, dot: Some(Color::GREEN) });
        } else if starting.contains(&format!("proxy:{}", m.id)) {
            items.push(Item { id, text: crate::lang::t("Прокси: включается…", "Proxy: starting…").into(), enabled: false, kind: Kind::Action, dot: Some(Color::AMBER) });
        } else {
            items.push(Item { id, text: crate::lang::t("Прокси: выключен  →  включить", "Proxy: off  →  turn on").into(), enabled: can, kind: Kind::Action, dot: Some(Color::GRAY) });
        }
    }
    for t in &m.tunnels {
        let key = format!("{}/{}", m.id, t.id);
        let id = format!("m:{i}:tun:{}", t.id);
        let miss = missing(m, s, t);
        let need = if miss.is_empty() { String::new() } else { tr!("  (сначала включите: {})", "  (turn on first: {})", miss.join(", ")) };
        if t.socks {
            items.push(Item { id, text: tr!("{}: открыть в браузере через прокси{need}", "{}: open in browser via proxy{need}", t.label), enabled: can && miss.is_empty(), kind: Kind::Action, dot: None });
        } else if open_tunnels.contains(&key) {
            items.push(Item { id, text: tr!("{}: туннель открыт  →  закрыть", "{}: tunnel open  →  close", t.label), enabled: true, kind: Kind::Check(true), dot: None });
        } else if starting.contains(&key) {
            items.push(Item { id, text: tr!("{}: открывается…", "{}: opening…", t.label), enabled: false, kind: Kind::Check(false), dot: None });
        } else {
            items.push(Item { id, text: format!("{}: {}{need}", t.label, crate::lang::t("открыть страницу", "open page")), enabled: s.online() && !s.busy && miss.is_empty(), kind: Kind::Check(false), dot: None });
        }
    }
    for c in &m.commands {
        // команда открывается в терминале: там видно, что она делает, и там же sudo спросит пароль
        items.push(Item::action(format!("m:{i}:cmd:{}", c.id), if c.icon.is_empty() { c.label.clone() } else { format!("{}  {}", c.icon, c.label) }, m.local || s.online()));
    }
    if let Some(st) = &s.status {
        if let Some(list) = &st.containers {
            items.push(Item::sep(format!("s:{i}:3")));
            items.push(docker_menu(i, s, st, list));
        }
    }
    if !m.local {
        items.push(Item::sep(format!("s:{i}:4")));
        let via = if m.jump.is_empty() { String::new() } else { tr!(" (через {})", " (via {})", m.jump) };
        items.push(Item::action(format!("m:{i}:term"), tr!("Открыть SSH-терминал{via}", "Open SSH terminal{via}"), true));
        items.push(Item::action(format!("m:{i}:files"), crate::lang::t("Открыть файлы…", "Open files…").into(), true));
    }

    let busy = if s.busy { crate::lang::t(" (выполняется…)", " (working…)") } else { "" };
    Item { id: format!("sub:{i}"), text: format!("{}{busy}", title(m, s)), enabled: true, kind: Kind::Sub(items), dot: Some(machine_color(s)) }
}

fn health_color(h: Health) -> Color {
    match h {
        Health::Good => Color::GREEN,
        Health::Done => Color::GRAY,
        Health::Wait => Color::AMBER,
        Health::Bad => Color::RED,
    }
}

/// Худшее состояние из подов: по нему цвет точки у пространства имён.
fn worst(pods: &[&Pod]) -> Option<Health> {
    let rank = |h: Health| match h {
        Health::Bad => 3,
        Health::Wait => 2,
        Health::Good => 1,
        Health::Done => 0,
    };
    pods.iter().map(|p| p.health()).max_by_key(|h| rank(*h))
}

fn pods_word(n: usize) -> String {
    if crate::lang::ru() {
        let (m10, m100) = (n % 10, n % 100);
        let w = if m10 == 1 && m100 != 11 { "под" } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) { "пода" } else { "подов" };
        format!("{n} {w}")
    } else if n == 1 {
        "1 pod".into()
    } else {
        format!("{n} pods")
    }
}

/// Самое большее подов одного пространства имён в меню.
const MENU_PODS: usize = 150;
/// Самое большее подов кластера в меню: огромное меню подвешивает значок.
const MENU_TOTAL: usize = 600;

fn pod_menu(k: usize, p: &Pod, now: i64) -> Item {
    let key = format!("{}:{}", p.ns, p.name);
    let mut sub = vec![
        Item::info(format!("i:k{k}:p:{key}:st"), tr!("Состояние: {} · готово {}/{}", "State: {} · ready {}/{}", p.status, p.ready.0, p.ready.1)),
        Item::info(format!("i:k{k}:p:{key}:rs"), tr!("Перезапусков: {} · возраст {}", "Restarts: {} · age {}", p.restarts, kube::age(p.created, now))),
    ];
    // строка есть всегда: появление узла у пода не должно пересобирать меню целиком
    sub.push(Item::info(format!("i:k{k}:p:{key}:node"), tr!("Узел: {}", "Node: {}", if p.node.is_empty() { "—" } else { &p.node })));
    sub.push(Item::sep(format!("s:k{k}:p:{key}:1")));
    // у пода с несколькими контейнерами каждый пункт - выбор контейнера
    let running = p.status == "Running" || p.status == "NotReady";
    for (verb, text, can) in [
        ("con", crate::lang::t("Консоль в поде", "Console in pod"), running),
        ("fil", crate::lang::t("Файлы пода…", "Pod files…"), running),
        ("log", crate::lang::t("Показать журнал", "Show logs"), true),
    ] {
        match p.containers.as_slice() {
            [] => sub.push(Item::action(format!("i:k{k}:p:{key}:no{verb}"), text.into(), false)),
            [one] => sub.push(Item::action(format!("k:{k}:{verb}:{key}:{one}"), text.into(), can)),
            many => {
                let list = many.iter().map(|c| Item::action(format!("k:{k}:{verb}:{key}:{c}"), c.clone(), can)).collect();
                sub.push(Item { id: format!("sub:k{k}:p:{key}:{verb}"), text: text.into(), enabled: can, kind: Kind::Sub(list), dot: None });
            }
        }
    }
    let restarts = if p.restarts > 0 { format!("  ↻{}", p.restarts) } else { String::new() };
    let text = if p.health() == Health::Good { format!("{}{restarts}", p.name) } else { format!("{} — {}{restarts}", p.name, p.status) };
    Item { id: format!("sub:k{k}:p:{key}"), text, enabled: true, kind: Kind::Sub(sub), dot: Some(health_color(p.health())) }
}

fn cluster_menu(k: usize, cl: &Cluster, ks: Option<&KState>, machines: &[Machine]) -> Item {
    let mut items = Vec::new();
    let answered = ks.map(|s| s.answered).unwrap_or(false);
    let error = ks.map(|s| s.error.as_str()).unwrap_or("");
    let answer = ks.and_then(|s| s.answer.as_ref());
    if !answered {
        items.push(Item::info(format!("i:k{k}:wait"), crate::lang::t("Проверка…", "Checking…").into()));
    }
    if !error.is_empty() {
        items.push(Item::info(format!("i:k{k}:err"), format!("⚠ {error}")));
        if answer.is_some() {
            items.push(Item::info(format!("i:k{k}:stale"), crate::lang::t("Ниже - данные последней удачной проверки", "Below: data from the last successful check").into()));
        }
    }
    if !cl.context.is_empty() {
        items.push(Item::info(format!("i:k{k}:ctx"), tr!("Контекст: {}", "Context: {}", cl.context)));
    }
    if !cl.via.is_empty() {
        let via = machines.iter().find(|m| m.id == cl.via).map(|m| m.label.clone()).unwrap_or_else(|| cl.via.clone());
        items.push(Item::info(format!("i:k{k}:via"), tr!("Вход через: {}", "Connected via: {}", via)));
    }
    if let Some(s) = ks.filter(|s| !s.last_ok.is_empty()) {
        items.push(Item::info(format!("i:k{k}:time"), tr!("Проверено в {}", "Checked at {}", s.last_ok)));
    }
    let mut title = cl.label.clone();
    let mut dot = if !error.is_empty() { Color::RED } else if answered { Color::GREEN } else { Color::GRAY };
    if let Some(a) = answer {
        for (n, w) in a.warnings.iter().take(6).enumerate() {
            items.push(Item::info(format!("i:k{k}:warn{n}"), format!("⚠ {w}")));
        }
        items.push(Item::sep(format!("s:k{k}:1")));
        if a.pods.is_empty() {
            let none = if cl.only.is_some() { crate::lang::t("Под фильтры кластера ни один под не подходит", "No pods match the cluster filters") } else { crate::lang::t("Подов нет", "No pods") };
            items.push(Item::info(format!("i:k{k}:none"), none.into()));
        }
        let now = kube::now();
        let mut namespaces: Vec<&str> = a.pods.iter().map(|p| p.ns.as_str()).collect();
        namespaces.dedup();
        let mut room = MENU_TOTAL;
        for ns in namespaces {
            let pods: Vec<&Pod> = a.pods.iter().filter(|p| p.ns == ns).collect();
            let shown = pods.len().min(MENU_PODS).min(room);
            room -= shown;
            let mut list: Vec<Item> = pods.iter().take(shown).map(|p| pod_menu(k, p, now)).collect();
            if pods.len() > shown {
                list.push(Item::info(format!("i:k{k}:ns:{ns}:more"), tr!("…и ещё {} - сузьте фильтры в настройках кластера", "…and {} more - narrow the filters in the cluster settings", pods.len() - shown)));
            }
            let bad = pods.iter().filter(|p| p.health() == Health::Bad).count();
            let text = if bad > 0 { tr!("{} — {}, с ошибкой: {}", "{} — {}, failing: {}", ns, pods_word(pods.len()), bad) } else { format!("{ns} — {}", pods_word(pods.len())) };
            items.push(Item { id: format!("sub:k{k}:ns:{ns}"), text, enabled: true, kind: Kind::Sub(list), dot: worst(&pods).map(health_color) });
        }
        let bad = a.pods.iter().filter(|p| p.health() == Health::Bad).count();
        title = if bad > 0 { tr!("{} — {}, с ошибкой: {}", "{} — {}, failing: {}", cl.label, pods_word(a.pods.len()), bad) } else { format!("{} — {}", cl.label, pods_word(a.pods.len())) };
        if error.is_empty() && bad > 0 {
            dot = Color::AMBER;
        }
    }
    Item { id: format!("sub:k{k}"), text: title, enabled: true, kind: Kind::Sub(items), dot: Some(dot) }
}

/// Всё меню целиком.
pub fn build(c: &Config, states: &[MState], open_tunnels: &[String], starting: &[String], autostart: bool) -> Vec<Item> {
    build_with(c, states, &[], open_tunnels, starting, autostart)
}

/// Всё меню целиком, с состоянием кластеров.
pub fn build_with(c: &Config, states: &[MState], kube: &[KState], open_tunnels: &[String], starting: &[String], autostart: bool) -> Vec<Item> {
    let mut items = vec![Item::info("i:summary".into(), summary(c, states))];
    for (n, p) in c.problems.iter().take(8).enumerate() {
        items.push(Item::info(format!("i:problem:{n}"), format!("⚠ tray-remote-control.json: {p}")));
    }
    if c.problems.len() > 8 {
        items.push(Item::info("i:problem:more".into(), tr!("⚠ …и ещё замечаний: {}", "⚠ …and {} more issues", c.problems.len() - 8)));
    }
    if c.machines.is_empty() {
        items.push(Item::info("i:empty".into(), crate::lang::t("Машины не заданы: откройте «Настройки ▸ Конфигурация…», затем «Перечитать настройки»", "No machines defined: open \"Settings ▸ Configuration…\", then \"Reload settings\"").into()));
    }
    items.push(Item::sep("s:top".into()));
    for (i, m) in c.machines.iter().enumerate() {
        items.push(machine_menu(i, m, &states[i], open_tunnels, starting));
    }
    if !c.clusters.is_empty() && !c.machines.is_empty() {
        items.push(Item::sep("s:clusters".into()));
    }
    for (k, cl) in c.clusters.iter().enumerate() {
        items.push(cluster_menu(k, cl, kube.get(k), &c.machines));
    }
    if !c.machines.is_empty() || !c.clusters.is_empty() {
        items.push(Item::sep("s:machines".into()));
    }
    let all_busy = !states.is_empty() && states.iter().all(|s| s.refreshing);
    items.push(Item::action("refresh".into(), if all_busy { crate::lang::t("Обновляется…", "Refreshing…").into() } else { crate::lang::t("Обновить сейчас", "Refresh now").into() }, !all_busy && (!c.machines.is_empty() || !c.clusters.is_empty())));
    // всё служебное - в одном подменю; состояние «Доступ агентов» дописывает значок (agents::enabled_for)
    let tools = vec![
        Item::action("settings".into(), crate::lang::t("Конфигурация…", "Configuration…").into(), true),
        Item::action("pair".into(), crate::lang::t("Подключить устройство…", "Connect a device…").into(), true),
        Item::sep("s:tools:1".into()),
        Item { id: "mcp".into(), text: crate::lang::t("Доступ агентов (MCP)", "Agent access (MCP)").into(), enabled: true, kind: Kind::Check(false), dot: None },
        Item::action("mcplog".into(), crate::lang::t("Журнал агентов…", "Agent log…").into(), true),
        Item::sep("s:tools:2".into()),
        Item::action("edit".into(), crate::lang::t("Открыть tray-remote-control.json в редакторе", "Open tray-remote-control.json in editor").into(), true),
        Item::action("reload".into(), crate::lang::t("Перечитать настройки", "Reload settings").into(), true),
        Item { id: "autostart".into(), text: crate::lang::t("Запускать вместе с системой", "Start with the system").into(), enabled: true, kind: Kind::Check(autostart), dot: None },
    ];
    items.push(Item { id: "settings-menu".into(), text: crate::lang::t("Настройки", "Settings").into(), enabled: true, kind: Kind::Sub(tools), dot: None });
    items.push(Item::action("quit".into(), crate::lang::t("Выход", "Quit").into(), true));
    items
}

/// Значок: цвет и знак по общему состоянию.
pub fn badge(c: &Config, states: &[MState]) -> (Color, String) {
    let online = states.iter().filter(|s| s.online()).count();
    let pending = states.iter().any(|s| !s.answered);
    let lost = states.iter().any(|s| s.answered && !s.error.is_empty() && s.down_note.is_empty());
    if states.iter().any(|s| s.busy) {
        (Color::AMBER, ".".into())
    } else if c.machines.is_empty() {
        (Color::GRAY, "?".into())
    } else if pending {
        (Color::GRAY, ".".into())
    } else if lost && online == 0 {
        (Color::RED, "!".into())
    } else {
        (if lost { Color::AMBER } else { Color::GREEN }, online.to_string())
    }
}

/// Меню обычным текстом - для самопроверки.
pub fn dump(items: &[Item], depth: usize, out: &mut String) {
    for it in items {
        let pad = "   ".repeat(depth);
        match &it.kind {
            Kind::Separator => out.push_str(&format!("{pad}---\n")),
            Kind::Sub(sub) => {
                out.push_str(&format!("{pad}[{}]\n", it.text));
                dump(sub, depth + 1, out);
            }
            Kind::Info => out.push_str(&format!("{pad}{}\n", it.text)),
            Kind::Check(on) => out.push_str(&format!("{pad}({}) {}{}   <{}>\n", if *on { "x" } else { " " }, it.text, if it.enabled { "" } else { "  [недоступно]" }, it.id)),
            Kind::Action => out.push_str(&format!("{pad}{}{}   <{}>\n", it.text, if it.enabled { "" } else { "  [недоступно]" }, it.id)),
        }
    }
}
