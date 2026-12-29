// Tray Remote Control: значок в трее для управления машинами по SSH - службы, туннели, контейнеры.
//
// Программа ничего не слушает и портов не открывает: раз в N секунд выполняет на каждой машине
// одну команду по ssh, а по щелчку в меню - соответствующее действие. На машины ничего ставить
// не нужно. Вся связь идёт в фоновых потоках; состояние меняется только в главном потоке, куда
// результаты приходят как события.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
mod lang;
mod config;
#[cfg(test)]
#[allow(dead_code)]
mod files;
mod agents;
mod icon;
#[cfg(test)]
mod favicon;
#[cfg(test)]
mod app_icon;
#[allow(dead_code)] // подсказки фильтров и список контекстов нужны только окну настроек
mod kube;
#[cfg(test)]
#[allow(dead_code)]
mod mcp;
mod menu;
mod model;
mod platform;
mod poll;
#[allow(dead_code)] // шифрует и читает окно «телефон»; значку нужен только в проверках
mod pair;
#[cfg(test)]
mod pair_payload;
#[allow(dead_code)] // окно экрана - в другой программе, здесь только проверка
mod screen;
mod session;
mod ssh;
#[cfg(test)]
mod tests;
#[allow(dead_code)] // скачивание и замену делает процесс обновления, значку они не нужны
mod update;

use config::{Cluster, Config, Machine, Tunnel};
use model::{KState, MState};
use poll::SvcState;
use std::collections::HashMap;
use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::MenuEvent;
use tray_icon::{TrayIcon, TrayIconBuilder};

const TICK: Duration = Duration::from_secs(3);

enum UserEvent {
    /// Пора проверить расписание (только Linux, см. `main`).
    #[cfg(target_os = "linux")]
    Tick,
    Menu(MenuEvent),
    /// Ответ машины на опрос. `gen` - поколение настроек: ответы на старые настройки отбрасываются.
    Poll { idx: usize, gen: u64, out: ssh::Output },
    Done(Done),
    Tunnel { key: String, gen: u64, problem: Option<String> },
    /// Прокси машины поднят (или нет); `open` - пункт-сайт, который надо открыть, когда прокси готов.
    Proxy { machine: String, gen: u64, open: Option<String>, res: Result<u16, String> },
    /// Старый ключ машины убран из known_hosts: спросить её сразу.
    KeyReplaced { idx: usize, gen: u64 },
    /// Есть ли на машине рабочий стол (пункт «Экран» в её меню).
    Screen { idx: usize, gen: u64, has: bool },
    /// Ответ кластера на опрос.
    Kube { idx: usize, gen: u64, res: Result<kube::Answer, String> },
    /// Уведомление из фонового потока.
    Note(String, String),
    /// Процесс значка сайта закончил (файл мог появиться); `key` - "<машина>-<туннель>".
    Favicon { key: String, gen: u64 },
    /// Итог проверки обновлений; `manual` - проверку попросили из меню.
    Update { manual: bool, res: Result<Option<update::Release>, String> },
    /// Окно настроек сохранило файл: перечитать сразу.
    SettingsSaved,
    /// Закрыться: процесс обновления готов заменить файлы.
    Quit,
}

/// Прокси через машину для входа в кластеры: один на машину, поднимается при первой надобности.
type SocksSlot = Arc<Mutex<Option<kube::Socks>>>;

/// Итог действия со службой, питанием или контейнером.
struct Done {
    idx: usize,
    gen: u64,
    ok_text: String,
    out: ssh::Output,
    /// Сценарий для окна с запросом пароля sudo, если без пароля не вышло.
    script: Option<String>,
    /// `Some(reboot)` - это выключение или перезагрузка.
    power: Option<bool>,
    /// Действие выключает сеть, через которую программа ходит на машину.
    lockout: bool,
}

/// Времена, от которых зависит расписание опроса машины.
struct Timing {
    last_refresh: Instant,
    fast_until: Instant,
    down_until: Instant,
    saw_down: bool,
    /// Неудачи подряд, каждая из которых стоила входа на промежуточную машину.
    fails: u32,
}

/// Пауза до следующей попытки, секунд. Каждая попытка к молчащей машине за промежуточной - это
/// удачный вход на промежуточную: чтобы не засыпать её входами, пауза удваивается до пяти минут.
fn pause(refresh: u64, fails: u32) -> u64 {
    (refresh << fails.saturating_sub(1).min(5)).min(300).max(refresh)
}

struct TunnelRun {
    child: Arc<Mutex<Option<Child>>>,
    label: String,
    machine: String,
    up: bool,
}

struct App {
    cfg: Config,
    cfg_file: PathBuf,
    /// Размер и время изменения файла настроек при последнем чтении: изменился - перечитать.
    cfg_stamp: Option<(std::time::SystemTime, u64)>,
    /// Новая отметка файла, замеченная на прошлом шаге: перечитать, если она не изменится.
    cfg_pending: Option<(std::time::SystemTime, u64)>,
    /// Когда закрылось окно настроек: только что сохранённое им не требует уведомления.
    settings_closed: Arc<Mutex<Option<Instant>>>,
    /// Когда последний раз говорили «Настройки перечитаны».
    notified: Option<Instant>,
    ssh_cfg: PathBuf,
    start_problem: String,
    gen: u64,
    states: Vec<MState>,
    timing: Vec<Timing>,
    tunnels: HashMap<String, TunnelRun>,
    /// Программы, ждущие свои пробросы: (подпись, путь, параметры, ключи туннелей, которые ещё поднимаются).
    launches: Vec<(String, String, String, Vec<String>)>,
    kube: Vec<KState>,
    kube_last: Vec<Instant>,
    kube_fails: Vec<u32>,
    /// Прокси SOCKS по машинам (ключ - имя машины).
    socks: HashMap<String, SocksSlot>,
    /// постоянные соединения опросов по `session::key` машины
    sessions: HashMap<String, session::Slot>,
    /// Машины, прокси которых сейчас поднимается по просьбе из меню.
    proxy_starting: std::collections::HashSet<String>,
    /// Порт прокси, с которым для машины последний раз запускали браузер: сменился - окно надо открыть заново.
    browser_port: HashMap<String, u16>,
    /// Значки сайтов (16x16 RGBA из служебной папки) по ключу "<машина>-<туннель>"; нет значка - глобус.
    favicons: HashMap<String, Vec<u8>>,
    /// Сайты, значок которых сейчас скачивается.
    favicon_busy: std::collections::HashSet<String>,
    /// Машины, у которых уже спросили про сменившийся ключ хоста: не спрашивать на каждом опросе.
    key_asked: std::collections::HashSet<String>,
    /// Найденная новая версия; проверка идёт; скачивание и замена идут; когда проверять снова.
    update: Option<update::Release>,
    update_checking: bool,
    updating: bool,
    update_due: Instant,
    /// Процесс обновления, пока он скачивает: упал без отметки - значок не должен ждать вечно.
    update_child: Option<Child>,
    view: menu::View,
    tray: Option<TrayIcon>,
    shown_badge: String,
    settings_open: Arc<AtomicBool>,
    proxy: EventLoopProxy<UserEvent>,
}

/// Свой AppUserModelID для уведомлений Windows: без него они подписаны «Windows PowerShell».
#[cfg(windows)]
const WIN_APP_ID: &str = "SultanovSolutions.TrayRemoteControl";
#[cfg(windows)]
static WIN_APP_ID_OK: AtomicBool = AtomicBool::new(false);

/// Регистрирует WIN_APP_ID (имя и значок) в HKCU, как это делают неустановленные программы.
/// Не вышло - уведомления остаются под PowerShell, но не пропадают.
#[cfg(windows)]
fn register_app_id() {
    let icon = ssh::config_path().with_file_name("icon.png");
    let _ = std::fs::create_dir_all(icon.parent().unwrap_or(&icon));
    if std::fs::write(&icon, include_bytes!("../assets/icon.png")).is_err() {
        return;
    }
    let key = format!("HKCU\\Software\\Classes\\AppUserModelId\\{WIN_APP_ID}");
    let add = |name: &str, value: &str| {
        let mut cmd = Command::new("reg.exe");
        cmd.args(["add", &key, "/v", name, "/t", "REG_SZ", "/d", value, "/f"]);
        ssh::quiet(&mut cmd).status().map(|s| s.success()).unwrap_or(false)
    };
    if add("DisplayName", config::APP) && add("IconUri", &icon.display().to_string()) {
        WIN_APP_ID_OK.store(true, Ordering::Relaxed);
    }
}

/// Откуда значок программы: свой или из самой программы.
fn program_icon(p: &config::Program) -> &str {
    if p.icon.is_empty() { &p.path } else { &p.icon }
}

/// Вопрос перед действием на машине; у боевой - всегда со знаком опасности и пометкой первой строкой.
fn ask(m: &Machine, question: &str, danger: bool) -> bool {
    if m.prod {
        let head = tr!("app.prod_header", label = m.label);
        return platform::confirm(&format!("{} · {head}", config::APP), &format!("{head}\n\n{question}"), true);
    }
    platform::confirm(&format!("{} · {}", config::APP, m.label), question, danger)
}

/// Файл-признак «уведомления выключены» рядом с остальным состоянием программы.
fn quiet_file() -> PathBuf {
    ssh::config_path().with_file_name("quiet")
}

/// Фоновые уведомления (машина пропала, туннель закрылся, команда выполнилась, есть обновление);
/// молчат, когда пользователь выключил уведомления.
fn notify(title: &str, text: &str) {
    if quiet_file().exists() {
        return;
    }
    alert(title, text);
}

/// Ответ на клик пользователя (не открылось, не запустилось): показывается всегда, иначе клик выглядит сломанным.
fn alert(title: &str, text: &str) {
    let mut n = notify_rust::Notification::new();
    n.appname(config::APP).summary(title).body(text);
    #[cfg(windows)]
    if WIN_APP_ID_OK.load(Ordering::Relaxed) {
        n.app_id(WIN_APP_ID);
    }
    let _ = n.show();
}

fn port_open(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(400)).is_ok()
}

/// Размер и время изменения файла: по ним видно, что его переписали.
fn stamp(file: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    std::fs::metadata(file).ok().and_then(|m| m.modified().ok().map(|t| (t, m.len())))
}

