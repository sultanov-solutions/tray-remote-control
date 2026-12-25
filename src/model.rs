//! Что показать в меню: чистая функция от настроек и состояния машин. Отдельно от самого меню,
//! чтобы тексты и доступность пунктов можно было проверить без окна (режим `--selftest`).

use crate::config::{Cluster, Config, Machine, Quick, Service, Tunnel};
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
    /// На машине есть рабочий стол: в меню есть «Экран».
    pub screen: bool,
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
    s.replace('.', crate::lang::t("menu.decimal_point"))
}

pub fn cores(n: u32) -> String {
    let w = if !crate::lang::ru() {
        if n == 1 { crate::lang::t("menu.core_one") } else { crate::lang::t("menu.core_many") }
    } else {
        let (a, b) = (n % 10, n % 100);
        if a == 1 && b != 11 {
            crate::lang::t("menu.core_one")
        } else if (2..=4).contains(&a) && !(12..=14).contains(&b) {
            crate::lang::t("menu.core_few")
        } else {
            crate::lang::t("menu.core_many")
        }
    };
    format!("{n} {w}")
}

fn uptime(s: u64) -> String {
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        tr!("menu.d_d_h_h", d = d, h = h)
    } else if h > 0 {
        tr!("menu.h_h_m_min", h = h, m = m)
    } else {
        tr!("menu.m_min", m = m)
    }
}

pub fn state_text(s: &MState) -> &str {
    if !s.down_note.is_empty() {
        // пометка хранится по-русски (с ней сравнивают), показывается на языке интерфейса
        match s.down_note.as_str() {
            "выключается" => crate::lang::t("menu.shutting_down"),
            "выключена" => crate::lang::t("menu.powered_off"),
            "перезагружается" => crate::lang::t("menu.rebooting"),
            _ => &s.down_note,
        }
    } else if s.online() {
        crate::lang::t("menu.running")
    } else if !s.error.is_empty() {
        crate::lang::t("menu.unreachable")
    } else {
        crate::lang::t("menu.checking")
    }
}

pub fn title(m: &Machine, s: &MState) -> String {
    let label = if m.prod { tr!("menu.prod_label", label = m.label) } else { m.label.clone() };
    let host = match &s.status {
        Some(st) if !st.name.is_empty() && !st.name.eq_ignore_ascii_case(&m.label) => format!(" · {}", st.name),
        _ => String::new(),
    };
    // «работает» не пишется: это и так видно по зелёной точке
    if s.online() && s.down_note.is_empty() {
        return format!("{label}{host}");
    }
    format!("{}{} — {}", label, host, state_text(s))
}

fn address(m: &Machine) -> String {
    format!("{}@{}{}", m.user, m.host, if m.port != 22 { format!(":{}", m.port) } else { String::new() })
}

/// Пункт «скопировать»: текст едет в самом id (`copy:<место>#<текст>`), `place` - id подменю без двоеточий.
fn copy_item(place: &str, text: &str, shown: String) -> Item {
    Item::action(format!("copy:{}#{text}", place.replace(':', ".")), shown, true)
}

/// Команда ssh для своего терминала или программы: адрес, порт, ключ и промежуточные машины, без
/// файлов этой программы.
pub fn ssh_command(m: &Machine, all: &[Machine]) -> String {
    let quote = |p: &str| if p.contains(' ') { format!("\"{p}\"") } else { p.to_string() };
    let hop = |x: &Machine| if x.port == 22 { format!("{}@{}", x.user, x.host) } else { format!("{}@{}:{}", x.user, x.host, x.port) };
    let mut s = String::from("ssh");
    if m.port != 22 {
        s += &format!(" -p {}", m.port);
    }
    if !m.identity.is_empty() {
        s += &format!(" -i {}", quote(&m.identity));
    }
    // промежуточная машина всегда прямая (config.rs); её ключ в -J не передать, поэтому с ключом -
    // ProxyCommand. shortcut: путь к её ключу с пробелами - в одинарных кавычках, их понимают только
    // оболочки Linux и macOS
    if let Some(x) = all.iter().find(|x| !m.jump.is_empty() && x.id == m.jump) {
        if x.identity.is_empty() {
            s += &format!(" -J {}", hop(x));
        } else {
            let key = if x.identity.contains(' ') { format!("'{}'", x.identity) } else { x.identity.clone() };
            let port = if x.port == 22 { String::new() } else { format!(" -p {}", x.port) };
            s += &format!(" -o ProxyCommand=\"ssh -i {key}{port} -W %h:%p {}@{}\"", x.user, x.host);
        }
    }
    format!("{s} {}@{}", m.user, m.host)
}