fn kill(slot: &Arc<Mutex<Option<Child>>>) {
    if let Ok(mut g) = slot.lock() {
        if let Some(mut c) = g.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl App {
    fn new(proxy: EventLoopProxy<UserEvent>) -> App {
        let mut app = App {
            cfg: Config::default(),
            cfg_file: platform::config_file(),
            cfg_stamp: None,
            cfg_pending: None,
            settings_closed: Arc::new(Mutex::new(None)),
            notified: None,
            ssh_cfg: ssh::config_path(),
            start_problem: String::new(),
            gen: 0,
            states: Vec::new(),
            timing: Vec::new(),
            tunnels: HashMap::new(),
            launches: Vec::new(),
            kube: Vec::new(),
            kube_last: Vec::new(),
            kube_fails: Vec::new(),
            socks: HashMap::new(),
            sessions: HashMap::new(),
            proxy_starting: Default::default(),
            browser_port: HashMap::new(),
            favicons: HashMap::new(),
            favicon_busy: Default::default(),
            key_asked: Default::default(),
            update: None,
            update_checking: false,
            updating: false,
            update_due: Instant::now() + Duration::from_secs(60),
            update_child: None,
            view: menu::View::default(),
            tray: None,
            shown_badge: String::new(),
            settings_open: Arc::new(AtomicBool::new(false)),
            proxy,
        };
        app.load();
        // прошлое обновление не удалось: процесс обновления запустил прежнюю версию и оставил причину
        if let Ok(state) = std::fs::read_to_string(update::state_file()) {
            let _ = std::fs::remove_file(update::state_file());
            if let Some(why) = state.trim().strip_prefix("error: ") {
                alert(crate::lang::t("app.the_update_failed"), why);
            }
        }
        app
    }

    /// Читает настройки заново. Открытые туннели закрываются: их машины могли измениться.
    /// Читает настройки заново. Машины, описание которых не изменилось, сохраняют своё состояние и
    /// открытые туннели: сохранение в окне настроек не должно сбрасывать всё подряд.
    fn load(&mut self) {
        self.load_from(true);
    }

    /// `create` - записать образец, если файла нет (при запуске; при слежении за файлом - нет:
    /// редактор мог на миг убрать его, сохраняя).
    fn load_from(&mut self, create: bool) {
        // отметка - до чтения: запись, пришедшая во время чтения, будет замечена в следующий раз
        self.cfg_stamp = stamp(&self.cfg_file);
        crate::lang::load_dir(&platform::lang_dir());
        let fresh = crate::config::load(&self.cfg_file, create);
        // файл с ошибкой (или дописываемый прямо сейчас) не должен сбрасывать машины и туннели:
        // остаётся прежнее, а в меню видно, что не так с файлом
        if fresh.unreadable && (!self.cfg.machines.is_empty() || !self.cfg.clusters.is_empty()) {
            self.start_problem = tr!("app.the_settings_file_was_not", v1 = fresh.problems.join("; "));
            return;
        }
        self.gen += 1;
        platform::set_terminal(&fresh.terminal, &fresh.terminal_args, &fresh.terminal_tabs);
        let old = std::mem::replace(&mut self.cfg, fresh);
        let mut kept: Vec<Option<usize>> = self.cfg.machines.iter().map(|m| old.machines.iter().position(|o| o == m)).collect();
        // машина, в которую входят «через» изменившуюся машину, тоже считается изменившейся
        loop {
            let changed: Vec<String> = self.cfg.machines.iter().zip(&kept).filter(|(_, k)| k.is_none()).map(|(m, _)| m.id.clone()).collect();
            let mut more = false;
            for (m, k) in self.cfg.machines.iter().zip(kept.iter_mut()) {
                if k.is_some() && !m.jump.is_empty() && changed.contains(&m.jump) {
                    *k = None;
                    more = true;
                }
            }
            if !more {
                break;
            }
        }
        // туннель живёт, если его машина не менялась и он уже открыт (открывающийся ждал бы ответа
        // прежнего поколения, который теперь отбрасывается)
        let unchanged: Vec<String> = self.cfg.machines.iter().zip(&kept).filter(|(_, k)| k.is_some()).map(|(m, _)| m.id.clone()).collect();
        self.tunnels.retain(|_, t| {
            let keep = t.up && unchanged.contains(&t.machine);
            if !keep {
                kill(&t.child);
            }
            keep
        });
        // прокси живёт, пока его машина не менялась
        self.socks.retain(|id, _| unchanged.contains(id));
        self.proxy_starting.clear();
        self.favicon_busy.clear();
        self.browser_port.retain(|id, _| unchanged.contains(id));
        // желаемый порт прокси: из первого socks-туннеля машины; у прежних машин остаётся последний рабочий
        for m in self.cfg.machines.iter().filter(|m| !unchanged.contains(&m.id)) {
            kube::prefer_port(&m.alias(), m.tunnels.iter().find(|t| t.socks).map(|t| t.port).unwrap_or(0));
        }
        // кластер сохраняет состояние, если ни он, ни машина входа не менялись
        let long_ago_k = Instant::now().checked_sub(Duration::from_secs(3600)).unwrap_or_else(Instant::now);
        let mut old_kube: Vec<Option<KState>> = std::mem::take(&mut self.kube).into_iter().map(Some).collect();
        let old_last = std::mem::take(&mut self.kube_last);
        let mut kube = Vec::new();
        let mut last = Vec::new();
        for cl in &self.cfg.clusters {
            let same = old.clusters.iter().position(|o| o == cl).filter(|_| cl.via.is_empty() || unchanged.contains(&cl.via));
            match same.and_then(|j| old_kube.get_mut(j).and_then(Option::take).map(|s| (s, old_last.get(j).copied().unwrap_or(long_ago_k)))) {
                Some((mut s, t)) => {
                    s.refreshing = false;
                    kube.push(s);
                    last.push(t);
                }
                None => {
                    kube.push(KState::default());
                    last.push(long_ago_k);
                }
            }
        }
        self.kube = kube;
        self.kube_last = last;
        self.kube_fails = vec![0; self.cfg.clusters.len()];
        let (mut old_states, mut old_timing): (Vec<Option<MState>>, Vec<Option<Timing>>) = (std::mem::take(&mut self.states).into_iter().map(Some).collect(), std::mem::take(&mut self.timing).into_iter().map(Some).collect());
        self.start_problem = match ssh::write_config(&self.cfg) {
            Ok(f) => {
                self.ssh_cfg = f;
                String::new()
            }
            Err(e) => tr!("app.could_not_write_the_ssh", e = e),
        };
        // соединения машин, у которых поменялся вход или которых больше нет, закрываются
        // у выключенной машины соединение опроса закрывается
        let keys: Vec<String> = self.cfg.machines.iter().filter(|m| !m.paused).map(session::key).collect();
        self.sessions.retain(|k, _| keys.contains(k));
        let long_ago = Instant::now().checked_sub(Duration::from_secs(3600)).unwrap_or_else(Instant::now);
        self.states = kept
            .iter()
            .map(|k| match k.and_then(|j| old_states.get_mut(j).and_then(Option::take)) {
                // ответы и итоги действий прежнего поколения больше не придут
                Some(mut s) => {
                    s.refreshing = false;
                    s.busy = false;
                    s
                }
                None => MState::default(),
            })
            .collect();
        self.timing = kept.iter().map(|k| k.and_then(|j| old_timing.get_mut(j).and_then(Option::take)).unwrap_or(Timing { last_refresh: long_ago, fast_until: long_ago, down_until: long_ago, saw_down: false, fails: 0 })).collect();
        self.favicons.clear();
        let keys: Vec<(String, String)> = self.cfg.machines.iter().flat_map(|m| m.tunnels.iter().filter(|t| t.socks).map(|t| (m.id.clone(), t.id.clone()))).collect();
        for (m, t) in keys {
            self.load_favicon(&m, &t);
        }
        self.app_icons();
    }

    /// Значки программ из «Быстрых ссылок»: готовый файл читается, нет его или источник новее -
    /// его делает процесс окна настроек (`--app-icon`), а пока пункт без значка.
    fn app_icons(&mut self) {
        let exe = std::env::current_exe().unwrap_or_default().with_file_name(if cfg!(windows) { "tray-remote-control-settings.exe" } else { "tray-remote-control-settings" });
        let mut srcs: Vec<String> = self.cfg.quick.iter().filter_map(|q| match &q.what { config::Quick::Program(p) => Some(program_icon(p).to_string()), _ => None }).collect();
        // свои картинки служб и команд делаются тем же путём
        for m in &self.cfg.machines {
            srcs.extend(m.services.iter().map(|s| &s.image).chain(m.commands.iter().map(|c| &c.image)).filter(|p| !p.is_empty()).cloned());
        }
        srcs.sort();
        srcs.dedup();
        for src in srcs {
            let (key, file) = (format!("p:{src}"), ssh::app_icon_file(&src));
            let made = std::fs::metadata(&file).and_then(|f| f.modified()).ok();
            let changed = std::fs::metadata(config::icon_source(&src).0).and_then(|f| f.modified()).ok();
            if made.is_some() && (changed.is_none() || changed <= made) {
                self.load_app_icon(&src);
            } else if self.favicon_busy.insert(key.clone()) {
                let (exe, proxy, gen) = (exe.clone(), self.proxy.clone(), self.gen);
                std::thread::spawn(move || {
                    let mut cmd = Command::new(exe);
                    cmd.arg("--app-icon").arg(&src).arg(file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                    // недоступный сетевой путь может держать оболочку Windows долго: не дольше 30 с
                    if let Ok(mut child) = ssh::quiet(&mut cmd).spawn() {
                        let end = Instant::now() + Duration::from_secs(30);
                        while matches!(child.try_wait(), Ok(None)) && Instant::now() < end {
                            std::thread::sleep(Duration::from_millis(200));
                        }
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    let _ = proxy.send_event(UserEvent::Favicon { key, gen });
                });
            }
        }
    }

    fn load_app_icon(&mut self, src: &str) {
        let key = format!("p:{src}");
        match std::fs::read(ssh::app_icon_file(src)) {
            Ok(px) if px.len() == 16 * 16 * 4 => self.favicons.insert(key, px),
            _ => self.favicons.remove(&key),
        };
    }

    /// Читает файл значка сайта: годится только ровно 16x16 RGBA (1024 байта), картинок значок не разбирает.
    fn load_favicon(&mut self, machine: &str, tunnel: &str) {
        let key = format!("{machine}-{tunnel}");
        match std::fs::read(ssh::favicon_file(machine, tunnel)) {
            Ok(px) if px.len() == 16 * 16 * 4 => self.favicons.insert(key, px),
            _ => self.favicons.remove(&key),
        };
    }

    /// Прокси машины работает: скачать значки её сайтов, которых нет или которым больше 3 суток.
    /// Качает процесс окна настроек (`--favicon`), не дольше 30 с; ошибки молча оставляют глобус.
    fn fetch_favicons(&mut self, i: usize, port: u16) {
        let m = &self.cfg.machines[i];
        let exe = std::env::current_exe().unwrap_or_default().with_file_name(if cfg!(windows) { "tray-remote-control-settings.exe" } else { "tray-remote-control-settings" });
        let mut jobs = Vec::new();
        for t in m.tunnels.iter().filter(|t| t.socks && !t.url.is_empty()) {
            let (key, file) = (format!("{}-{}", m.id, t.id), ssh::favicon_file(&m.id, &t.id));
            let fresh = std::fs::metadata(&file).and_then(|f| f.modified()).ok().and_then(|t| t.elapsed().ok()).map(|age| age < Duration::from_secs(3 * 86400)).unwrap_or(false);
            if !fresh && self.favicon_busy.insert(key.clone()) {
                jobs.push((key, t.url.clone(), file));
            }
        }
        for (key, url, file) in jobs {
            let (exe, proxy, gen) = (exe.clone(), self.proxy.clone(), self.gen);
            std::thread::spawn(move || {
                let mut cmd = Command::new(exe);
                cmd.arg("--favicon").arg(port.to_string()).arg(url).arg(file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                if let Ok(mut child) = ssh::quiet(&mut cmd).spawn() {
                    let end = Instant::now() + Duration::from_secs(30);
                    loop {
                        match child.try_wait() {
                            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(200)),
                            Ok(Some(_)) => break,
                            _ => {
                                let _ = child.kill();
                                let _ = child.wait();
                                break;
                            }
                        }
                    }
                }
                let _ = proxy.send_event(UserEvent::Favicon { key, gen });
            });
        }
    }

    fn on_favicon(&mut self, key: String) {
        self.favicon_busy.remove(&key);
        if let Some(src) = key.strip_prefix("p:") {
            self.load_app_icon(src);
            self.render();
            return;
        }
        let found = self.cfg.machines.iter().find_map(|m| m.tunnels.iter().find(|t| t.socks && format!("{}-{}", m.id, t.id) == key).map(|t| (m.id.clone(), t.id.clone())));
        if let Some((m, t)) = found {
            self.load_favicon(&m, &t);
            self.render();
        }
    }

    /// Файл настроек изменился (сохранило окно настроек или правка в редакторе) - перечитать.
    fn watch_settings(&mut self) {
        let now = stamp(&self.cfg_file);
        if now == self.cfg_stamp {
            self.cfg_pending = None;
            return;
        }
        // перечитывается, только когда файл два раза подряд одинаков: редактор, пишущий его по
        // частям, не будет пойман на середине
        if self.cfg_pending != now {
            self.cfg_pending = now;
            return;
        }
        self.cfg_pending = None;
        self.load_from(false);
        self.render();
        // окно настроек само говорит, что сохранено; правку руками стоит подтвердить, но не чаще
        // раза в минуту (редактор с автосохранением иначе засыпал бы уведомлениями)
        let window = self.settings_open.load(Ordering::SeqCst) || self.settings_closed.lock().map(|t| t.map(|t| t.elapsed() < Duration::from_secs(15)).unwrap_or(false)).unwrap_or(false);
        if !window && self.notified.map(|t| t.elapsed() > Duration::from_secs(60)).unwrap_or(true) {
            self.notified = Some(Instant::now());
            notify(config::APP, crate::lang::t("app.settings_reloaded"));
        }
    }

    // -------------------------------------------------------------- показ

    fn render(&mut self) {
        let mut open: Vec<String> = self.tunnels.iter().filter(|(_, t)| t.up).map(|(k, _)| k.clone()).collect();
        let mut starting: Vec<String> = self.tunnels.iter().filter(|(_, t)| !t.up).map(|(k, _)| k.clone()).collect();
        // прокси машин идут в тех же списках, под ключами "proxy:<машина>[:<порт>]"
        starting.extend(self.proxy_starting.iter().map(|id| format!("proxy:{id}")));
        for m in self.cfg.machines.iter().filter(|m| m.tunnels.iter().any(|t| t.socks)) {
            if let Some(port) = self.proxy_port(&m.id) {
                open.push(format!("proxy:{}:{port}", m.id));
            }
        }
        let mut items = model::build_with(&self.cfg, &self.states, &self.kube, &open, &starting, platform::autostart_enabled());
        // доступ агентов: состояние общего выключателя знает не модель, а файл рядом с настройками
        let on = agents::enabled_for(&self.cfg_file);
        for menu in items.iter_mut().filter(|it| it.id == "settings-menu") {
            if let model::Kind::Sub(sub) = &mut menu.kind {
                for it in sub.iter_mut() {
                    match it.id.as_str() {
                        "mcp" => it.kind = model::Kind::Check(on),
                        "notify" => it.kind = model::Kind::Check(!quiet_file().exists()),
                        _ => {}
                    }
                }
            }
        }
        // «Помощь» перед «Выход»: обновление, GitHub, о программе, журнал изменений
        if let Some(at) = items.iter().position(|it| it.id == "quit") {
            let (id, text, enabled) = if self.updating {
                ("update-wait", crate::lang::t("app.downloading_the_update").to_string(), false)
            } else if let Some(r) = &self.update {
                ("update", tr!("app.update_to_version", version = r.version), true)
            } else if self.update_checking {
                ("update-check", crate::lang::t("app.checking_for_updates").to_string(), false)
            } else if self.cfg.nightly {
                // на ночных сборках видно, какая стоит: по ней и сверяется проверка
                ("update-check", tr!("app.check_the_nightly_build_v1", v1 = update::current_full()), true)
            } else {
                ("update-check", crate::lang::t("app.check_for_updates").to_string(), true)
            };
            let found = self.update.is_some();
            let help = vec![
                model::Item { id: id.into(), text, enabled, kind: model::Kind::Action, dot: if found { Some(icon::Color::GREEN) } else { None } },
                model::Item { id: "help-changelog".into(), text: crate::lang::t("app.changelog").into(), enabled: true, kind: model::Kind::Action, dot: None },
                model::Item { id: "help-github".into(), text: crate::lang::t("app.open_github").into(), enabled: true, kind: model::Kind::Action, dot: None },
                model::Item { id: "help-about".into(), text: crate::lang::t("app.about").into(), enabled: true, kind: model::Kind::Action, dot: None },
            ];
            // найденное обновление видно, не открывая подменю
            let title = if found { crate::lang::t("app.help_update_available") } else { crate::lang::t("app.help") };
            items.insert(at, model::Item { id: "help".into(), text: title.into(), enabled: true, kind: model::Kind::Sub(help), dot: if found { Some(icon::Color::GREEN) } else { None } });
        }
        if !self.start_problem.is_empty() {
            items.insert(1, model::Item { id: "i:start".into(), text: format!("⚠ {}", self.start_problem), enabled: false, kind: model::Kind::Info, dot: None });
        }
        // у каждого сайта через прокси есть картинка: свой значок или глобус
        let mut pics = HashMap::new();
        for (i, m) in self.cfg.machines.iter().enumerate() {
            for t in m.tunnels.iter().filter(|t| t.socks) {
                pics.insert(format!("m:{i}:tun:{}", t.id), self.favicons.get(&format!("{}-{}", m.id, t.id)).cloned().unwrap_or_else(|| icon::globe_rgba().to_vec()));
            }
        }
        for (i, m) in self.cfg.machines.iter().enumerate() {
            let own = m.services.iter().map(|s| (format!("m:{i}:svc:{}", s.id), &s.image)).chain(m.commands.iter().map(|c| (format!("m:{i}:cmd:{}", c.id), &c.image)));
            for (id, image) in own.filter(|(_, p)| !p.is_empty()) {
                if let Some(px) = self.favicons.get(&format!("p:{image}")) {
                    pics.insert(id, px.clone());
                }
            }
        }
        for (n, q) in self.cfg.quick.iter().enumerate() {
            let (id, px) = match &q.what {
                &config::Quick::Site(i, k) => {
                    let id = format!("m:{i}:tun:{}", self.cfg.machines[i].tunnels[k].id);
                    let px = pics.get(&id).cloned();
                    (format!("q:{id}"), px)
                }
                config::Quick::Program(p) => (format!("p:{n}"), self.favicons.get(&format!("p:{}", program_icon(p))).cloned()),
            };
            if let Some(px) = px {
                pics.insert(id, px);
            }
        }
        let rebuilt = self.view.apply(&items, pics);
        let (color, sign) = model::badge(&self.cfg, &self.states);
        let tip = if self.cfg.machines.is_empty() && self.cfg.clusters.is_empty() {
            tr!("app.v1_no_machines_defined", v1 = config::APP)
        } else if self.states.iter().any(|s| !s.answered) {
            tr!("app.v1_checking", v1 = config::APP)
        } else {
            model::summary(&self.cfg, &self.states)
        };
        let badge = format!("{}{}{}{sign}{tip}", color.0, color.1, color.2);
        match &self.tray {
            None => {
                let menu = rebuilt.unwrap_or_default();
                self.tray = TrayIconBuilder::new()
                    .with_menu(Box::new(menu))
                    .with_menu_on_left_click(true)
                    .with_tooltip(&tip)
                    .with_icon(icon::badge(color, &sign))
                    .build()
                    .ok();
                self.shown_badge = badge;
            }
            Some(tray) => {
                if let Some(menu) = rebuilt {
                    tray.set_menu(Some(Box::new(menu)));
                }
                if badge != self.shown_badge {
                    let _ = tray.set_icon(Some(icon::badge(color, &sign)));
                    let _ = tray.set_tooltip(Some(&tip));
                    self.shown_badge = badge;
                }
            }
        }
    }

    // -------------------------------------------------------------- опрос

    fn tick(&mut self) {
        self.watch_settings();
        let now = Instant::now();
        for i in 0..self.cfg.machines.len() {
            let period = if now < self.timing[i].fast_until { TICK } else { Duration::from_secs(pause(self.cfg.refresh, self.timing[i].fails)) };
            if now.duration_since(self.timing[i].last_refresh) >= period {
                self.refresh(i);
            }
        }
        for k in 0..self.cfg.clusters.len() {
            if now.duration_since(self.kube_last[k]) >= Duration::from_secs(pause(self.cfg.refresh, self.kube_fails[k])) {
                self.refresh_kube(k);
            }
        }
        self.prune_tunnels();
        if self.cfg.updates && !self.update_checking && !self.updating && now >= self.update_due {
            self.check_update(false);
        }
        if self.updating {
            self.watch_update();
        }
    }

    // -------------------------------------------------------------- обновление программы

    /// Спрашивает GitHub о новом выпуске в фоне; следующая сама собой - через сутки.
    fn check_update(&mut self, manual: bool) {
        if self.update_checking {
            return;
        }
        self.update_checking = true;
        self.update_due = Instant::now() + Duration::from_secs(24 * 3600);
        let (proxy, nightly) = (self.proxy.clone(), self.cfg.nightly);
        std::thread::spawn(move || {
            let res = update::check(nightly);
            let _ = proxy.send_event(UserEvent::Update { manual, res });
        });
        self.render();
    }

    fn on_update(&mut self, manual: bool, res: Result<Option<update::Release>, String>) {
        self.update_checking = false;
        match res {
            Ok(Some(r)) => {
                if manual {
                    alert(config::APP, &tr!("app.version_version_is_available_update", version = r.version, version2 = r.version));
                }
                self.update = Some(r);
            }
            Ok(None) => {
                self.update = None;
                if manual {
                    alert(config::APP, &tr!("app.you_have_the_latest_version", v1 = update::current_full()));
                }
            }
            Err(e) => {
                if manual {
                    alert(crate::lang::t("app.update_check"), &e);
                }
            }
        }
        self.render();
    }

    /// Щелчок «Обновить до …»: вопрос со списком изменений, затем процесс обновления.
    fn start_update(&mut self) {
        let Some(r) = self.update.clone() else { return };
        let mut notes: String = r.notes.trim().chars().take(1500).collect();
        if r.notes.trim().chars().count() > 1500 {
            notes.push('…');
        }
        let question = tr!("app.install_version_version_now_v2", notes = notes, v2 = update::current_full(), version = r.version);
        if !platform::confirm(&format!("{} · {}", config::APP, crate::lang::t("app.update")), &question, false) {
            return;
        }
        let Some(dir) = update::install_dir() else { return };
        if !update::writable(&dir) {
            alert(crate::lang::t("app.the_update_did_not_start"), &tr!("app.no_write_access_to_the", v1 = dir.display()));
            return;
        }
        let _ = std::fs::remove_file(update::state_file());
        let started = update::stage_updater().and_then(|exe| {
            Command::new(exe)
                .arg("--update")
                .arg(std::process::id().to_string())
                .arg(&dir)
                .args([&r.archive_url, &r.sum_url, &r.archive_name])
                .spawn()
                .map_err(|e| e.to_string())
        });
        match started {
            Ok(child) => {
                self.update_child = Some(child);
                self.updating = true;
                self.render();
            }
            Err(e) => alert(crate::lang::t("app.the_update_did_not_start"), &e),
        }
    }

    /// Пока идёт скачивание: процесс обновления оставляет отметку - готово или ошибка.
    fn watch_update(&mut self) {
        let Ok(state) = std::fs::read_to_string(update::state_file()) else {
            // процесс обновления закрылся, ничего не сказав: упал или его закрыли
            let gone = self.update_child.as_mut().map(|c| c.try_wait().map(|x| x.is_some()).unwrap_or(true)).unwrap_or(true);
            if gone {
                self.updating = false;
                self.update_child = None;
                alert(crate::lang::t("app.the_update_failed"), &tr!("app.the_update_process_closed_without", v1 = update::log_file().display()));
                self.render();
            }
            return;
        };
        let _ = std::fs::remove_file(update::state_file());
        if state.trim() == "ready" {
            let _ = self.proxy.send_event(UserEvent::Quit);
        } else {
            self.updating = false;
            alert(crate::lang::t("app.the_update_failed"), state.trim().trim_start_matches("error: "));
            self.render();
        }
    }

    // -------------------------------------------------------------- кластеры

    /// Ячейка прокси и имя машины в настройках ssh, если вход в кластер идёт через машину.
    fn via(&mut self, c: &Cluster) -> Option<(SocksSlot, String)> {
        if c.via.is_empty() {
            return None;
        }
        let m = self.cfg.machines.iter().find(|m| m.id == c.via)?;
        let (id, alias) = (m.id.clone(), m.alias());
        Some((self.slot_of(&id), alias))
    }

    fn slot_of(&mut self, id: &str) -> SocksSlot {
        self.socks.entry(id.into()).or_insert_with(|| Arc::new(Mutex::new(None))).clone()
    }

    /// Порт прокси машины, если он работает. Ячейка занята (поднимается) - считаем, что его нет.
    fn proxy_port(&self, id: &str) -> Option<u16> {
        let mut g = self.socks.get(id)?.try_lock().ok()?;
        let s = g.as_mut()?;
        if s.alive() { Some(s.port) } else { None }
    }

    /// Порт прокси для входа в кластер: `Ok(None)` - вход напрямую.
    fn port_for(via: &Option<(SocksSlot, String)>, ssh_cfg: &std::path::Path) -> Result<Option<u16>, String> {
        match via {
            Some((slot, alias)) => kube::ensure(slot, ssh_cfg, alias).map(Some),
            None => Ok(None),
        }
    }

    /// Один запрос подов на кластер одновременно; kubectl работает в фоне.
    fn refresh_kube(&mut self, k: usize) {
        if self.kube[k].refreshing {
            return;
        }
        let c = self.cfg.clusters[k].clone();
        let via = self.via(&c);
        self.kube[k].refreshing = true;
        self.kube_last[k] = Instant::now();
        let (proxy, gen, ssh_cfg) = (self.proxy.clone(), self.gen, self.ssh_cfg.clone());
        std::thread::spawn(move || {
            let ask = || Self::port_for(&via, &ssh_cfg).and_then(|port| kube::poll(&c, port));
            // сетевой сбой (переподключение VPN, подвисшее ssh) часто проходит сам: один повтор до красной точки
            let res = match ask() {
                Err(e) if kube::network_error(&e) => ask(),
                res => res,
            };
            let _ = proxy.send_event(UserEvent::Kube { idx: k, gen, res });
        });
    }

    /// Вход на машину идёт через промежуточную, и та на связи: попытка оставит на ней вход.
    fn costs_login(&self, m: &Machine) -> bool {
        !m.jump.is_empty() && self.cfg.machines.iter().position(|j| j.id == m.jump).is_some_and(|j| self.states[j].error.is_empty())
    }

    fn on_kube(&mut self, k: usize, res: Result<kube::Answer, String>) {
        self.notify_moved_ports();
        // прокси работает - вход уже есть, молчит только сам кластер
        let via = &self.cfg.clusters[k].via;
        let costly = res.is_err() && self.proxy_port(via).is_none() && self.cfg.machines.iter().any(|m| m.id == *via && self.costs_login(m));
        self.kube_fails[k] = if costly { self.kube_fails[k].saturating_add(1) } else { 0 };
        let s = &mut self.kube[k];
        s.refreshing = false;
        s.answered = true;
        self.kube_last[k] = Instant::now();
        match res {
            Ok(a) => {
                s.error.clear();
                s.answer = Some(a);
                s.last_ok = platform::clock();
            }
            Err(e) => s.error = e,
        }
        self.render();
    }

    /// Есть ли такой контейнер в последнем ответе кластера: имена из меню идут в командную строку,
    /// только если кластер сам их назвал и они проходят проверку.
    fn pod_known(&self, k: usize, ns: &str, pod: &str, container: &str) -> bool {
        let found = self.kube[k].answer.as_ref().map(|a| a.pods.iter().any(|p| p.ns == ns && p.name == pod && p.containers.iter().any(|c| c == container))).unwrap_or(false);
        found && kube::label_ok(ns) && kube::name_ok(pod) && kube::label_ok(container)
    }

    /// Окно с файлами контейнера пода: та же программа окна, что и для машин.
    fn pod_window(&mut self, k: usize, ns: &str, pod: &str, container: &str) {
        if !self.pod_known(k, ns, pod, container) {
            return;
        }
        let exe = std::env::current_exe().unwrap_or_default().with_file_name(if cfg!(windows) { "tray-remote-control-settings.exe" } else { "tray-remote-control-settings" });
        let id = self.cfg.clusters[k].id.clone();
        if let Err(e) = Command::new(&exe).arg("--pod").arg(&self.cfg_file).args([id.as_str(), ns, pod, container]).spawn() {
            alert(crate::lang::t("app.could_not_open_the_pod"), &format!("{}: {e}", exe.display()));
        }
    }

    /// Журнал контейнера пода в окне терминала: `kubectl logs -f`.
    fn pod_logs(&mut self, k: usize, ns: &str, pod: &str, container: &str) {
        let tail = vec!["logs".into(), "-f".into(), "--tail=500".into(), "-n".into(), ns.into(), pod.into(), "-c".into(), container.into()];
        self.pod_terminal(k, ns, pod, container, tail, crate::lang::t("app.pod_logs_not_opened"));
    }

    /// Консоль в контейнере пода - обычное окно терминала, как SSH-терминал у машин:
    /// `kubectl exec -it`, внутри bash, если он есть в образе, иначе sh.
    fn pod_console(&mut self, k: usize, ns: &str, pod: &str, container: &str) {
        let inner = kube::console_script();
        let tail = ["exec", "-it", "-n", ns, pod, "-c", container, "--", "sh", "-c", &inner].iter().map(|x| x.to_string()).collect();
        self.pod_terminal(k, ns, pod, container, tail, crate::lang::t("app.pod_console_not_opened"));
    }

    /// Окно терминала с kubectl для контейнера пода; прокси через машину поднимается в фоне.
    fn pod_terminal(&mut self, k: usize, ns: &str, pod: &str, container: &str, tail: Vec<String>, failed: &'static str) {
        if !self.pod_known(k, ns, pod, container) {
            return;
        }
        let c = self.cfg.clusters[k].clone();
        let via = self.via(&c);
        let (proxy, ssh_cfg) = (self.proxy.clone(), self.ssh_cfg.clone());
        let pod = pod.to_string();
        std::thread::spawn(move || {
            let port = match Self::port_for(&via, &ssh_cfg) {
                Ok(p) => p,
                Err(e) => {
                    let _ = proxy.send_event(UserEvent::Note(failed.into(), e));
                    return;
                }
            };
            let mut args = vec![kube::kubectl().display().to_string()];
            args.extend(kube::base_args(&c));
            args.extend(tail);
            let (set, unset) = kube::proxy_env(port);
            if let Err(e) = platform::terminal_env(&format!("{} {pod}", c.id), &args, &set, &unset) {
                let _ = proxy.send_event(UserEvent::Note(crate::lang::t("app.could_not_open_the_terminal").into(), e.to_string()));
            }
        });
    }

    /// Один запрос состояния на машину одновременно; ssh работает в фоне.
    fn refresh(&mut self, i: usize) {
        if self.states[i].refreshing || self.cfg.machines[i].paused {
            return;
        }
        let m = &self.cfg.machines[i];
        let (program, args) = if m.local {
            match poll::local_command(m) {
                Some(x) => x,
                None => {
                    // спрашивать некого: всё нужное этот компьютер сообщает сам
                    self.on_poll(i, ssh::Output { code: 0, out: String::new(), err: String::new() });
                    return;
                }
            }
        } else {
            (ssh::exe(), ssh::command_args(&self.ssh_cfg, m, "sh"))
        };
        // машина: опрос идёт через её постоянное соединение
        let remote = (!m.local).then(|| (self.sessions.entry(session::key(m)).or_default().clone(), poll::script(m)));
        self.states[i].refreshing = true;
        self.timing[i].last_refresh = Instant::now();
        let (proxy, gen) = (self.proxy.clone(), self.gen);
        let folders = m.local && m.docker;
        std::thread::spawn(move || {
            let mut out = match remote {
                Some((slot, script)) => session::poll(&slot, &program, &args, &script, Duration::from_secs(25)),
                None => ssh::run_program(&program, &args, Duration::from_secs(25)),
            };
            if folders {
                ask_folders(&mut out);
            }
            let _ = proxy.send_event(UserEvent::Poll { idx: i, gen, out });
        });
    }

    fn on_poll(&mut self, i: usize, out: ssh::Output) {
        let m = &self.cfg.machines[i];
        let parsed = status_from(m, &out, self.states[i].status.as_ref());
        if parsed.is_some() {
            self.key_asked.remove(&m.id);
        } else if let Some((name, fp)) = ssh::changed_key(&out.err).filter(|(n, _)| *n == ssh::known_name(m)) {
            if self.key_asked.insert(m.id.clone()) {
                // молча новому ключу не верим: так же выглядит перехват соединения
                let (proxy, gen, label) = (self.proxy.clone(), self.gen, m.label.clone());
                std::thread::spawn(move || {
                    let title = format!("{} · {label}", config::APP);
                    if !platform::confirm(&title, &tr!("app.the_host_key_of_label_changed", label = label, fp = fp), true) {
                        return;
                    }
                    let _ = match ssh::forget_key(&name) {
                        Ok(()) => proxy.send_event(UserEvent::KeyReplaced { idx: i, gen }),
                        Err(e) => proxy.send_event(UserEvent::Note(title, tr!("app.the_old_host_key_was_not_removed", e = e))),
                    };
                });
            }
        }
        let costly = parsed.is_none() && self.costs_login(m);
        let (s, t) = (&mut self.states[i], &mut self.timing[i]);
        s.refreshing = false;
        // после перезагрузки и других действий машину ждём в обычном ритме
        let waiting = Instant::now() < t.fast_until.max(t.down_until);
        t.fails = if costly && !waiting { t.fails.saturating_add(1) } else { 0 };
        t.last_refresh = Instant::now();
        let was_error = !s.error.is_empty();
        match parsed {
            Some(st) => {
                s.error.clear();
                s.status = Some(st);
                s.last_ok = platform::clock();
                // после нашей команды машина ещё несколько секунд отвечает: пометку снимаем, только когда
                // она успела пропасть и вернуться, либо так и не пропала за отведённое время
                if !s.down_note.is_empty() && (t.saw_down || Instant::now() > t.down_until) {
                    s.down_note.clear();
                }
                if was_error && s.answered {
                    notify(&m.label, crate::lang::t("app.back_online"));
                }
            }
            None => {
                let err = if !out.err.is_empty() {
                    ssh::explain(&out.err)
                } else if !out.out.trim().is_empty() {
                    tr!("app.unexpected_reply_from_the_machine", v1 = ssh::first_line(&out.out))
                } else {
                    tr!("app.login_failed_code_code", code = out.code)
                };
                if !was_error && s.down_note.is_empty() {
                    notify(&tr!("app.label_no_connection", label = m.label), &err);
                }
                if !s.down_note.is_empty() {
                    t.saw_down = true;
                    if s.down_note == "выключается" {
                        s.down_note = "выключена".into();
                    }
                }
                s.error = err;
            }
        }
        let back = s.error.is_empty() && (was_error || !s.answered);
        s.answered = true;
        if back {
            // всё, что ходит через вернувшуюся машину, пробуем сразу в обычном ритме
            let id = &self.cfg.machines[i].id;
            let behind: Vec<&str> = self.cfg.machines.iter().filter(|m| m.id == *id || m.jump == *id).map(|m| m.id.as_str()).collect();
            for (m, t) in self.cfg.machines.iter().zip(&mut self.timing) {
                if behind.contains(&m.id.as_str()) {
                    t.fails = 0;
                }
            }
            for (c, f) in self.cfg.clusters.iter().zip(&mut self.kube_fails) {
                if behind.contains(&c.via.as_str()) {
                    *f = 0;
                }
            }
            self.ask_screen(i);
        }
        self.render();
    }

    /// Спрашивает машину, есть ли на ней рабочий стол: один раз, когда она вышла на связь.
    fn ask_screen(&self, i: usize) {
        let m = &self.cfg.machines[i];
        let Some(args) = ssh::script_args(&self.ssh_cfg, m, screen::PROBE).filter(|_| !m.local) else { return };
        let (proxy, gen) = (self.proxy.clone(), self.gen);
        std::thread::spawn(move || {
            let out = ssh::run_program(&ssh::exe(), &args, Duration::from_secs(20));
            if out.code == 0 {
                let _ = proxy.send_event(UserEvent::Screen { idx: i, gen, has: out.out.contains("@@screen") });
            }
        });
    }

    // -------------------------------------------------------------- действия

    /// Сценарий на машине в фоне: сначала без вопросов (`sudo -n`).
    fn run_action(&mut self, i: usize, script: String, ok_text: String, power: Option<bool>, lockout: bool) {
        let m = &self.cfg.machines[i];
        let quiet = script.replace("{SUDO}", "sudo -n");
        let (program, args) = if m.local {
            (PathBuf::from("sh"), vec!["-c".into(), format!("export LC_ALL=C; {quiet}")])
        } else {
            let Some(args) = ssh::script_args(&self.ssh_cfg, m, &quiet) else { return };
            (ssh::exe(), args)
        };
        self.states[i].busy = true;
        self.render();
        let (proxy, gen) = (self.proxy.clone(), self.gen);
        std::thread::spawn(move || {
            let out = ssh::run_program(&program, &args, Duration::from_secs(120));
            let _ = proxy.send_event(UserEvent::Done(Done { idx: i, gen, ok_text, out, script: Some(script), power, lockout }));
        });
    }

    fn on_done(&mut self, d: Done) {
        let i = d.idx;
        let label = self.cfg.machines[i].label.clone();
        let e = d.out.err.to_lowercase();
        let need_sudo = d.out.code != 0 && (e.contains("password is required") || e.contains("a terminal is required"));
        let ssh_failed = d.out.code == 255 || d.out.code < 0;
        let dropped = ssh_failed && (ssh::connection_dropped(&d.out.err) || d.out.err.is_empty());
        self.states[i].busy = false;
        self.timing[i].fast_until = Instant::now() + Duration::from_secs(60); // минуту следим за машиной чаще

        if need_sudo {
            // машина требует пароль: открываем окно терминала, где sudo спросит его сам
            if let Some(script) = &d.script {
                let m = &self.cfg.machines[i];
                let loud = format!("export LC_ALL=C; {}", script.replace("{SUDO}", "sudo"));
                let args = if m.local {
                    vec!["sh".into(), "-c".into(), loud]
                } else {
                    vec![ssh::exe().display().to_string(), "-F".into(), self.ssh_cfg.display().to_string(), "-t".into(), m.alias(), format!("sh -c '{loud}'")]
                };
                match platform::terminal(&format!("{} sudo", m.alias()), &args) {
                    Ok(()) => alert(&label, crate::lang::t("app.the_sudo_password_is_needed")),
                    Err(err) => alert(&label, &tr!("app.could_not_open_a_window", err = err)),
                }
            }
        } else if d.out.code == 0 || (dropped && (d.power.is_some() || d.lockout)) {
            // связь оборвалась раньше ответа - при выключении это и есть успех
            if let Some(reboot) = d.power {
                self.states[i].down_note = if reboot { "перезагружается" } else { "выключается" }.into();
                self.timing[i].saw_down = false;
                self.timing[i].down_until = Instant::now() + Duration::from_secs(120);
            }
            let text = if d.out.code == 0 { d.ok_text } else { crate::lang::t("app.command_sent_the_connection_to").into() };
            notify(&tr!("app.done_label", label = label), &text);
        } else {
            let raw = if d.out.err.is_empty() { d.out.out.trim().to_string() } else { d.out.err.clone() };
            let text = if raw.is_empty() { tr!("app.the_command_exited_with_code", code = d.out.code) } else { ssh::explain(&raw) };
            notify(&tr!("app.failed_label", label = label), &text);
        }
        self.refresh(i);
        self.render();
    }

    fn power(&mut self, i: usize, reboot: bool) {
        let (m, s) = (&self.cfg.machines[i], &self.states[i]);
        if s.busy || !s.online() || m.local {
            return;
        }
        let question = if reboot {
            tr!("app.reboot_label_the_machine_will", label = m.label)
        } else {
            tr!("app.shut_down_label_the_system", label = m.label)
        };
        if !ask(m, &question, !reboot) {
            return;
        }
        let key = m.id.clone();
        self.close_tunnels_of(&key);
        let (script, text) = if reboot { ("{SUDO} systemctl reboot", crate::lang::t("app.the_machine_is_rebooting")) } else { ("{SUDO} systemctl poweroff", crate::lang::t("app.the_machine_is_shutting_down")) };
        self.run_action(i, script.into(), text.into(), Some(reboot), false);
    }

    fn service(&mut self, i: usize, id: &str) {
        let (m, s) = (&self.cfg.machines[i], &self.states[i]);
        let Some(svc) = m.services.iter().find(|x| x.id == id) else { return };
        let Some((state, _)) = model::svc_state(s, svc) else { return };
        if s.busy || !s.online() {
            return;
        }
        let on = state == SvcState::Off;
        let via = s.status.as_ref().map(|st| st.via_iface.as_str()).unwrap_or("");
        let lockout = !on && !svc.iface.is_empty() && svc.iface == via;
        if on && m.prod && !ask(m, &tr!("app.turn_on_label_on_label2", label = svc.label, label2 = m.label), true) {
            return;
        }
        if !on {
            let question = if lockout {
                tr!("app.turn_off_label_on_label2", iface = svc.iface, label = svc.label, label2 = m.label, label3 = m.label)
            } else {
                tr!("app.turn_off_label_on_label2_2", label = svc.label, label2 = m.label)
            };
            if !ask(m, &question, lockout) {
                return;
            }
        }
        let script = if on { svc.on.clone() } else { svc.off.clone() };
        let text = format!("{}: {}", svc.label, if on { crate::lang::t("app.on") } else { crate::lang::t("app.off") });
        self.run_action(i, script, text, None, lockout);
    }

    fn container(&mut self, i: usize, verb: &str, name: &str) {
        let (m, s) = (&self.cfg.machines[i], &self.states[i]);
        // имя пришло от машины: в командную строку идёт только то, что есть в её же списке и прошло проверку
        let Some(c) = s.status.as_ref().and_then(|st| st.containers.as_ref()).and_then(|l| l.iter().find(|c| c.name == name)) else { return };
        if !config::safe_container(name) || !s.online() {
            return;
        }
        if let Some(n) = verb.strip_prefix("dir").and_then(|x| x.parse::<usize>().ok()) {
            // папка контейнера на этом компьютере: открывается файловым менеджером системы
            if let Some((here, _)) = c.dirs.get(n) {
                if m.local {
                    if let Err(e) = platform::open(here) {
                        alert(crate::lang::t("app.could_not_open_the_folder"), &e.to_string());
                    }
                } else if poll::remote_path_ok(here) {
                    let here = here.clone();
                    self.files(i, &here);
                }
            }
            return;
        }
        match verb {
            "shell" | "logs" => {
                // постоянная строка для оболочки ВНУТРИ контейнера: bash, если он там есть, иначе sh
                const INNER: &str = "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi";
                let args: Vec<String> = if m.local {
                    // на этом компьютере docker вызывается напрямую, каждый аргумент отдельно
                    let list: &[&str] = if verb == "logs" { &["docker", "logs", "--tail", "200", "-f", name] } else { &["docker", "exec", "-it", name, "sh", "-c", INNER] };
                    list.iter().map(|x| x.to_string()).collect()
                } else {
                    let remote = if verb == "logs" { format!("docker logs --tail 200 -f {name}") } else { format!("docker exec -it {name} sh -c '{INNER}'") };
                    vec![ssh::exe().display().to_string(), "-F".into(), self.ssh_cfg.display().to_string(), "-t".into(), m.alias(), remote]
                };
                if let Err(e) = platform::terminal(&format!("{} {name}", m.alias()), &args) {
                    alert(crate::lang::t("app.could_not_open_the_terminal"), &e.to_string());
                }
            }
            "start" | "stop" | "restart" => {
                if s.busy {
                    return;
                }
                let question = match verb {
                    "stop" => Some(tr!("app.stop_container_name_on_label", label = m.label, name = name)),
                    "restart" => Some(tr!("app.restart_container_name_on_label", label = m.label, name = name)),
                    _ if m.prod => Some(tr!("app.start_container_name_on_label", label = m.label, name = name)),
                    _ => None,
                };
                if let Some(q) = question {
                    if !ask(m, &q, false) {
                        return;
                    }
                }
                let real = if verb == "start" && c.state == "paused" { "unpause" } else { verb };
                let done = match verb {
                    "start" => crate::lang::t("app.started"),
                    "stop" => crate::lang::t("app.stopped"),
                    _ => crate::lang::t("app.restarted"),
                };
                let (program, args) = if m.local {
                    (PathBuf::from("docker"), vec![real.to_string(), name.to_string()])
                } else {
                    (ssh::exe(), ssh::command_args(&self.ssh_cfg, m, &format!("docker {real} {name}")))
                };
                let ok_text = tr!("app.container_name_done", done = done, name = name);
                self.states[i].busy = true;
                self.render();
                let (proxy, gen) = (self.proxy.clone(), self.gen);
                std::thread::spawn(move || {
                    let out = ssh::run_program(&program, &args, Duration::from_secs(120));
                    let _ = proxy.send_event(UserEvent::Done(Done { idx: i, gen, ok_text, out, script: None, power: None, lockout: false }));
                });
            }
            _ => {}
        }
    }

    fn terminal(&mut self, i: usize) {
        let m = &self.cfg.machines[i];
        if m.local {
            return;
        }
        let args = vec![ssh::exe().display().to_string(), "-F".into(), self.ssh_cfg.display().to_string(), m.alias()];
        if let Err(e) = platform::terminal(&m.alias(), &args) {
            alert(crate::lang::t("app.could_not_open_the_terminal"), &e.to_string());
        }
    }

    /// Окно-проводник с папкой удалённой машины: отдельная программа, файлы ходят через тот же ssh.
    /// «~» - домашняя папка пользователя.
    fn files(&mut self, i: usize, path: &str) {
        let m = &self.cfg.machines[i];
        if m.local {
            return;
        }
        let exe = std::env::current_exe().unwrap_or_default().with_file_name(if cfg!(windows) { "tray-remote-control-settings.exe" } else { "tray-remote-control-settings" });
        if let Err(e) = Command::new(&exe).arg("--files").arg(&self.ssh_cfg).arg(m.alias()).arg(&m.label).arg(path).arg(&self.cfg_file).spawn() {
            alert(crate::lang::t("app.could_not_open_the_files"), &format!("{}: {e}", exe.display()));
        }
    }

    /// Окно с экраном машины: отдельная программа, картинка идёт через тот же ssh.
    fn screen(&mut self, i: usize) {
        let m = &self.cfg.machines[i];
        if m.local {
            return;
        }
        let exe = std::env::current_exe().unwrap_or_default().with_file_name(if cfg!(windows) { "tray-remote-control-settings.exe" } else { "tray-remote-control-settings" });
        if let Err(e) = Command::new(&exe).arg("--screen").arg(&self.ssh_cfg).arg(m.alias()).arg(&m.label).arg(&self.cfg_file).spawn() {
            alert(crate::lang::t("app.could_not_open_the_screen"), &format!("{}: {e}", exe.display()));
        }
    }

    /// Своя команда из настроек: терминал на машине, в котором она сразу выполняется.
    fn command(&mut self, i: usize, id: &str) {
        let m = &self.cfg.machines[i];
        let Some(c) = m.commands.iter().find(|c| c.id == id) else { return };
        if m.prod && !ask(m, &tr!("app.run_label_on_label2", label = c.label, label2 = m.label, run = c.run), true) {
            return;
        }
        let args: Vec<String> = if !m.local {
            vec![ssh::exe().display().to_string(), "-F".into(), self.ssh_cfg.display().to_string(), "-t".into(), m.alias(), c.run.clone()]
        } else if cfg!(windows) {
            vec!["cmd.exe".into(), "/c".into(), c.run.clone()]
        } else {
            vec!["sh".into(), "-c".into(), c.run.clone()]
        };
        if let Err(e) = platform::terminal(&format!("{} {}", m.alias(), c.id), &args) {
            alert(crate::lang::t("app.could_not_open_the_terminal"), &e.to_string());
        }
    }

    // -------------------------------------------------------------- туннели

    fn close_tunnels_of(&mut self, machine: &str) {
        let keys: Vec<String> = self.tunnels.iter().filter(|(_, t)| t.machine == machine).map(|(k, _)| k.clone()).collect();
        for k in keys {
            if let Some(t) = self.tunnels.remove(&k) {
                kill(&t.child);
            }
        }
    }

    fn prune_tunnels(&mut self) {
        let dead: Vec<String> = self
            .tunnels
            .iter()
            .filter(|(_, t)| t.up && t.child.lock().map(|mut g| g.as_mut().map(|c| c.try_wait().map(|x| x.is_some()).unwrap_or(true)).unwrap_or(true)).unwrap_or(true))
            .map(|(k, _)| k.clone())
            .collect();
        if dead.is_empty() {
            return;
        }
        for k in dead {
            if let Some(t) = self.tunnels.remove(&k) {
                kill(&t.child);
                notify(&t.label, crate::lang::t("app.the_tunnel_closed_on_its"));
            }
        }
        self.render();
    }

    /// Щелчок по пункту туннеля: открытый закрывается, закрытый открывается.
    fn tunnel(&mut self, i: usize, id: &str) {
        let m = &self.cfg.machines[i];
        let Some(t) = m.tunnels.iter().find(|x| x.id == id) else { return };
        if t.socks {
            return self.site(i, id);
        }
        let key = format!("{}/{}", m.id, t.id);
        if let Some(run) = self.tunnels.remove(&key) {
            kill(&run.child);
            if run.up {
                notify(&run.label, crate::lang::t("app.tunnel_closed"));
            }
            self.render();
            return;
        }
        let s = &self.states[i];
        if !s.online() || s.busy || !model::missing(m, s, t).is_empty() {
            return;
        }
        let forward = format!("127.0.0.1:{}:{}:{}", t.port, t.remote_host, t.remote_port);
        let args: Vec<String> = [
            "-F", &self.ssh_cfg.display().to_string(), "-N", "-T", "-L", &forward,
            "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", &m.alias(),
        ]
        .iter()
        .map(|x| x.to_string())
        .collect();
        let slot = Arc::new(Mutex::new(None));
        self.tunnels.insert(key.clone(), TunnelRun { child: slot.clone(), label: format!("{} · {}", t.label, m.label), machine: m.id.clone(), up: false });
        let (proxy, gen, port) = (self.proxy.clone(), self.gen, t.port);
        self.render();
        // ssh без окна → ждём локальный порт → убеждаемся, что жив именно наш процесс
        std::thread::spawn(move || {
            let problem = (|| {
                if port_open(port) {
                    return Some(tr!("app.local_port_port_is_already", port = port));
                }
                let mut cmd = Command::new(ssh::exe());
                cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
                let child = match ssh::quiet(&mut cmd).spawn() {
                    Ok(c) => c,
                    Err(e) => return Some(tr!("app.could_not_start_ssh_e", e = e)),
                };
                platform::tie_to_us(&child);
                *slot.lock().ok()? = Some(child);
                for _ in 0..40 {
                    let exited = {
                        let mut g = slot.lock().ok()?;
                        match g.as_mut() {
                            None => return Some(String::new()), // отменили, пока поднимался
                            Some(c) => c.try_wait().ok().flatten().is_some(),
                        }
                    };
                    if exited {
                        let mut err = String::new();
                        if let Some(mut c) = slot.lock().ok()?.take() {
                            if let Some(mut pipe) = c.stderr.take() {
                                let _ = pipe.read_to_string(&mut err);
                            }
                        }
                        return Some(ssh::explain(&err));
                    }
                    if port_open(port) {
                        std::thread::sleep(Duration::from_millis(400)); // слушать должен наш ssh, а не чужой процесс
                        let alive = slot.lock().ok()?.as_mut().map(|c| c.try_wait().ok().flatten().is_none()).unwrap_or(false);
                        return if alive { None } else { Some(crate::lang::t("app.the_tunnel_closed_immediately").into()) };
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
                Some(crate::lang::t("app.the_tunnel_did_not_come").into())
            })();
            let _ = proxy.send_event(UserEvent::Tunnel { key, gen, problem });
        });
    }

    fn on_tunnel(&mut self, key: String, problem: Option<String>) {
        let Some(run) = self.tunnels.get_mut(&key) else { return };
        if let Some(p) = problem {
            let label = run.label.clone();
            if let Some(run) = self.tunnels.remove(&key) {
                kill(&run.child);
            }
            if !p.is_empty() {
                notify(&tr!("app.label_failed", label = label), &p);
            }
            // программа без своего туннеля не запускается: сказать, почему
            for (prog, ..) in self.launches.iter().filter(|l| l.3.contains(&key)) {
                alert(&tr!("app.could_not_start_v1", v1 = prog), &tr!("app.the_tunnel_v1_did_not_open", v1 = label));
            }
            self.launches.retain(|l| !l.3.contains(&key));
            self.render();
            return;
        }
        run.up = true;
        let label = run.label.clone();
        let for_program = self.launches.iter().any(|l| l.3.contains(&key));
        let found = self.cfg.machines.iter().find_map(|m| m.tunnels.iter().find(|t| format!("{}/{}", m.id, t.id) == key).map(|t| (m, t)));
        if let Some((m, t)) = found {
            // ради программы - без сообщения: ответом служит сама запущенная программа
            if !for_program && !t.page {
                notify(&label, &tr!("app.tunnel_open_at_port", port = t.port));
            } else if !for_program {
                match open_page(&self.cfg, m, t, 0) {
                    Ok(()) => notify(&label, crate::lang::t("app.tunnel_open_the_page_is")),
                    Err(e) => alert(&label, &tr!("app.the_tunnel_is_open_but", e = e)),
                }
            }
        }
        for l in &mut self.launches {
            l.3.retain(|k| *k != key);
        }
        for (prog, path, args, _) in self.launches.iter().filter(|l| l.3.is_empty()) {
            if let Err(e) = platform::launch(path, args) {
                alert(&tr!("app.could_not_start_v1", v1 = prog), &e.to_string());
            }
        }
        self.launches.retain(|l| !l.3.is_empty());
        self.render();
    }

    /// Щелчок по программе «Быстрых ссылок»: её пробросы поднимаются первыми, запуск - когда готовы все.
    fn launch_program(&mut self, n: usize) {
        if let Some(config::Quick::Program(p)) = self.cfg.quick.get(n).map(|q| &q.what) {
            // сначала пробросы программы: закрытые открываются, запуск - когда поднимутся все
            let mut wait = Vec::new();
            let mut blocked = None;
            for &(i, t) in &p.tunnels {
                let (m, tun) = (&self.cfg.machines[i], &self.cfg.machines[i].tunnels[t]);
                let key = format!("{}/{}", m.id, tun.id);
                match self.tunnels.get(&key) {
                    Some(run) if run.up => {}
                    Some(_) => wait.push(key),
                    None => {
                        let s = &self.states[i];
                        if !s.online() || s.busy || !model::missing(m, s, tun).is_empty() {
                            blocked = Some(format!("{} · {}", tun.label, m.label));
                            break;
                        }
                        wait.push(key);
                    }
                }
            }
            let (label, path, args) = (p.label.clone(), p.path.clone(), p.args.clone());
            if let Some(t) = blocked {
                alert(&tr!("app.could_not_start_v1", v1 = label), &tr!("app.the_tunnel_v1_cannot_open_now", v1 = t));
                return;
            }
            if !wait.is_empty() {
                let opening: Vec<(usize, String)> = p.tunnels.iter().map(|&(i, t)| (i, self.cfg.machines[i].tunnels[t].id.clone())).collect();
                self.launches.push((label, path, args, wait.clone()));
                for (i, tid) in opening {
                    let key = format!("{}/{}", self.cfg.machines[i].id, tid);
                    if wait.contains(&key) && !self.tunnels.contains_key(&key) {
                        self.tunnel(i, &tid);
                    }
                }
                return;
            }
            if let Err(e) = platform::launch(&path, &args) {
                alert(&tr!("app.could_not_start_v1", v1 = label), &e.to_string());
            }
        }
    }

    /// Пункт «Прокси»: работающий выключается (кластеры поднимут его сами, когда понадобится), выключенный включается.
    fn proxy_toggle(&mut self, i: usize) {
        let id = self.cfg.machines[i].id.clone();
        if self.proxy_starting.contains(&id) {
            return;
        }
        if self.proxy_port(&id).is_some() {
            if let Ok(mut g) = self.slot_of(&id).try_lock() {
                g.take();
            }
            self.render();
        } else {
            self.start_proxy(i, None);
        }
    }

    /// Щелчок по сайту: прокси работает - браузер сразу, иначе сначала прокси.
    fn site(&mut self, i: usize, tid: &str) {
        let m = &self.cfg.machines[i];
        let Some(t) = m.tunnels.iter().find(|x| x.id == tid && x.socks) else { return };
        let s = &self.states[i];
        if !s.online() || s.busy || !model::missing(m, s, t).is_empty() || self.proxy_starting.contains(&m.id) {
            return;
        }
        match self.proxy_port(&m.id.clone()) {
            Some(port) => {
                self.open_site(i, tid, port);
                self.fetch_favicons(i, port);
            }
            None => self.start_proxy(i, Some(tid.into())),
        }
    }

    /// Поднимает прокси машины в фоне (ssh -D) и присылает `UserEvent::Proxy`.
    fn start_proxy(&mut self, i: usize, open: Option<String>) {
        let m = &self.cfg.machines[i];
        let (machine, alias) = (m.id.clone(), m.alias());
        self.proxy_starting.insert(machine.clone());
        let slot = self.slot_of(&machine);
        let (proxy, gen, ssh_cfg) = (self.proxy.clone(), self.gen, self.ssh_cfg.clone());
        self.render();
        std::thread::spawn(move || {
            let res = kube::ensure(&slot, &ssh_cfg, &alias);
            let _ = proxy.send_event(UserEvent::Proxy { machine, gen, open, res });
        });
    }

    /// Прокси поднялся не на своём порту (тот занят): сказать, где адрес вписан - там его поправят.
    fn notify_moved_ports(&self) {
        for (alias, old, new) in kube::take_moved() {
            let label = self.cfg.machines.iter().find(|m| m.alias() == alias).map(|m| m.label.clone()).unwrap_or(alias);
            notify(&label, &tr!("app.proxy_port_old_busy_now_new", old = old, new = new));
        }
    }

    fn on_proxy(&mut self, machine: String, open: Option<String>, res: Result<u16, String>) {
        self.proxy_starting.remove(&machine);
        self.notify_moved_ports();
        match res {
            Ok(port) => {
                if let Some(i) = self.cfg.machines.iter().position(|m| m.id == machine) {
                    if let Some(tid) = open {
                        self.open_site(i, &tid, port);
                    }
                    self.fetch_favicons(i, port);
                }
            }
            Err(e) => {
                let label = self.cfg.machines.iter().find(|m| m.id == machine).map(|m| m.label.clone()).unwrap_or(machine);
                notify(&tr!("app.label_the_proxy_did_not", label = label), &e);
            }
        }
        self.render();
    }

    fn open_site(&mut self, i: usize, tid: &str, port: u16) {
        let m = &self.cfg.machines[i];
        let Some(t) = m.tunnels.iter().find(|x| x.id == tid) else { return };
        let label = format!("{} · {}", t.label, m.label);
        // порт сменился, а окно браузера этой машины уже открыто: оно ещё идёт через старый порт
        if self.browser_port.insert(m.id.clone(), port).map(|old| old != port).unwrap_or(false) {
            notify(&label, crate::lang::t("app.the_proxy_port_changed_close"));
        }
        // успех виден по самому браузеру: уведомление только об ошибке
        if let Err(e) = open_page(&self.cfg, m, t, port) {
            alert(&label, &tr!("app.the_browser_did_not_start", e = e));
        }
    }

    // -------------------------------------------------------------- меню

    /// Щелчок по пункту меню. Возвращает `true`, если нужно выйти.
    fn on_menu(&mut self, id: &str) -> bool {
        self.view.restore_check(id);
        // копия из «Быстрых ссылок» делает то же, что пункт машины
        let id = id.strip_prefix("q:").unwrap_or(id);
        match id {
            "quit" => return true,
            "refresh" => {
                for i in 0..self.cfg.machines.len() {
                    self.refresh(i);
                }
                for k in 0..self.cfg.clusters.len() {
                    self.refresh_kube(k);
                }
                self.render();
            }
            "autostart" => {
                if let Err(e) = platform::set_autostart(!platform::autostart_enabled()) {
                    alert(crate::lang::t("app.autostart"),&e.to_string());
                }
                self.render();
            }
            "notify" => {
                let f = quiet_file();
                let r = if f.exists() { std::fs::remove_file(&f) } else { f.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&f, "")) };
                if let Err(e) = r {
                    alert(crate::lang::t("menu.notifications"), &e.to_string());
                }
                self.render();
            }
            "mcp" => {
                if let Err(e) = agents::set_enabled(!agents::enabled_for(&self.cfg_file), &self.cfg_file) {
                    alert(crate::lang::t("app.agent_access"), &e.to_string());
                }
                self.render();
            }
            "mcplog" => {
                let f = agents::log_file();
                if !f.is_file() {
                    agents::log("-", "-", crate::lang::t("app.log_created"), "");
                }
                if let Err(e) = platform::edit(&f, &self.cfg.editor) {
                    alert(crate::lang::t("app.could_not_open_the_log"), &e.to_string());
                }
            }
            "update-check" => self.check_update(true),
            "help-github" => {
                let _ = platform::open(&format!("https://github.com/{}", update::REPO));
            }
            "help-changelog" => {
                // журнал той сборки, что стоит: ночная - по её коммиту, выпуск - по тегу
                let at = if update::commit().is_empty() { format!("v{}", update::current()) } else { update::commit().to_string() };
                let _ = platform::open(&format!("https://github.com/{}/blob/{at}/CHANGELOG.md", update::REPO));
            }
            "help-about" => platform::info(
                &tr!("app.about_v1", v1 = config::APP),
                &tr!("app.v1_v2_one_tray_icon", v1 = config::APP, v2 = update::current_full(), v3 = update::REPO),
            ),
            "update" => self.start_update(),
            "settings" => self.settings(None),
            "pair" => self.settings(Some("--pair")),
            "edit" => {
                if let Err(e) = platform::edit(&self.cfg_file, &self.cfg.editor) {
                    alert(crate::lang::t("app.could_not_open_the_settings"), &e.to_string());
                }
            }
            // где лежит сама программа (путь к ней нужен, например, агенту для MCP); через пару дней его
            // никто не помнит, особенно если программа обновляется сама
            "folder" => {
                if let Err(e) = platform::open(&platform::program_dir().to_string_lossy()) {
                    alert(crate::lang::t("app.could_not_open_the_folder"), &e.to_string());
                }
            }
            _ if id.starts_with("p:") => {
                if let Ok(n) = id[2..].parse::<usize>() {
                    self.launch_program(n);
                }
            }
            _ if id.starts_with("copy:") => {
                let text = id.split_once('#').map(|(_, t)| t).unwrap_or_default();
                if !platform::copy(text) {
                    alert(crate::lang::t("app.could_not_copy"), text);
                }
            }
            _ if id.starts_with("k:") => {
                // k:<номер кластера>:log:<пространство имён>:<под>:<контейнер>
                let parts: Vec<&str> = id.splitn(6, ':').collect();
                if let [_, k, verb, ns, pod, container] = parts.as_slice() {
                    if let Ok(k) = k.parse::<usize>() {
                        if k < self.cfg.clusters.len() {
                            match *verb {
                                "log" => self.pod_logs(k, ns, pod, container),
                                "con" => self.pod_console(k, ns, pod, container),
                                "fil" => self.pod_window(k, ns, pod, container),
                                _ => {}
                            }
                        }
                    }
                }
            }
            _ => {
                // m:<номер машины>:<действие>[:<что>...]
                let parts: Vec<&str> = id.splitn(4, ':').collect();
                let (Some(&"m"), Some(i)) = (parts.first(), parts.get(1).and_then(|x| x.parse::<usize>().ok())) else { return false };
                if i >= self.cfg.machines.len() {
                    return false;
                }
                match (parts.get(2).copied(), parts.get(3).copied()) {
                    (Some("stop"), _) => self.power(i, false),
                    (Some("reboot"), _) => self.power(i, true),
                    (Some("term"), _) => self.terminal(i),
                    (Some("files"), _) => self.files(i, "~"),
                    (Some("screen"), _) => self.screen(i),
                    (Some("svc"), Some(svc)) => self.service(i, svc),
                    (Some("cmd"), Some(c)) => self.command(i, c),
                    (Some("tun"), Some(t)) => self.tunnel(i, t),
                    (Some("proxy"), _) => self.proxy_toggle(i),
                    (Some("pause"), _) => self.set_paused(i, true),
                    (Some("resume"), _) => self.set_paused(i, false),
                    (Some("ctr"), Some(rest)) => {
                        if let Some((verb, name)) = rest.split_once(':') {
                            self.container(i, verb, name);
                        }
                    }
                    _ => {}
                }
            }
        }
        false
    }

    /// Выключает или включает опрос машины: `"paused"` в файле настроек, затем настройки перечитываются.
    fn set_paused(&mut self, i: usize, on: bool) {
        let id = self.cfg.machines[i].id.clone();
        let res = (|| -> Result<(), String> {
            let real = std::fs::canonicalize(&self.cfg_file).unwrap_or_else(|_| self.cfg_file.clone());
            let text = std::fs::read_to_string(&real).map_err(|e| e.to_string())?;
            let mut root: serde_json::Value = serde_json::from_str(&config::strip_comments(text.trim_start_matches('\u{feff}'))).map_err(|e| e.to_string())?;
            // встроенная запись «этот компьютер» может отсутствовать в файле: её опрос не выключается
            let m = root.get_mut("machines").and_then(|x| x.get_mut(&id)).and_then(|x| x.as_object_mut()).ok_or_else(|| id.clone())?;
            if on {
                m.insert("paused".into(), true.into());
            } else {
                m.remove("paused");
            }
            // как окно настроек: во временный файл рядом и подменой, чтобы не прочитать недописанным
            let mut part = real.as_os_str().to_owned();
            part.push(".saving");
            let part = PathBuf::from(part);
            std::fs::write(&part, serde_json::to_string_pretty(&root).map_err(|e| e.to_string())? + "\n").map_err(|e| e.to_string())?;
            std::fs::rename(&part, &real).map_err(|e| {
                let _ = std::fs::remove_file(&part);
                e.to_string()
            })
        })();
        if let Err(e) = res {
            alert(crate::lang::t("app.the_settings_file_was_not_changed"), &e);
            return;
        }
        self.cfg_pending = None;
        self.load_from(false);
        self.render();
    }

    /// Окно настроек - отдельная программа рядом с этой: её память занята, только пока окно открыто.
    /// После каждого сохранения окно пишет в вывод «saved» - настройки перечитываются сразу. Нет программы окна -
    /// файл открывается в редакторе.
    /// `mode` - режим окна: `--pair` вместо самих настроек (одно окно на оба).
    fn settings(&mut self, mode: Option<&str>) {
        if self.settings_open.load(Ordering::SeqCst) {
            return;
        }
        let exe = std::env::current_exe().unwrap_or_default().with_file_name(if cfg!(windows) { "tray-remote-control-settings.exe" } else { "tray-remote-control-settings" });
        match Command::new(&exe).args(mode).arg(&self.cfg_file).stdout(Stdio::piped()).spawn() {
            Ok(mut child) => {
                let (flag, closed, proxy) = (self.settings_open.clone(), self.settings_closed.clone(), self.proxy.clone());
                flag.store(true, Ordering::SeqCst);
                // окно пишет «saved» после каждого сохранения - перечитать сразу, не ждать закрытия
                let out = child.stdout.take();
                std::thread::spawn(move || {
                    if let Some(out) = out {
                        use std::io::BufRead;
                        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                            if line == "saved" {
                                let _ = proxy.send_event(UserEvent::SettingsSaved);
                            }
                        }
                    }
                    let _ = child.wait();
                    if let Ok(mut t) = closed.lock() {
                        *t = Some(Instant::now());
                    }
                    flag.store(false, Ordering::SeqCst);
                });
            }
            Err(_) if mode.is_some() => alert(crate::lang::t("app.could_not_open_the_window"), &exe.display().to_string()),
            Err(_) => {
                if let Err(e) = platform::edit(&self.cfg_file, &self.cfg.editor) {
                    alert(crate::lang::t("app.could_not_open_the_settings"), &e.to_string());
                }
            }
        }
    }

    fn quit(&mut self) {
        for t in self.tunnels.values() {
            kill(&t.child);
        }
        self.tunnels.clear();
        // прокси закрываются сразу; ячейку, занятую фоновым потоком, он отпустит сам при выходе
        for slot in self.socks.values() {
            if let Ok(mut g) = slot.try_lock() {
                g.take();
            }
        }
        self.socks.clear();
        self.sessions.clear();
        self.tray.take();
    }
}

/// Контейнеры этого компьютера: вторым вопросом к docker - какие папки к ним подключены. Ответ
/// дописывается к ответу на опрос после отметки.
fn ask_folders(out: &mut ssh::Output) {
    let names = poll::container_names(&out.out);
    if names.is_empty() {
        return;
    }
    let more = ssh::run_program(std::path::Path::new("docker"), &poll::mounts_args(&names), Duration::from_secs(15));
    if more.code == 0 {
        out.out.push_str(poll::MOUNTS);
        out.out.push_str(&more.out);
    }
}

/// Состояние машины из ответа на опрос; `None` - ответ непонятен.
fn status_from(m: &Machine, out: &ssh::Output, prev: Option<&poll::Status>) -> Option<poll::Status> {
    // отметка с папками дописывается только к ответу этого компьютера; ответ удалённой машины целый
    let (answer, mounts) = if m.local { out.out.split_once(poll::MOUNTS).unwrap_or((&out.out, "")) } else { (out.out.as_str(), "") };
    let mut parsed = if m.local && cfg!(windows) { Some(poll::local_windows(m, out.code, answer, &out.err, prev)) } else { poll::parse(answer, m, prev) };
    if let (true, Some(list)) = (m.local, parsed.as_mut().and_then(|st| st.containers.as_mut())) {
        poll::apply_mounts(list, mounts);
    }
    // встроенная запись «этот компьютер»: нет docker - нет и пункта с контейнерами, без жалоб
    if let (true, Some(st)) = (m.docker_auto, parsed.as_mut()) {
        if st.docker_missing {
            st.containers = None;
            st.docker_error.clear();
        }
    }
    parsed
}

/// Проверка опроса удалённой машины на живой системе: опрашивает первую удалённую машину из настроек
/// так же, как это делает программа, и пишет её меню в файл. Код 0 - машина ответила и ответ понят.
fn selftest_remote(cfg_file: &str, file: &str) -> i32 {
    let c = crate::config::load(std::path::Path::new(cfg_file), false);
    let Ok(ssh_cfg) = ssh::write_config(&c) else { return 1 };
    let mut states = Vec::new();
    let mut ok = false;
    let mut asked = false;
    for m in &c.machines {
        let mut st = MState::default();
        if !m.local && !asked {
            asked = true;
            if let Some(args) = ssh::script_args(&ssh_cfg, m, &poll::script(m)) {
                let out = ssh::run_program(&ssh::exe(), &args, Duration::from_secs(25));
                st.status = status_from(m, &out, None);
                st.answered = true;
                st.last_ok = platform::clock();
                ok = st.status.is_some();
                if !ok {
                    st.error = format!("непонятный ответ (код {}): {}", out.code, ssh::first_line(if out.err.is_empty() { &out.out } else { &out.err }));
                }
            }
        }
        states.push(st);
    }
    // кластеры - так же, как в работе: через машину, если вход через неё
    let mut kube = Vec::new();
    for cl in &c.clusters {
        let mut socks = None;
        let port = match c.machines.iter().find(|m| m.id == cl.via) {
            Some(m) => kube::Socks::start(&ssh_cfg, &m.alias()).map(|s| {
                let p = s.port;
                socks = Some(s);
                Some(p)
            }),
            None => Ok(None),
        };
        let res = port.and_then(|p| kube::poll(cl, p));
        ok &= res.is_ok();
        kube.push(match res {
            Ok(a) => KState { answer: Some(a), answered: true, last_ok: platform::clock(), ..Default::default() },
            Err(e) => KState { error: e, answered: true, ..Default::default() },
        });
        drop(socks);
    }
    let mut text = String::new();
    model::dump(&model::build_with(&c, &states, &kube, &[], &[], false), 0, &mut text);
    if std::fs::write(file, text).is_err() {
        return 1;
    }
    if ok {
        0
    } else {
        2
    }
}

/// Проверка «этого компьютера» на живой системе: опрашивает его так же, как это делает программа, и
/// пишет получившееся меню в файл. Код 0 - сведения о системе получены, 2 - нет.
fn selftest_local(file: &str) -> i32 {
    let c = crate::config::load(std::path::Path::new("trc-selftest-no-such-file.json"), false);
    let Some(m) = c.machines.first().filter(|m| m.local) else { return 1 };
    let mut out = match poll::local_command(m) {
        Some((program, args)) => ssh::run_program(&program, &args, Duration::from_secs(25)),
        None => ssh::Output { code: 0, out: String::new(), err: String::new() },
    };
    if m.docker {
        ask_folders(&mut out);
    }
    let status = status_from(m, &out, None);
    let ok = status.as_ref().map(|s| s.cpus > 0 && s.mem_gb > 0.0 && s.disk_gb > 0.0).unwrap_or(false);
    let states = vec![MState { answered: true, error: if status.is_some() { String::new() } else { format!("непонятный ответ: {}", ssh::first_line(&out.out)) }, status, last_ok: platform::clock(), ..Default::default() }];
    let mut text = String::new();
    model::dump(&model::build(&c, &states, &[], &[], false), 0, &mut text);
    if std::fs::write(file, text).is_err() {
        return 1;
    }
    if ok {
        0
    } else {
        2
    }
}

/// Открывает страницу туннеля: для проброса - обычная ссылка, для сайта через прокси - браузер в
/// профиле машины (один на все её сайты), где все запросы (и имена сайтов) идут через прокси на `port`.
fn open_page(c: &Config, m: &Machine, t: &Tunnel, port: u16) -> std::io::Result<()> {
    let preferred = if t.browser.is_empty() { &c.browser } else { &t.browser };
    if !t.socks {
        if t.browser.is_empty() {
            return platform::open(&t.url);
        }
        let b = platform::browser(&t.browser).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, tr!("app.browser_not_found_browser", browser = t.browser)))?;
        return Command::new(b.exe).arg(&t.url).spawn().map(|_| ());
    }
    let b = platform::browser(preferred).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, crate::lang::t("app.no_suitable_browser_found_chrome")))?;
    let name = if t.profile.is_empty() { format!("trc-{}", m.id) } else { t.profile.clone() };
    let name = if b.firefox { format!("{name}-firefox") } else { name };
    // свой браузер сервера: пароли, куки и расширения переживают перезагрузку, а временную папку
    // система может вычистить. Основной браузер пользователя не трогается: это отдельные папки.
    let dir = ssh::config_path().with_file_name("browsers").join(&name);
    let old = std::env::temp_dir().join(&name);
    if !dir.exists() && old.is_dir() {
        // профиль из прежней временной папки переезжает; не вышло (браузер ещё открыт, другой диск) -
        // пока работаем со старым, переезд будет при следующем запуске
        let _ = std::fs::create_dir_all(dir.parent().unwrap_or(&dir));
        if std::fs::rename(&old, &dir).is_err() {
            return launch_browser(&b, &old, port, &t.url);
        }
    }
    launch_browser(&b, &dir, port, &t.url)
}