fn info_lines(m: &Machine, s: &MState) -> Vec<String> {
    let mut l = Vec::new();
    if let Some(st) = &s.status {
        if st.cpus > 0 {
            if !st.os.is_empty() {
                l.push(st.os.clone());
            }
            let load = st.cpu_pct.map(|p| tr!("menu.load_p", p = p)).unwrap_or_default();
            let avg = if st.has_load { tr!("menu.load_average_v1", v1 = num(st.load1)) } else { String::new() };
            l.push(tr!("menu.cpu_v1loadavg", avg = avg, load = load, v1 = cores(st.cpus)));
            l.push(tr!("menu.memory_v1_of_v2_gb", v1 = num((st.mem_gb - st.mem_free_gb).max(0.0)), v2 = num(st.mem_gb)));
            let used = st.root_used_pct.map(|p| tr!("menu.p_used", p = p)).unwrap_or_default();
            l.push(tr!("menu.disk_disk_label_v2_of", disk_label = st.disk_label, used = used, v2 = num(st.disk_free_gb), v3 = num(st.disk_gb)));
            if let Some(u) = st.uptime_s {
                l.push(tr!("menu.uptime_v1", v1 = uptime(u)));
            }
        }
    }
    if m.local {
        l.push(crate::lang::t("menu.this_computer_no_ssh").into());
    } else {
        let via = if m.jump.is_empty() { String::new() } else { tr!("menu.via_jump", jump = m.jump) };
        l.push(tr!("menu.address_v1via", v1 = address(m), via = via));
    }
    if !s.last_ok.is_empty() {
        l.push(tr!("menu.checked_at_last_ok", last_ok = s.last_ok));
    }
    l
}

pub fn svc_state(s: &MState, svc: &Service) -> Option<(SvcState, String)> {
    s.status.as_ref().and_then(|st| st.services.get(&svc.id)).map(|x| (x.state, x.ip.clone()))
}