/// Запускает браузер `b` с профилем `dir`, прокси на `port` и адресом `url`.
fn launch_browser(b: &platform::Browser, dir: &std::path::Path, port: u16, url: &str) -> std::io::Result<()> {
    let mut cmd = Command::new(&b.exe);
    if b.firefox {
        // Firefox не принимает прокси из командной строки: настройки кладутся в отдельный профиль
        std::fs::create_dir_all(dir)?;
        let prefs = format!(
            "user_pref(\"network.proxy.type\", 1);\nuser_pref(\"network.proxy.socks\", \"127.0.0.1\");\nuser_pref(\"network.proxy.socks_port\", {});\nuser_pref(\"network.proxy.socks_version\", 5);\nuser_pref(\"network.proxy.socks_remote_dns\", true);\nuser_pref(\"network.proxy.no_proxies_on\", \"\");\nuser_pref(\"network.trr.mode\", 5);\n",
            port
        );
        std::fs::write(dir.join("user.js"), prefs)?;
        // без -no-remote: второй запуск с тем же -profile передаёт адрес уже работающему Firefox этого
        // профиля (новая вкладка), а не падает с «уже запущен». user.js читается только при старте,
        // поэтому смену порта подхватит лишь перезапущенный браузер (об этом говорит уведомление).
        cmd.arg("-profile").arg(dir).arg("-new-tab").arg(url);
    } else {
        cmd.arg(format!("--user-data-dir={}", dir.display())).arg(format!("--proxy-server=socks5://127.0.0.1:{port}")).arg(url);
    }
    cmd.spawn().map(|_| ())
}

/// Самопроверка без окна и сети: читает файл настроек и сохранённый ответ машины на опрос, печатает
/// рядом с ответом меню текстом, сценарий опроса и файл настроек ssh. Код: 0 - ответ хороший,
/// 2 - ответ с ошибкой или мусор, 1 - сбой.
fn selftest(cfg_file: &str, answer_file: &str) -> i32 {
    let c = crate::config::load(std::path::Path::new(cfg_file), false);
    let Ok(answer) = std::fs::read(answer_file) else { return 1 };
    let answer = String::from_utf8_lossy(&answer);
    let mut all_ok = true;
    let states: Vec<MState> = c
        .machines
        .iter()
        .map(|m| {
            let mut s = MState { answered: true, ..Default::default() };
            match poll::parse(&answer, m, None) {
                Some(st) => {
                    s.status = Some(st);
                    s.last_ok = "12:00:00".into();
                }
                None => {
                    s.error = format!("непонятный ответ машины: {}", ssh::first_line(&answer));
                    all_ok = false;
                }
            }
            s
        })
        .collect();
    let mut out = String::new();
    model::dump(&model::build(&c, &states, &[], &[], false), 0, &mut out);
    let ssh_cfg = ssh::config_path();
    for m in &c.machines {
        if m.local {
            match poll::local_command(m) {
                Some((program, args)) => out.push_str(&format!("\n--- опрос {} (этот компьютер)\n{} {:?}\n", m.id, program.display(), args)),
                None => out.push_str(&format!("\n--- опрос {} (этот компьютер): сведения даёт сама система\n", m.id)),
            }
        } else {
            out.push_str(&format!("\n--- опрос {}\nssh {:?}\n", m.id, ssh::script_args(&ssh_cfg, m, &poll::script(m)).unwrap_or_default()));
        }
        for s in &m.services {
            out.push_str(&format!("служба {}: on = {} | off = {}\n", s.id, s.on, s.off));
        }
    }
    out.push_str(&format!("\n--- {}\n{}", ssh_cfg.display(), ssh::build_config(&c, &ssh_cfg)));
    if std::fs::write(format!("{answer_file}.menu.txt"), out).is_err() {
        return 1;
    }
    if all_ok {
        0
    } else {
        2
    }
}