fn svc_text(svc: &Service, state: Option<(SvcState, String)>) -> String {
    match state {
        None => tr!("menu.label_the_machine_did_not", label = svc.label),
        Some((st, ip)) => {
            let word = match st {
                SvcState::On => crate::lang::t("menu.on"),
                SvcState::Starting => crate::lang::t("menu.connecting"),
                SvcState::Off => crate::lang::t("menu.off"),
            };
            let addr = if st == SvcState::On && !ip.is_empty() { format!(" ({ip})") } else { String::new() };
            let act = if st == SvcState::Off { crate::lang::t("menu.turn_on") } else { crate::lang::t("menu.turn_off") };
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
        "running" => crate::lang::t("menu.running"),
        "exited" => crate::lang::t("menu.stopped"),
        "created" => crate::lang::t("menu.created_never_started"),
        "paused" => crate::lang::t("menu.paused"),
        "restarting" => crate::lang::t("menu.restarting"),
        "dead" => crate::lang::t("menu.failed"),
        "" => crate::lang::t("menu.state_unknown"),
        other => other,
    }
}

/// Машины с включённым опросом и их состояния: выключенные не считаются ни работающими, ни пропавшими.
fn polled<'a>(c: &'a Config, states: &'a [MState]) -> impl Iterator<Item = &'a MState> {
    c.machines.iter().zip(states).filter(|(m, _)| !m.paused).map(|(_, s)| s)
}

pub fn summary(c: &Config, states: &[MState]) -> String {
    tr!("menu.v1_v2_of_v3_online", v1 = crate::config::APP, v2 = polled(c, states).filter(|s| s.online()).count(), v3 = polled(c, states).count())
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
        items.push(Item::info(format!("i:{i}:dk:none"), crate::lang::t("menu.no_containers").into()));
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
            copy_item(&format!("{i}.c.{}", c.name), &c.name, tr!("menu.copy_name", name = c.name)),
            Item::info(format!("i:{i}:c:{}:img", c.name), c.image.clone()),
            Item::info(format!("i:{i}:c:{}:st", c.name), c.status.clone()),
            Item::sep(format!("s:{i}:c:{}:1", c.name)),
            Item::action(id("start"), crate::lang::t("menu.start").into(), can && !c.running()),
            Item::action(id("stop"), crate::lang::t("menu.stop").into(), can && c.state != "exited" && c.state != "created"),
            Item::action(id("restart"), crate::lang::t("menu.restart").into(), can && c.running()),
            Item::sep(format!("s:{i}:c:{}:2", c.name)),
            Item::action(id("shell"), crate::lang::t("menu.open_terminal_in_container").into(), s.online() && c.running()),
            Item::action(id("logs"), crate::lang::t("menu.show_logs").into(), s.online()),
        ];
        if !c.dirs.is_empty() {
            let dirs = c.dirs.iter().enumerate().map(|(n, (here, inside))| Item::action(id(&format!("dir{n}")), format!("{inside}   →   {here}"), true)).collect();
            sub.push(Item { id: format!("sub:{i}:c:{}:dirs", c.name), text: crate::lang::t("menu.open_folder").into(), enabled: true, kind: Kind::Sub(dirs), dot: None });
        }
        items.push(Item { id: format!("sub:{i}:c:{}", c.name), text: if c.state == "running" { c.name.clone() } else { format!("{} — {}", c.name, container_state(c)) }, enabled: true, kind: Kind::Sub(sub), dot: Some(color) });
    }
    let head = if !st.docker_error.is_empty() && list.is_empty() {
        crate::lang::t("menu.docker_containers_no_data").to_string()
    } else {
        tr!("menu.docker_containers_v1_of_v2", v1 = list.iter().filter(|c| c.running()).count(), v2 = list.len())
    };
    Item { id: format!("sub:{i}:docker"), text: head, enabled: true, kind: Kind::Sub(items), dot: None }
}

fn machine_menu(i: usize, m: &Machine, all: &[Machine], s: &MState, open_tunnels: &[String], starting: &[String]) -> Item {
    if m.paused {
        let items = vec![
            Item::info(format!("i:{i}:paused"), crate::lang::t("menu.polling_is_off_hint").into()),
            Item::action(format!("m:{i}:resume"), crate::lang::t("menu.turn_polling_on").into(), true),
        ];
        return Item { id: format!("sub:{i}"), text: tr!("menu.label_polling_off", label = m.label), enabled: true, kind: Kind::Sub(items), dot: Some(Color::GRAY) };
    }
    // имя машины в её системе, пока оно неизвестно - подпись из настроек
    let name = s.status.as_ref().map(|st| st.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(&m.label);
    let mut items = vec![copy_item(&i.to_string(), name, tr!("menu.copy_name", name = name))];
    // адрес, на который пришло соединение: с jump - тот, которым машину видит промежуточная
    if let Some(ip) = s.status.as_ref().map(|st| st.conn_ip.as_str()).filter(|ip| !ip.is_empty()) {
        items.push(copy_item(&format!("{i}.ip"), ip, tr!("menu.copy_ip", ip = ip)));
    }
    // включённый прокси машины - адресом для других программ (у них свои настройки прокси)
    if let Some(port) = open_tunnels.iter().find_map(|k| k.strip_prefix(&format!("proxy:{}:", m.id))) {
        let proxy = format!("socks5://127.0.0.1:{port}");
        items.push(copy_item(&format!("{i}.proxy"), &proxy, tr!("menu.copy_proxy", proxy = proxy)));
    }
    if !s.error.is_empty() {
        items.push(Item::info(format!("i:{i}:err"), format!("⚠ {}", s.error)));
        if s.status.is_some() {
            items.push(Item::info(format!("i:{i}:stale"), crate::lang::t("menu.below_data_from_the_last").into()));
        }
    }
    for (n, l) in info_lines(m, s).into_iter().enumerate() {
        items.push(Item::info(format!("i:{i}:l{n}"), l));
    }
    let can = s.online() && !s.busy;
    if !m.local {
        // свой компьютер из программы не выключают
        items.push(Item::sep(format!("s:{i}:1")));
        items.push(Item::action(format!("m:{i}:stop"), crate::lang::t("menu.shut_down").into(), can));
        items.push(Item::action(format!("m:{i}:reboot"), crate::lang::t("menu.reboot").into(), can));
    }

    if !m.services.is_empty() || !m.tunnels.is_empty() || !m.commands.is_empty() {
        items.push(Item::sep(format!("s:{i}:2")));
    }
    // пункты служб, туннелей и команд с их группой: без группы - прямо в меню, группа - подменю
    let mut kids: Vec<(&str, Item)> = Vec::new();
    for svc in &m.services {
        let state = svc_state(s, svc);
        let color = match state {
            None => Color::RED,
            Some((SvcState::On, _)) => Color::GREEN,
            Some((SvcState::Starting, _)) => Color::AMBER,
            Some((SvcState::Off, _)) => Color::GRAY,
        };
        let text = if svc.icon.is_empty() { svc_text(svc, state.clone()) } else { format!("{}  {}", svc.icon, svc_text(svc, state.clone())) };
        kids.push((svc.group.as_str(), Item { id: format!("m:{i}:svc:{}", svc.id), text, enabled: can && state.is_some(), kind: Kind::Action, dot: Some(color) }));
    }
    let (top, mut kids): (Vec<_>, Vec<_>) = kids.into_iter().partition(|(g, _)| g.is_empty());
    items.extend(top.into_iter().map(|(_, it)| it));
    // один прокси на машину: его состояние приходит в тех же списках, что и туннели ("proxy:<машина>[:<порт>]")
    if m.tunnels.iter().any(|t| t.socks) {
        let id = format!("m:{i}:proxy");
        let port = open_tunnels.iter().find_map(|k| k.strip_prefix(&format!("proxy:{}:", m.id)));
        if let Some(port) = port {
            items.push(Item { id, text: tr!("menu.proxy_on_port_port_turn", port = port), enabled: true, kind: Kind::Action, dot: Some(Color::GREEN) });
        } else if starting.contains(&format!("proxy:{}", m.id)) {
            items.push(Item { id, text: crate::lang::t("menu.proxy_starting").into(), enabled: false, kind: Kind::Action, dot: Some(Color::AMBER) });
        } else {
            items.push(Item { id, text: crate::lang::t("menu.proxy_off_turn_on").into(), enabled: can, kind: Kind::Action, dot: Some(Color::GRAY) });
        }
    }
    for t in &m.tunnels {
        let key = format!("{}/{}", m.id, t.id);
        let id = format!("m:{i}:tun:{}", t.id);
        let miss = missing(m, s, t);
        let need = if miss.is_empty() { String::new() } else { tr!("menu.turn_on_first_v1", v1 = miss.join(", ")) };
        let it = if t.socks {
            Item { id, text: tr!("menu.label_open_in_browser_via", label = t.label, need = need), enabled: can && miss.is_empty(), kind: Kind::Action, dot: None }
        } else if open_tunnels.contains(&key) {
            Item { id, text: tr!("menu.label_tunnel_open_close", label = t.label), enabled: true, kind: Kind::Check(true), dot: None }
        } else if starting.contains(&key) {
            Item { id, text: tr!("menu.label_opening", label = t.label), enabled: false, kind: Kind::Check(false), dot: None }
        } else {
            Item { id, text: format!("{}: {}{need}", t.label, crate::lang::t("menu.open_page")), enabled: s.online() && !s.busy && miss.is_empty(), kind: Kind::Check(false), dot: None }
        };
        kids.push((t.group.as_str(), it));
    }
    for c in &m.commands {
        // команда открывается в терминале: там видно, что она делает, и там же sudo спросит пароль
        kids.push((c.group.as_str(), Item::action(format!("m:{i}:cmd:{}", c.id), if c.icon.is_empty() { c.label.clone() } else { format!("{}  {}", c.icon, c.label) }, m.local || s.online())));
    }
    let mut groups: Vec<(&str, Vec<Item>)> = Vec::new();
    for (g, it) in kids {
        if g.is_empty() {
            items.push(it);
        } else if let Some((_, v)) = groups.iter_mut().find(|(x, _)| *x == g) {
            v.push(it);
        } else {
            groups.push((g, vec![it]));
        }
    }
    // порядок групп - из "groups" машины, не названные там - после, по первому появлению
    groups.sort_by_key(|(g, _)| m.groups.iter().position(|x| x == g).unwrap_or(usize::MAX));
    for (n, (g, sub)) in groups.into_iter().enumerate() {
        items.push(Item { id: format!("sub:{i}:g{n}"), text: g.to_string(), enabled: true, kind: Kind::Sub(sub), dot: None });
    }
    if let Some(st) = &s.status {
        if let Some(list) = &st.containers {
            items.push(Item::sep(format!("s:{i}:3")));
            items.push(docker_menu(i, s, st, list));
        }
    }
    if !m.local {
        items.push(Item::sep(format!("s:{i}:4")));
        let via = if m.jump.is_empty() { String::new() } else { tr!("menu.via_jump_2", jump = m.jump) };
        items.push(Item::action(format!("m:{i}:term"), tr!("menu.open_ssh_terminalvia", via = via), true));
        items.push(Item::action(format!("m:{i}:files"), crate::lang::t("menu.open_files").into(), true));
        if s.screen {
            items.push(Item::action(format!("m:{i}:screen"), crate::lang::t("menu.open_screen").into(), s.online()));
        }
        items.push(copy_item(&format!("{i}.ssh"), &ssh_command(m, all), crate::lang::t("menu.copy_connection").into()));
        items.push(Item::sep(format!("s:{i}:5")));
        items.push(Item::action(format!("m:{i}:pause"), crate::lang::t("menu.turn_polling_off").into(), true));
    }

    let busy = if s.busy { crate::lang::t("menu.working") } else { "" };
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
    let w = if !crate::lang::ru() {
        if n == 1 { crate::lang::t("menu.pod_one") } else { crate::lang::t("menu.pod_many") }
    } else {
        let (m10, m100) = (n % 10, n % 100);
        if m10 == 1 && m100 != 11 {
            crate::lang::t("menu.pod_one")
        } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
            crate::lang::t("menu.pod_few")
        } else {
            crate::lang::t("menu.pod_many")
        }
    };
    format!("{n} {w}")
}