fn main() {
    platform::extend_path();
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 4 && args[1] == "--selftest" {
        std::process::exit(selftest(&args[2], &args[3]));
    }
    if args.len() == 4 && args[1] == "--selftest-remote" {
        std::process::exit(selftest_remote(&args[2], &args[3]));
    }
    if args.len() == 3 && args[1] == "--selftest-local" {
        std::process::exit(selftest_local(&args[2]));
    }
    if !platform::single_instance() {
        return;
    }
    #[cfg(windows)]
    register_app_id();

    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        // программа живёт в строке меню: значок в Dock ей не нужен, даже если её запустили не из .app
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }
    // щелчки по пунктам меню приходят из другого потока - пересылаем их в цикл сообщений
    let menu_proxy = Mutex::new(event_loop.create_proxy());
    MenuEvent::set_event_handler(Some(Arc::new(move |e| {
        if let Ok(p) = menu_proxy.lock() {
            let _ = p.send_event(UserEvent::Menu(e));
        }
    })));

    // tao на Linux в `WaitUntil` не заводит таймер: без посторонних событий цикл спит, и опрос встаёт
    #[cfg(target_os = "linux")]
    {
        let proxy = event_loop.create_proxy();
        std::thread::spawn(move || {
            while proxy.send_event(UserEvent::Tick).is_ok() {
                std::thread::sleep(TICK);
            }
        });
    }

    let mut app = App::new(event_loop.create_proxy());
    event_loop.run(move |event, _, control_flow| {
        match event {
            // значок создаётся, когда цикл сообщений уже работает (так требует macOS)
            Event::NewEvents(StartCause::Init) => {
                app.render();
                app.tick();
                if app.cfg.machines.is_empty() && app.cfg.clusters.is_empty() {
                    notify(config::APP, crate::lang::t("app.no_machines_defined_open_the"));
                }
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => app.tick(),
            #[cfg(target_os = "linux")]
            Event::UserEvent(UserEvent::Tick) => app.tick(),
            Event::UserEvent(UserEvent::Menu(e)) => {
                if app.on_menu(&e.id.0) {
                    app.quit();
                    *control_flow = ControlFlow::Exit;
                    return;
                }
            }
            Event::UserEvent(UserEvent::Poll { idx, gen, out }) if gen == app.gen => app.on_poll(idx, out),
            Event::UserEvent(UserEvent::Done(d)) if d.gen == app.gen => app.on_done(d),
            Event::UserEvent(UserEvent::Tunnel { key, gen, problem }) if gen == app.gen => app.on_tunnel(key, problem),
            Event::UserEvent(UserEvent::Proxy { machine, gen, open, res }) if gen == app.gen => app.on_proxy(machine, open, res),
            Event::UserEvent(UserEvent::Favicon { key, gen }) if gen == app.gen => app.on_favicon(key),
            Event::UserEvent(UserEvent::SettingsSaved) => {
                app.cfg_pending = None;
                app.load_from(false);
                app.render();
            }
            Event::UserEvent(UserEvent::Kube { idx, gen, res }) if gen == app.gen => app.on_kube(idx, res),
            Event::UserEvent(UserEvent::KeyReplaced { idx, gen }) if gen == app.gen => app.refresh(idx),
            Event::UserEvent(UserEvent::Screen { idx, gen, has }) if gen == app.gen => {
                app.states[idx].screen = has;
                app.render();
            }
            Event::UserEvent(UserEvent::Note(title, text)) => notify(&title, &text),
            Event::UserEvent(UserEvent::Update { manual, res }) => app.on_update(manual, res),
            Event::UserEvent(UserEvent::Quit) => {
                app.quit();
                *control_flow = ControlFlow::Exit;
                return;
            }
            _ => {}
        }
        if *control_flow != ControlFlow::Exit {
            *control_flow = ControlFlow::WaitUntil(Instant::now() + TICK);
        }
    });
}