/// Самое большее подов одного пространства имён в меню.
const MENU_PODS: usize = 150;
/// Самое большее подов кластера в меню: огромное меню подвешивает значок.
const MENU_TOTAL: usize = 600;

fn pod_menu(k: usize, p: &Pod, now: i64) -> Item {
    let key = format!("{}:{}", p.ns, p.name);
    let mut sub = vec![
        copy_item(&format!("k{k}.{key}"), &p.name, tr!("menu.copy_name", name = p.name)),
        Item::info(format!("i:k{k}:p:{key}:st"), tr!("menu.state_status_ready_v2_v3", status = p.status, v2 = p.ready.0, v3 = p.ready.1)),
        Item::info(format!("i:k{k}:p:{key}:rs"), tr!("menu.restarts_restarts_age_v2", restarts = p.restarts, v2 = kube::age(p.created, now))),
    ];
    // строка есть всегда: появление узла у пода не должно пересобирать меню целиком
    sub.push(Item::info(format!("i:k{k}:p:{key}:node"), tr!("menu.node_v1", v1 = if p.node.is_empty() { "—" } else { &p.node })));
    sub.push(Item::sep(format!("s:k{k}:p:{key}:1")));
    // у пода с несколькими контейнерами каждый пункт - выбор контейнера
    let running = p.status == "Running" || p.status == "NotReady";
    for (verb, text, can) in [
        ("con", crate::lang::t("menu.console_in_pod"), running),
        ("fil", crate::lang::t("menu.pod_files"), running),
        ("log", crate::lang::t("menu.show_logs"), true),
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
        items.push(Item::info(format!("i:k{k}:wait"), crate::lang::t("menu.checking_2").into()));
    }
    if !error.is_empty() {
        items.push(Item::info(format!("i:k{k}:err"), format!("⚠ {error}")));
        if answer.is_some() {
            items.push(Item::info(format!("i:k{k}:stale"), crate::lang::t("menu.below_data_from_the_last").into()));
        }
    }
    if !cl.context.is_empty() {
        items.push(Item::info(format!("i:k{k}:ctx"), tr!("menu.context_context", context = cl.context)));
    }
    if !cl.via.is_empty() {
        let via = machines.iter().find(|m| m.id == cl.via).map(|m| m.label.clone()).unwrap_or_else(|| cl.via.clone());
        items.push(Item::info(format!("i:k{k}:via"), tr!("menu.connected_via_via", via = via)));
    }
    if let Some(s) = ks.filter(|s| !s.last_ok.is_empty()) {
        items.push(Item::info(format!("i:k{k}:time"), tr!("menu.checked_at_last_ok", last_ok = s.last_ok)));
    }
    let mut title = cl.label.clone();
    let mut dot = if !error.is_empty() { Color::RED } else if answered { Color::GREEN } else { Color::GRAY };
    if let Some(a) = answer {
        for (n, w) in a.warnings.iter().take(6).enumerate() {
            items.push(Item::info(format!("i:k{k}:warn{n}"), format!("⚠ {w}")));
        }
        items.push(Item::sep(format!("s:k{k}:1")));
        if a.pods.is_empty() {
            let none = if cl.only.is_some() { crate::lang::t("menu.no_pods_match_the_cluster") } else { crate::lang::t("menu.no_pods") };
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
                list.push(Item::info(format!("i:k{k}:ns:{ns}:more"), tr!("menu.and_v1_more_narrow_the", v1 = pods.len() - shown)));
            }
            let bad = pods.iter().filter(|p| p.health() == Health::Bad).count();
            let text = if bad > 0 { tr!("menu.ns_v2_failing_bad", bad = bad, ns = ns, v2 = pods_word(pods.len())) } else { format!("{ns} — {}", pods_word(pods.len())) };
            items.push(Item { id: format!("sub:k{k}:ns:{ns}"), text, enabled: true, kind: Kind::Sub(list), dot: worst(&pods).map(health_color) });
        }
        let bad = a.pods.iter().filter(|p| p.health() == Health::Bad).count();
        title = if bad > 0 { tr!("menu.label_v2_failing_bad", bad = bad, label = cl.label, v2 = pods_word(a.pods.len())) } else { format!("{} — {}", cl.label, pods_word(a.pods.len())) };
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
        items.push(Item::info("i:problem:more".into(), tr!("menu.and_v1_more_issues", v1 = c.problems.len() - 8)));
    }
    if c.machines.is_empty() {
        items.push(Item::info("i:empty".into(), crate::lang::t("menu.no_machines_defined_open_settings").into()));
    }
    items.push(Item::sep("s:top".into()));
    // «Быстрые ссылки» в порядке списка "quick": сайт - тот же пункт, что у машины, с приставкой q:;
    // программа этого компьютера - p:<номер в списке>
    let link = |n: usize| match &c.quick[n].what {
        &Quick::Site(i, k) => {
            let (m, s) = (&c.machines[i], &states[i]);
            let t = &m.tunnels[k];
            Item::action(format!("q:m:{i}:tun:{}", t.id), tr!("menu.quick_site", label = t.label, machine = m.label), s.online() && !s.busy && missing(m, s, t).is_empty())
        }
        Quick::Program(p) => Item::action(format!("p:{n}"), p.label.clone(), true),
    };
    // как у машин: сначала ссылки без группы, затем группы подменю в порядке первого появления
    let mut quick: Vec<Item> = Vec::new();
    let mut groups: Vec<&str> = Vec::new();
    for (n, q) in c.quick.iter().enumerate() {
        if q.group.is_empty() {
            quick.push(link(n));
        } else if !groups.contains(&q.group.as_str()) {
            groups.push(&q.group);
        }
    }
    for (g, name) in groups.iter().enumerate() {
        let sub = (0..c.quick.len()).filter(|&n| c.quick[n].group == *name).map(link).collect();
        quick.push(Item { id: format!("sub:q{g}"), text: name.to_string(), enabled: true, kind: Kind::Sub(sub), dot: None });
    }
    // прямо в меню, без подменю: потому они и быстрые
    if !quick.is_empty() {
        items.extend(quick);
        items.push(Item::sep("s:quick".into()));
    }
    // сначала машины без группы, затем группы подменю в порядке первого появления в файле
    let mut groups: Vec<&str> = Vec::new();
    for (i, m) in c.machines.iter().enumerate() {
        if m.group.is_empty() {
            items.push(machine_menu(i, m, &c.machines, &states[i], open_tunnels, starting));
        } else if !groups.contains(&m.group.as_str()) {
            groups.push(&m.group);
        }
    }
    for (g, name) in groups.iter().enumerate() {
        let inside: Vec<usize> = (0..c.machines.len()).filter(|&i| c.machines[i].group == *name).collect();
        let sub = inside.iter().map(|&i| machine_menu(i, &c.machines[i], &c.machines, &states[i], open_tunnels, starting)).collect();
        // точка группы - самая тревожная из её машин
        let colors: Vec<Color> = inside.iter().map(|&i| machine_color(&states[i])).collect();
        let dot = [Color::RED, Color::AMBER, Color::GREEN, Color::GRAY].into_iter().find(|x| colors.contains(x));
        items.push(Item { id: format!("sub:g{g}"), text: name.to_string(), enabled: true, kind: Kind::Sub(sub), dot });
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
    items.push(Item::action("refresh".into(), if all_busy { crate::lang::t("menu.refreshing").into() } else { crate::lang::t("menu.refresh_now").into() }, !all_busy && (!c.machines.is_empty() || !c.clusters.is_empty())));
    // всё служебное - в одном подменю; состояние «Доступ агентов» дописывает значок (agents::enabled_for)
    let tools = vec![
        Item::action("settings".into(), crate::lang::t("menu.configuration").into(), true),
        Item::action("pair".into(), crate::lang::t("menu.connect_a_device").into(), true),
        Item::sep("s:tools:1".into()),
        Item { id: "mcp".into(), text: crate::lang::t("menu.agent_access_mcp").into(), enabled: true, kind: Kind::Check(false), dot: None },
        Item::action("mcplog".into(), crate::lang::t("menu.agent_log").into(), true),
        Item::sep("s:tools:2".into()),
        Item::action("folder".into(), crate::lang::t("menu.open_the_program_folder").into(), true),
        Item::action("edit".into(), crate::lang::t("menu.open_the_settings_file").into(), true),
        Item { id: "autostart".into(), text: crate::lang::t("menu.start_with_the_system").into(), enabled: true, kind: Kind::Check(autostart), dot: None },
        // состояние знает не модель, а файл-признак: его дописывает App::render
        Item { id: "notify".into(), text: crate::lang::t("menu.notifications").into(), enabled: true, kind: Kind::Check(true), dot: None },
    ];
    items.push(Item { id: "settings-menu".into(), text: crate::lang::t("menu.settings").into(), enabled: true, kind: Kind::Sub(tools), dot: None });
    items.push(Item::action("quit".into(), crate::lang::t("menu.quit").into(), true));
    items
}

/// Значок: цвет и знак по общему состоянию.
pub fn badge(c: &Config, states: &[MState]) -> (Color, String) {
    let online = polled(c, states).filter(|s| s.online()).count();
    let pending = polled(c, states).any(|s| !s.answered);
    let lost = polled(c, states).any(|s| s.answered && !s.error.is_empty() && s.down_note.is_empty());
    if states.iter().any(|s| s.busy) {
        (Color::AMBER, ".".into())
    } else if polled(c, states).next().is_none() {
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
