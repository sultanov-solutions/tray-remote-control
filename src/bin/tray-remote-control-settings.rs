// Окно настроек Tray Remote Control: отдельная программа, которую значок в трее запускает по пункту «Настройки…».
//
// Интерфейс - страница внутри системного браузерного движка (WebView2, WKWebView, WebKitGTK); сама
// страница к файлам не обращается. Загрузку, проверку, сохранение настроек и выбор файла делает эта
// программа по сообщениям от страницы. Код завершения 0 - настройки сохранены (значок перечитает их),
// 1 - окно закрыли без сохранения.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![allow(dead_code)]

#[path = "../lang.rs"]
#[macro_use]
mod lang;
#[path = "../config.rs"]
mod config;
#[path = "../agents.rs"]
mod agents;
#[path = "../files.rs"]
mod files;
#[path = "../mcp.rs"]
mod mcp;
#[path = "../poll.rs"]
mod poll;
#[path = "../update.rs"]
mod update;
#[path = "../kube.rs"]
mod kube;
#[path = "../term.rs"]
mod term;
#[path = "../files_window.rs"]
mod files_window;
#[path = "../screen.rs"]
mod screen;
#[path = "../screen_window.rs"]
mod screen_window;
#[path = "../platform.rs"]
mod platform;
#[path = "../pair.rs"]
mod pair;
#[path = "../pair_payload.rs"]
mod pair_payload;
#[path = "../ssh.rs"]
mod ssh;
#[path = "../favicon.rs"]
mod favicon;
#[path = "../app_icon.rs"]
mod app_icon;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Icon, Theme, WindowBuilder};
use wry::{WebContext, WebViewBuilder};

const PAGE: &str = include_str!("../../ui/settings.html");
const TOKENS_CSS: &str = include_str!("../../ui/tokens.css");
const UI_CSS: &str = include_str!("../../ui/ui.css");
const INTER: &[u8] = include_bytes!("../../ui/vendor/Inter.woff2");

/// Мелочи вида окна (ширина боковой панели, тема) лежат рядом с прочими служебными файлами программы.
fn prefs_file() -> PathBuf {
    ssh::config_path().with_file_name("settings-window.json")
}

fn prefs() -> Value {
    std::fs::read_to_string(prefs_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}))
}

/// Тема окон из настроек окна: "" - как в системе, "light", "dark".
fn theme() -> String {
    prefs()["theme"].as_str().filter(|t| matches!(*t, "light" | "dark")).unwrap_or("").to_string()
}

fn window_theme(theme: &str) -> Option<Theme> {
    match theme {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    }
}

/// Фон окна до загрузки страницы - --bg-window темы окна, чтобы при открытии не мигало.
fn page_background(window: &tao::window::Window) -> (u8, u8, u8, u8) {
    match window.theme() {
        Theme::Light => (0xF6, 0xF7, 0xF9, 255),
        _ => (0x1B, 0x1E, 0x23, 255),
    }
}

/// Страница приходит в окно строкой и файлов рядом не видит: блок ссылок на стили дизайна
/// заменяется самими стилями. В обычном браузере (mock) работают ссылки.
fn with_theme(page: &str) -> String {
    const END: &str = "<!--/THEME-->";
    match (page.find("<!--THEME-->"), page.find(END)) {
        (Some(a), Some(b)) => {
            let ui = UI_CSS.replace(r#"url("vendor/Inter.woff2")"#, &format!("url(data:font/woff2;base64,{})", term::base64(INTER)));
            format!("{}<style>{TOKENS_CSS}\n{ui}</style>{}", &page[..a], &page[b + END.len()..])
        }
        _ => page.to_string(),
    }
}

fn load(file: &Path) -> Value {
    let prefs = prefs();
    match std::fs::read_to_string(file) {
        // TRC_SETTINGS_TEST - проверка без человека: страница загружает настройки и сразу сохраняет их
        Ok(text) => json!({
            "text": config::strip_comments(text.trim_start_matches('\u{feff}')),
            "prefs": prefs,
            "auto": std::env::var("TRC_SETTINGS_TEST").is_ok(),
            "lang": lang::code(),
            "langs": lang::names(),
            "texts": lang::texts(&["page.settings."]),
        }),
        Err(e) => json!({ "error": tr!("settings.the_settings_file_cannot_be", e = e) }),
    }
}

/// Замечания, которые программа выдала бы на такой файл.
fn check(text: &str) -> Value {
    let tmp = std::env::temp_dir().join(format!("trc-check-{}.json", std::process::id()));
    // проверка читает правленый текст, а язык окна остаётся тем, с которым оно открылось
    let was = lang::code();
    let problems = match std::fs::write(&tmp, text) {
        Ok(()) => config::load(&tmp, false).problems,
        Err(e) => vec![tr!("settings.could_not_check_the_settings", e = e)],
    };
    let _ = std::fs::remove_file(&tmp);
    lang::set(was);
    json!({ "problems": problems })
}

/// Записывает настройки; прежний файл остаётся рядом с расширением .bak.
fn save(file: &Path, text: &str) -> Result<(), String> {
    // файл настроек может быть ссылкой (например, из папки с dotfiles): пишем туда, куда она ведёт
    let real = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let file = real.as_path();
    if file.is_file() {
        let mut bak = file.as_os_str().to_owned();
        bak.push(".bak");
        std::fs::copy(file, PathBuf::from(bak)).map_err(|e| e.to_string())?;
    }
    // сначала во временный файл рядом, потом подменой: значок, который следит за файлом, не
    // прочитает его недописанным
    let mut part = file.as_os_str().to_owned();
    part.push(".saving");
    let part = PathBuf::from(part);
    std::fs::write(&part, text).map_err(|e| e.to_string())?;
    std::fs::rename(&part, file).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
}

// ---------------------------------------------------------------- кластеры

/// Прокси через машину, поднятый окном для проверки кластера: (машина и её настройки ssh, прокси).
static SOCKS: std::sync::Mutex<Option<(String, kube::Socks)>> = std::sync::Mutex::new(None);

/// Закрывает прокси окна: перед выходом из программы.
fn stop_socks() {
    if let Ok(mut g) = SOCKS.try_lock() {
        g.take();
    }
}

/// Настройки из несохранённого текста страницы (язык окна не меняется).
fn config_from(text: &str) -> config::Config {
    // разбор меняет язык программы на время: фоновые запросы идут по одному
    static PARSE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = PARSE.lock();
    let was = lang::code();
    let c = config::Config::from_text(text);
    lang::set(was);
    c
}

/// Кластер с именем `id` из настроек и порт прокси, если вход через машину.
fn cluster_from(c: &config::Config, id: &str) -> Result<(config::Cluster, Option<u16>), String> {
    let Some(k) = c.clusters.iter().find(|k| k.id == id).cloned() else {
        let why = c.problems.iter().find(|p| p.contains(&format!("[{id}]"))).cloned().unwrap_or_else(|| lang::t("settings.the_cluster_is_not_described").into());
        return Err(why);
    };
    if k.via.is_empty() {
        return Ok((k, None));
    }
    let m = c.machines.iter().find(|m| m.id == k.via).ok_or_else(|| lang::t("settings.no_machine_to_connect_through").to_string())?;
    // свой файл настроек ssh: машина может быть ещё не сохранена, а файл значка трогать нельзя
    let file = ssh::config_path().with_file_name("ssh_config.settings");
    let text = ssh::build_config(c, &file);
    let key = format!("{}\n{text}", m.alias());
    // файл пишется под тем же замком, что и запуск прокси: два запроса не перепишут его друг другу
    let mut g = SOCKS.lock().map_err(|_| "lock".to_string())?;
    if let Some((k0, s)) = g.as_mut() {
        if *k0 == key && s.alive() {
            return Ok((k, Some(s.port)));
        }
    }
    *g = None;
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&file, &text).map_err(|e| e.to_string())?;
    let s = kube::Socks::start(&file, &m.alias())?;
    let port = s.port;
    *g = Some((key, s));
    Ok((k, Some(port)))
}

/// Ответы страницы о кластерах; выполняются в фоне, окно при этом не замирает.
/// Значок программы для страницы: 16x16 из того же кода, что у значка в трее, картинкой PNG (data:).
fn app_icon_url(src: &str) -> Option<String> {
    let px = app_icon::icon(src).filter(|p| p.len() == 16 * 16 * 4)?;
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, 16, 16);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().ok()?.write_image_data(&px).ok()?;
    }
    Some(format!("data:image/png;base64,{}", term::base64(&out)))
}

/// Долгие ответы странице (кластер, машина, значок программы) - в своём потоке.
fn kube_reply(cmd: &str, args: &Value) -> Value {
    let s = |k: &str| args[k].as_str().unwrap_or("").to_string();
    match cmd {
        // недоступный сетевой путь может держать оболочку Windows долго: страница ждёт без значка
        "app_icon" => app_icon_url(&s("src")).map(|u| json!({ "url": u })).unwrap_or_else(|| json!({})),
        "kube_contexts" => match kube::contexts(&s("kubeconfig")) {
            Ok((list, current)) => json!({ "contexts": list, "current": current }),
            Err(e) => json!({ "error": e }),
        },
        "kube_scan" => {
            let c = config_from(&s("text"));
            let (k, port) = match cluster_from(&c, &s("id")) {
                Ok(x) => x,
                Err(e) => return json!({ "error": e }),
            };
            let out = kube::run(&k, port, &["get".into(), "namespaces".into(), "-o".into(), "name".into(), "--request-timeout=20s".into()], std::time::Duration::from_secs(30));
            if out.code == 0 {
                return json!({ "namespaces": kube::parse_namespaces(&out.out) });
            }
            let raw = if out.err.is_empty() { out.out } else { out.err };
            if !raw.to_lowercase().contains("forbidden") {
                return json!({ "error": kube::explain(&raw) });
            }
            // список пространств имён запрещён - связь всё равно есть; проверяем на выбранных
            let first = k.only.as_ref().and_then(|l| l.first()).map(|(n, _)| n.clone());
            if let Some(ns) = first {
                let probe = kube::run(&k, port, &["get".into(), "pods".into(), "-n".into(), ns.clone(), "-o".into(), "name".into(), "--request-timeout=20s".into()], std::time::Duration::from_secs(30));
                if probe.code != 0 {
                    return json!({ "error": kube::explain(if probe.err.is_empty() { &probe.out } else { &probe.err }) });
                }
            }
            json!({ "namespaces": [], "denied": lang::t("settings.the_token_may_not_list") })
        }
        "kube_suggest" => {
            let ns = s("ns");
            if !kube::label_ok(&ns) {
                return json!({ "error": lang::t("settings.invalid_namespace") });
            }
            let c = config_from(&s("text"));
            let (k, port) = match cluster_from(&c, &s("id")) {
                Ok(x) => x,
                Err(e) => return json!({ "error": e }),
            };
            let out = kube::run(&k, port, &["get".into(), "pods".into(), "-n".into(), ns, "-o".into(), kube::POD_FIELDS.into(), "--request-timeout=20s".into()], std::time::Duration::from_secs(30));
            if out.code != 0 {
                return json!({ "error": kube::explain(if out.err.is_empty() { &out.out } else { &out.err }) });
            }
            match kube::parse_compact(&out.out) {
                Ok(pods) => json!({ "suggest": kube::suggestions(&pods), "pods": pods.iter().map(|p| p.name.clone()).collect::<Vec<_>>() }),
                Err(e) => json!({ "error": e }),
            }
        }
        "ifaces" => {
            let c = config_from(&s("text"));
            let Some(m) = c.machines.iter().find(|m| m.id == s("machine")) else { return json!({ "error": lang::t("settings.the_machine_is_not_described") }) };
            let script = poll::lists_script();
            let out = if m.local {
                if cfg!(windows) {
                    return json!({ "error": lang::t("settings.services_on_this_computer_are") });
                }
                ssh::run_program(Path::new("sh"), &["-c".into(), format!("export LC_ALL=C; {script}")], std::time::Duration::from_secs(20))
            } else {
                // свой файл настроек ssh, под тем же замком, что и в cluster_from
                let file = ssh::config_path().with_file_name("ssh_config.settings");
                let _g = SOCKS.lock();
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Err(e) = std::fs::write(&file, ssh::build_config(&c, &file)) {
                    return json!({ "error": e.to_string() });
                }
                let Some(args) = ssh::script_args(&file, m, &script) else { return json!({}) };
                ssh::run_program(&ssh::exe(), &args, std::time::Duration::from_secs(20))
            };
            if out.code != 0 || !out.out.contains("@@end") {
                return json!({ "error": ssh::explain(if out.err.is_empty() { &out.out } else { &out.err }) });
            }
            let pairs = |v: Vec<(String, String)>| v.into_iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>();
            json!({ "ifaces": pairs(poll::ifaces(&out.out)), "units": pairs(poll::service_units(&out.out)) })
        }
        _ => json!({}),
    }
}

/// Проверка кластера без окна и только на чтение: kubectl, контексты, вход через машину, список
/// пространств имён, поды с фильтрами, подсказки, хвост журнала одного пода. Отчёт - в `report`.
fn kube_check(cfg_file: &str, id: &str, report: &str) -> i32 {
    let mut log = Vec::new();
    let mut ok = true;
    let mut step = |name: &str, r: Result<String, String>| {
        let good = r.is_ok();
        log.push(format!("{name}: {}", match &r { Ok(t) => format!("ок - {t}"), Err(e) => format!("ОШИБКА - {e}") }));
        ok &= good;
        good
    };
    let text = std::fs::read_to_string(cfg_file).unwrap_or_default();
    let c = config_from(&config::strip_comments(text.trim_start_matches('\u{feff}')));
    let version = kube::run(&config::Cluster::default(), None, &["version".into(), "--client".into()], std::time::Duration::from_secs(15));
    step("встроенный kubectl", if version.code == 0 { Ok(ssh::first_line(&version.out)) } else { Err(kube::explain(&version.err)) });
    let found = cluster_from(&c, id);
    let Ok((k, port)) = found else {
        step("кластер и вход", Err(found.err().unwrap_or_default()));
        let _ = std::fs::write(report, log.join("\n") + "\n");
        return 2;
    };
    step("кластер и вход", Ok(match port { Some(p) => format!("через {} (прокси на порту {p})", k.via), None => "напрямую".into() }));
    step("контексты kubeconfig", kube::contexts(&k.kubeconfig).map(|(l, cur)| format!("{} шт., текущий задан: {}", l.len(), !cur.is_empty())));
    let bad = config::Cluster { context: "trc-no-such-context".into(), ..k.clone() };
    let out = kube::run(&bad, port, &["get".into(), "pods".into(), "-n".into(), "default".into(), "-o".into(), "name".into()], std::time::Duration::from_secs(20));
    step("чужой контекст - понятная ошибка", if out.code != 0 && kube::explain(&out.err) == lang::t("settings.there_is_no_such_context") { Ok(kube::explain(&out.err)) } else { Err(format!("код {}: {}", out.code, ssh::first_line(&out.err))) });
    let ns = kube::run(&k, port, &["get".into(), "namespaces".into(), "-o".into(), "name".into(), "--request-timeout=20s".into()], std::time::Duration::from_secs(30));
    step("список пространств имён", Ok(if ns.code == 0 { format!("{} шт.", kube::parse_namespaces(&ns.out).len()) } else { format!("нет ({})", kube::explain(&ns.err)) }));
    let polled = kube::poll(&k, port);
    let pods = polled.as_ref().map(|a| a.pods.clone()).unwrap_or_default();
    step("поды с фильтрами", polled.as_ref().map(|a| format!("{} шт., предупреждений {}", a.pods.len(), a.warnings.len())).map_err(|e| e.clone()));
    // краткий ответ по шаблону должен давать то же, что полный JSON
    let full = kube::run(&k, port, &["get".into(), "pods".into(), "--all-namespaces".into(), "-o".into(), "json".into(), "--request-timeout=20s".into()], std::time::Duration::from_secs(30));
    let short = kube::run(&k, port, &["get".into(), "pods".into(), "--all-namespaces".into(), "-o".into(), kube::POD_FIELDS.into(), "--request-timeout=20s".into()], std::time::Duration::from_secs(30));
    if full.code == 0 && short.code == 0 {
        let (a, b) = (kube::parse_pods(&full.out), kube::parse_compact(&short.out));
        step("краткий ответ равен полному", match (a, b) { (Ok(a), Ok(b)) if a == b => Ok(format!("{} подов, {} байт вместо {}", a.len(), short.out.len(), full.out.len())), (Ok(a), Ok(b)) => Err(format!("различаются: {} и {} подов, первое отличие: {:?}", a.len(), b.len(), a.iter().zip(&b).find(|(x, y)| x != y))), (a, b) => Err(format!("{:?} / {:?}", a.err(), b.err())) });
    }
    step("все поды проходят фильтры", if pods.iter().all(|p| kube::wanted(&k, p)) { Ok("да".into()) } else { Err("лишние поды в ответе".into()) });
    step("подсказки фильтров", Ok(kube::suggestions(&pods).join(" ")));
    let mut states: Vec<String> = pods.iter().map(|p| p.status.clone()).collect();
    states.sort();
    states.dedup();
    step("состояния подов", Ok(states.join(", ")));
    if let Some(p) = pods.iter().find(|p| p.status == "Running" && !p.containers.is_empty()) {
        let out = kube::run(&k, port, &["logs".into(), "--tail=3".into(), "-n".into(), p.ns.clone(), p.name.clone(), "-c".into(), p.containers[0].clone(), "--request-timeout=20s".into()], std::time::Duration::from_secs(30));
        step("хвост журнала пода", if out.code == 0 { Ok(format!("строк {}", out.out.lines().count())) } else { Err(kube::explain(&out.err)) });
    }
    stop_socks();
    let _ = std::fs::write(report, log.join("\n") + "\n");
    if ok {
        0
    } else {
        2
    }
}

/// Окно файлов контейнера пода. Кластер берётся из настроек значка по имени; имена
/// пространства имён, пода и контейнера пришли из меню значка и проверяются заново.
fn pod_window(cfg_file: &str, cluster: &str, ns: &str, pod: &str, container: &str) -> i32 {
    let c = config::load(Path::new(cfg_file), false);
    let Some(k) = c.clusters.iter().find(|k| k.id == cluster).cloned() else { return 1 };
    if !kube::label_ok(ns) || !kube::name_ok(pod) || !kube::label_ok(container) {
        return 1;
    }
    let socks = c.machines.iter().find(|m| m.id == k.via && !m.local).map(|m| (std::sync::Arc::new(std::sync::Mutex::new(None)), m.alias()));
    // папка копий открытых файлов - своя у каждого контейнера каждого пода: иначе файл, открытый в
    // одном поде, мог бы уйти в другой; «недавние» папки общие у подов одного контейнера (реплики,
    // новые поды после выката)
    let alias = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&k.id, ns, pod, container).hash(&mut h);
        format!("kube-{:016x}", h.finish())
    };
    let recent = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&k.id, ns, container).hash(&mut h);
        format!("kube-{:016x}", h.finish())
    };
    let target = files::PodTarget { cluster: k, ns: ns.into(), pod: pod.into(), container: container.into(), socks };
    let remote = files::Remote { ssh_cfg: ssh::config_path(), alias, pod: Some(target) };
    files_window::run_remote(remote, pod, "~", cfg_file, &recent);
    0
}

fn pick(args: &Value) -> Value {
    let mut dlg = rfd::FileDialog::new();
    if args["exe"].as_bool() == Some(true) && cfg!(windows) {
        dlg = dlg.add_filter(lang::t("settings.programs"), &["exe", "lnk"]);
    }
    if args["images"].as_bool() == Some(true) {
        dlg = dlg.add_filter(lang::t("settings.pictures"), &["ico", "png", "svg", "exe", "dll", "icl", "cpl", "lnk", "icns"]);
    }
    let current = PathBuf::from(args["current"].as_str().unwrap_or(""));
    if let Some(dir) = current.parent().filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    } else if args["keys"].as_bool() == Some(true) {
        let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
        dlg = dlg.set_directory(PathBuf::from(home).join(".ssh"));
    }
    let path = dlg.pick_file().map(|p| p.display().to_string().replace('\\', "/")).unwrap_or_default();
    json!({ "path": path })
}

/// Проверка работы с файлами машины без окна: в папке `dir` создаёт пробную папку, отправляет в неё
/// файл, читает список, скачивает, переименовывает, удаляет всё за собой и пишет отчёт в `report`.
fn files_check(ssh_cfg: &str, alias: &str, dir: &str, report: &str) -> i32 {
    let r = files::Remote { ssh_cfg: PathBuf::from(ssh_cfg), alias: alias.to_string(), pod: None };
    let test = format!("trc check {}", std::process::id());
    let inside = files::join(dir, &test);
    let local = std::env::temp_dir().join(format!("trc-check-{}.txt", std::process::id()));
    let back = local.with_extension("back");
    let body = "проверка: кавычки \" ' и знак $HOME\n".repeat(2000);
    let mut log = Vec::new();
    let mut step = |name: &str, result: Result<String, String>| {
        let ok = result.is_ok();
        log.push(format!("{name}: {}", result.unwrap_or_else(|e| format!("ОШИБКА - {e}"))));
        ok
    };
    let mut ok = std::fs::write(&local, &body).is_ok();
    ok &= step("список папки", files::list(&r, dir).map(|(p, e)| format!("{p}, записей {}", e.len())));
    ok &= step("места: только существующие", files::existing(&r, &["/etc", "/nonexistent-trc-place", "/tmp"]).and_then(|f| if f == ["/etc", "/tmp"] { Ok(f.join(" ")) } else { Err(format!("получено {f:?}")) }));
    ok &= step("отсутствующая папка - понятная ошибка", match files::list(&r, "/nonexistent-trc-place") {
        Err(e) if !e.contains("sh:") => Ok(e),
        Err(e) => Err(format!("сырой текст: {e}")),
        Ok(_) => Err("папка открылась".into()),
    });
    ok &= step("новая папка", files::mkdir(&r, dir, &test).map(|_| test.clone()));
    ok &= step("отправка файла", files::upload(&r, &local, &files::join(&inside, "a 'b' $c.txt")).map(|_| format!("{} байт", body.len())));
    ok &= step("переименование", files::rename(&r, &inside, "a 'b' $c.txt", "готово.txt").map(|_| "готово.txt".into()));
    ok &= step("занятое имя отвергнуто", match files::mkdir(&r, &inside, "готово.txt") {
        Err(e) => Ok(e),
        Ok(()) => Err("папка создалась поверх файла".into()),
    });
    ok &= step("список пробной папки", files::list(&r, &inside).and_then(|(_, e)| if e.len() == 1 && e[0].name == "готово.txt" && e[0].size == body.len() as u64 { Ok(format!("{} - {} байт", e[0].name, e[0].size)) } else { Err(format!("ожидался один файл, записей {}", e.len())) }));
    ok &= step("скачивание", files::download(&r, &files::join(&inside, "готово.txt"), &back).and_then(|_| if std::fs::read_to_string(&back).map(|t| t == body).unwrap_or(false) { Ok("содержимое совпало".into()) } else { Err("содержимое отличается".into()) }));
    ok &= step("непустая папка не удаляется", match files::delete(&r, dir, &test, false) {
        Err(e) => Ok(e),
        Ok(()) => Err("папка с файлом удалилась".into()),
    });
    ok &= step("удаление файла", files::delete(&r, &inside, "готово.txt", false).map(|_| "удалён".into()));
    // индикатор: счётчик видит всё, что прошло туда и обратно
    let big = std::env::temp_dir().join(format!("trc-big-{}.bin", std::process::id()));
    let data: Vec<u8> = (0..(8u32 << 20)).map(|i| (i % 251) as u8).collect();
    let progress = std::sync::Arc::new(files::Progress::new());
    files::track(Some(progress.clone()));
    let count = |p: &files::Progress| (p.done.load(std::sync::atomic::Ordering::Relaxed), p.total.load(std::sync::atomic::Ordering::Relaxed));
    ok &= step("ход отправки", std::fs::write(&big, &data).map_err(|e| e.to_string()).and_then(|_| { progress.reset(); files::expect(data.len() as u64); files::upload(&r, &big, &files::join(&inside, "big.bin")) }).and_then(|_| match count(&progress) { (d, t) if d == t && t == data.len() as u64 => Ok(format!("{d} из {t} байт")), (d, t) => Err(format!("счётчик {d} из {t}")) }));
    ok &= step("ход скачивания", { progress.reset(); files::expect(data.len() as u64); files::download(&r, &files::join(&inside, "big.bin"), &big) }.and_then(|_| match count(&progress) { (d, t) if d == t && std::fs::read(&big).map(|b| b == data).unwrap_or(false) => Ok(format!("{d} из {t} байт, совпало")), (d, t) => Err(format!("счётчик {d} из {t}")) }));
    files::track(None);
    let _ = std::fs::remove_file(&big);
    ok &= step("удаление большого файла", files::delete(&r, &inside, "big.bin", false).map(|_| "удалён".into()));
    // папки целиком: дерево с вложенными папками и странными именами туда и обратно
    let tree = std::env::temp_dir().join(format!("trc-tree-{}", std::process::id()));
    let made = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(tree.join("папка $x").join("глубже"))?;
        std::fs::create_dir_all(tree.join("пустая"))?;
        std::fs::write(tree.join("a 'b'.txt"), &body)?;
        std::fs::write(tree.join("папка $x").join("глубже").join("-n.txt"), "минус в начале имени")?;
        Ok(())
    })();
    let tree_name = tree.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    ok &= step("подготовка дерева", made.map(|_| tree_name.clone()).map_err(|e| e.to_string()));
    ok &= step("отправка папки", files::upload_tree(&r, &tree, &inside).map(|t| format!("файлов {}, байт {}", t.files, t.bytes)));
    ok &= step("размер папки", files::measure(&r, &inside, &tree_name).and_then(|(n, kb)| if n == 6 { Ok(format!("элементов {n}, {kb} КБ")) } else { Err(format!("ожидалось 6 элементов, на машине {n}")) }));
    let down = std::env::temp_dir().join(format!("trc-down-{}", std::process::id()));
    ok &= step("скачивание папки", files::download_tree(&r, &inside, &tree_name, &down, false).and_then(|(p, t)| {
        let same = std::fs::read_to_string(p.join("a 'b'.txt")).map(|x| x == body).unwrap_or(false)
            && std::fs::read_to_string(p.join("папка $x").join("глубже").join("-n.txt")).map(|x| x == "минус в начале имени").unwrap_or(false)
            && p.join("пустая").is_dir();
        if same && t.files == 2 && t.warning.is_empty() { Ok(format!("файлов {}, всё совпало", t.files)) } else { Err(format!("не совпало: {t:?}")) }
    }));
    ok &= step("повторное скачивание рядом", files::download_tree(&r, &inside, &tree_name, &down, false).and_then(|(p, _)| if p.file_name().map(|n| n.to_string_lossy().ends_with("(2)")).unwrap_or(false) { Ok("новое имя, прежняя копия цела".into()) } else { Err(format!("ожидалось имя с (2): {}", p.display())) }));
    ok &= step("папка в корне не удаляется целиком", match files::delete(&r, "/", "tmp", true) {
        Err(e) => Ok(e),
        Ok(()) => Err("удалилось".into()),
    });
    ok &= step("удаление папки со всем содержимым", files::delete(&r, dir, &test, true).map(|_| "удалена".into()));
    let _ = std::fs::remove_dir_all(&tree);
    let _ = std::fs::remove_dir_all(&down);
    // если рядом подготовлена папка trc-links (папка real с жёсткой ссылкой и ссылка link на неё) - проверить и её
    let links = files::join(dir, "trc-links");
    if files::list(&r, &links).is_ok() {
        for name in ["link", "real"] {
            ok &= step(&format!("скачивание {name}"), files::download_tree(&r, &links, name, &down, false).and_then(|(p, t)| {
                let same = std::fs::read_to_string(p.join("f.txt")).ok() == Some("hi\n".into()) && std::fs::read_to_string(p.join("hard.txt")).ok() == Some("hi\n".into());
                if same && t.warning.is_empty() { Ok(format!("файлов {}", t.files)) } else { Err(format!("не совпало: {t:?}")) }
            }));
        }
        let _ = std::fs::remove_dir_all(&down);
    }
    ok &= step("после уборки", files::list(&r, dir).and_then(|(_, e)| if e.iter().any(|x| x.name == test) { Err("пробная папка осталась".into()) } else { Ok("чисто".into()) }));
    let _ = std::fs::remove_file(&local);
    let _ = std::fs::remove_file(&back);
    let _ = std::fs::write(report, log.join("\n") + "\n");
    if ok {
        0
    } else {
        2
    }
}

/// Проверка консоли без окна: сессия оболочки на машине, метки папки и конца команды, ввод, Ctrl+C.
fn term_check(ssh_cfg: &str, alias: &str, report: &str) -> i32 {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    let out = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut log = Vec::new();
    let remote = files::Remote { ssh_cfg: PathBuf::from(ssh_cfg), alias: alias.to_string(), pod: None };
    let mut t = match term::Term::start(&remote, "/tmp", &term::new_token(), 100, 30, || {}) {
        Ok(t) => t,
        Err(e) => {
            let _ = std::fs::write(report, format!("ОШИБКА запуска: {e}"));
            return 1;
        }
    };
    let text = |o: &Arc<Mutex<Vec<u8>>>| String::from_utf8_lossy(&o.lock().unwrap()).into_owned();
    // ждать, пока после отметки `from` в выводе появится `needle`; на запрос положения курсора отвечать, как терминал
    let mut answered = 0usize;
    let mut wait = |t: &mut term::Term, from: usize, needle: &str, secs: u64| -> Option<String> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(secs) {
            loop {
                let (c, _) = t.take();
                if c.is_empty() {
                    break;
                }
                out.lock().unwrap().extend_from_slice(&c);
            }
            let all = text(&out);
            let asks = all.matches("\x1b[6n").count();
            while answered < asks {
                t.input(b"\x1b[1;1R");
                answered += 1;
            }
            if let Some(rest) = all.get(from..) {
                if rest.contains(needle) {
                    return Some(rest.to_string());
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    };
    let len = |o: &Arc<Mutex<Vec<u8>>>| String::from_utf8_lossy(&o.lock().unwrap()).len();
    let mut ok = true;
    let mut step = |name: &str, good: bool, note: String| {
        ok &= good;
        log.push(format!("{name}: {} {note}", if good { "ок" } else { "ОШИБКА" }));
    };

    let r = wait(&mut t, 0, "\x1b]133;D;", 25);
    step("приглашение с меткой", r.is_some(), String::new());
    let cwd = r.as_deref().and_then(|x| x.split("\x1b]7;file://").nth(1)).map(|x| x.split('\x07').next().unwrap_or("").to_string()).unwrap_or_default();
    step("папка при входе", cwd.ends_with("/tmp"), cwd.clone());

    let m = len(&out);
    t.input(b"cd /etc\r");
    step("cd меняет метку папки", wait(&mut t, m, "file://localhost/etc\x07", 10).is_some(), String::new());

    let m = len(&out);
    t.input(b"printf 'TRC-%s\\n' \"$((6*7))\"\r");
    let r = wait(&mut t, m, "\x1b]133;D;0", 10);
    step("команда и код 0", r.as_deref().map(|x| x.contains("TRC-42")).unwrap_or(false), String::new());

    let m = len(&out);
    t.input(b"false\r");
    step("код ошибки", wait(&mut t, m, "\x1b]133;D;1", 10).is_some(), String::new());

    let m = len(&out);
    t.input(b"read x; echo got:$x\r");
    std::thread::sleep(Duration::from_millis(700));
    t.input(b"hello\r");
    step("ввод в работающую команду", wait(&mut t, m, "got:hello", 10).is_some(), String::new());

    let m = len(&out);
    t.input(b"sleep 30\r");
    std::thread::sleep(Duration::from_millis(1200));
    t.input(b"\x03");
    step("Ctrl+C прерывает", wait(&mut t, m, "\x1b]133;D;130", 8).is_some(), String::new());

    let m = len(&out);
    t.input(b"echo TRC-SH=$(basename \"$SHELL\"); type ll >/dev/null 2>&1 && echo TRC-HAS=ll\r");
    let r = wait(&mut t, m, "\x1b]133;D;", 10).unwrap_or_default();
    let shell = r.split("TRC-SH=").nth(2).or_else(|| r.split("TRC-SH=").nth(1)).map(|x| x.split(['\r', '\n']).next().unwrap_or("").to_string()).unwrap_or_default();
    let ll = if r.matches("TRC-HAS=ll").count() > 1 { ", псевдоним ll из начальных файлов есть" } else { ", псевдонима ll нет" };
    step("оболочка пользователя", !shell.is_empty(), format!("{shell}{ll}"));

    t.resize(120, 40);
    std::thread::sleep(Duration::from_millis(500));
    let m = len(&out);
    t.input(b"stty size\r");
    step("новый размер окна", wait(&mut t, m, "40 120", 10).is_some(), String::new());

    let m = len(&out);
    t.input(b"n=0; for f in /tmp/tmp.* /tmp/trc-rc.*; do [ -f \"$f\" ] && grep -q __trc_done \"$f\" 2>/dev/null && n=$((n+1)); done; echo TRC-LEFT=$n.\r");
    step("временный файл начального чтения убран", wait(&mut t, m, "TRC-LEFT=0.", 10).is_some(), String::new());

    t.input(b"exit\r");
    std::thread::sleep(Duration::from_millis(1500));
    let _ = std::fs::write(report, log.join("\n") + "\n");
    std::process::exit(if ok { 0 } else { 2 });
}

const PAIR_PAGE: &str = include_str!("../../ui/pair.html");

/// Самое длинное, что помещается в один QR-код уровня L в байтовом режиме, с запасом.
const QR_MAX: usize = 2900;

/// Новый код, настройки и ключи хостов, зашифрованные им: ответ странице. Ничего не хранится, кроме
/// текста QR (для «Сохранить в файл»).
fn pair_make(file: &Path, qr: &mut String) -> Value {
    qr.clear();
    let plain = match pair_payload::pair_payload(file) {
        Ok(p) => p,
        Err(e) => return json!({ "error": e }),
    };
    let info: Value = serde_json::from_str(&plain).unwrap_or(json!({}));
    let hosts = info["hosts"].as_object().map(|h| h.len()).unwrap_or(0);
    let keys: usize = info["hosts"].as_object().map(|h| h.values().map(|v| v.as_array().map(|a| a.len()).unwrap_or(0)).sum()).unwrap_or(0);
    let machines = config::load(file, false).machines.iter().filter(|m| !m.local).count();
    let code = pair::new_code();
    let text = match pair::seal(plain.as_bytes(), &code) {
        Ok(t) => t,
        Err(e) => return json!({ "error": e }),
    };
    *qr = text;
    let mut out = json!({ "code": code, "machines": machines, "hosts": hosts, "keys": keys });
    if qr.len() > QR_MAX {
        out["toolong"] = json!(true);
    } else if let Ok(q) = qrcode::QrCode::with_error_correction_level(qr.as_bytes(), qrcode::EcLevel::L) {
        out["size"] = json!(q.width());
        out["modules"] = json!(q.to_colors().iter().map(|c| if *c == qrcode::Color::Dark { '1' } else { '0' }).collect::<String>());
    } else {
        out["toolong"] = json!(true);
    }
    out
}

/// Окно «Подключить устройство»: QR с зашифрованными настройками и код. Закрытие забывает всё.
fn pair_window(file: &str) {
    let file = PathBuf::from(file);
    config::load(&file, false); // язык окна - из настроек
    let event_loop = EventLoopBuilder::<String>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title(lang::t("settings.tray_remote_control_phone"))
        .with_inner_size(LogicalSize::new(640.0, 860.0))
        .with_min_inner_size(LogicalSize::new(420.0, 560.0))
        .with_theme(window_theme(&theme()))
        .with_window_icon(Icon::from_rgba(include_bytes!("../../assets/icon-64.rgba").to_vec(), 64, 64).ok())
        .build(&event_loop)
        .expect("окно");
    let mut context = WebContext::new(Some(ssh::config_path().with_file_name("webview-pair")));
    let proxy = event_loop.create_proxy();
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(with_theme(PAIR_PAGE))
        .with_background_color(page_background(&window))
        .with_devtools(false)
        .with_ipc_handler(move |request| {
            let _ = proxy.send_event(request.body().clone());
        });
    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
    let webview = builder.build(&window).expect("страница");
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("окно")).expect("страница")
    };
    let mut qr = String::new();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => std::process::exit(0),
            Event::UserEvent(body) => {
                let Ok(msg) = serde_json::from_str::<Value>(&body) else { return };
                let id = msg["id"].as_u64().unwrap_or(0);
                let reply = match msg["cmd"].as_str().unwrap_or("") {
                    "init" => json!({ "lang": lang::code(), "texts": lang::texts(&["page.pair."]), "theme": theme() }),
                    "new" => {
                        let mut r = pair_make(&file, &mut qr);
                        r["lang"] = json!(lang::code());
                        r["texts"] = lang::texts(&["page.pair."]);
                        r
                    }
                    "save" if !qr.is_empty() => {
                        let path = rfd::FileDialog::new().set_title(lang::t("settings.save_to_file")).set_file_name("trc-settings.trcpair").save_file();
                        match path.map(|p| std::fs::write(p, qr.as_bytes())) {
                            Some(Err(e)) => json!({ "error": e.to_string() }),
                            Some(Ok(())) => json!({ "saved": true }),
                            None => json!({}),
                        }
                    }
                    "close" => std::process::exit(0),
                    _ => json!({}),
                };
                let _ = webview.evaluate_script(&format!("window.__reply({id}, {reply})"));
            }
            _ => {}
        }
    });
}

fn main() {
    platform::extend_path(); // MCP и окно файлов тоже зовут docker
    lang::load_dir(&platform::lang_dir());
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 5 && args[1] == "--term-check" {
        std::process::exit(term_check(&args[2], &args[3], &args[4]));
    }
    // значок сайта: порт прокси, адрес страницы, файл результата
    if args.len() == 5 && args[1] == "--favicon" {
        std::process::exit(favicon::run(&args[2], &args[3], &args[4]));
    }
    // значок программы из «Быстрых ссылок»: источник (программа или картинка), файл результата
    if args.len() == 4 && args[1] == "--app-icon" {
        std::process::exit(app_icon::run(&args[2], &args[3]));
    }
    if args.len() == 3 && args[1] == "--pair" {
        return pair_window(&args[2]);
    }
    if args.len() == 7 && args[1] == "--files" {
        return files_window::run(&args[2], &args[3], &args[4], &args[5], &args[6]);
    }
    // экран машины: файл настроек ssh, запись машины, название, файл настроек
    if args.len() == 6 && args[1] == "--screen" {
        return screen_window::run(&args[2], &args[3], &args[4], &args[5]);
    }
    // сервер MCP для агентов: настройки - те же, что у значка (или из указанного файла)
    if (args.len() == 2 || args.len() == 3) && args[1] == "--mcp" {
        let file = args.get(2).map(PathBuf::from).unwrap_or_else(platform::config_file);
        std::process::exit(mcp::run(&file.display().to_string()));
    }
    // процесс обновления: запускается значком из временной копии этой программы
    if args.len() == 7 && args[1] == "--update" {
        std::process::exit(update::run(&args[2], &args[3], &args[4], &args[5], &args[6]));
    }
    if args.len() == 7 && args[1] == "--pod" {
        std::process::exit(pod_window(&args[2], &args[3], &args[4], &args[5], &args[6]));
    }
    if args.len() == 5 && args[1] == "--kube-check" {
        std::process::exit(kube_check(&args[2], &args[3], &args[4]));
    }
    if args.len() == 6 && args[1] == "--files-check" {
        std::process::exit(files_check(&args[2], &args[3], &args[4], &args[5]));
    }
    let file = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(platform::config_file);
    config::load(&file, true); // создаст файл с образцом, если его нет

    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<String>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        // окно настроек - обычное окно, хотя лежит в той же программе .app, что и значок без Dock
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Regular);
    }
    let window = WindowBuilder::new()
        .with_title(lang::t("settings.tray_remote_control_settings"))
        .with_inner_size(LogicalSize::new(1040.0, 700.0))
        .with_min_inner_size(LogicalSize::new(700.0, 460.0))
        .with_theme(window_theme(&theme()))
        .with_window_icon(Icon::from_rgba(include_bytes!("../../assets/icon-64.rgba").to_vec(), 64, 64).ok())
        .build(&event_loop)
        .expect("окно");

    // данные движка (кэш) - в служебной папке программы, а не рядом с исполняемым файлом
    let mut context = WebContext::new(Some(ssh::config_path().with_file_name("webview")));
    let proxy = event_loop.create_proxy();
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(with_theme(PAGE))
        .with_background_color(page_background(&window))
        .with_devtools(false)
        .with_ipc_handler(move |request| {
            let _ = proxy.send_event(request.body().clone());
        });
    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
    let webview = builder.build(&window).expect("страница настроек");
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("окно")).expect("страница настроек")
    };

    let mut last_close: Option<std::time::Instant> = None;
    let reply_proxy = event_loop.create_proxy();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            // крестик окна: страница спросит про несохранённое; не ответила - просто закрываемся
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                // второй щелчок по крестику подряд закрывает окно в любом случае
                if last_close.map(|t: std::time::Instant| t.elapsed() < std::time::Duration::from_secs(2)).unwrap_or(false) {
                    stop_socks();
                    std::process::exit(0);
                }
                last_close = Some(std::time::Instant::now());
                if webview.evaluate_script("window.__closeRequested ? window.__closeRequested() : window.ipc.postMessage(JSON.stringify({ id: 0, cmd: 'close' }))").is_err() {
                    stop_socks();
                    std::process::exit(0);
                }
            }
            // сообщение от страницы: { id, cmd, args } → ответ уходит обратно в страницу
            Event::UserEvent(body) => {
                // готовый ответ фоновой работы: "\0номер\0ответ"
                if let Some(rest) = body.strip_prefix('\0') {
                    if let Some((id, reply)) = rest.split_once('\0') {
                        let _ = webview.evaluate_script(&format!("window.__reply({id}, {reply})"));
                    }
                    return;
                }
                let Ok(msg) = serde_json::from_str::<Value>(&body) else { return };
                let args = &msg["args"];
                let id = msg["id"].as_u64().unwrap_or(0);
                if let Some(cmd) = msg["cmd"].as_str().filter(|c| c.starts_with("kube_") || *c == "ifaces" || *c == "app_icon") {
                    let (cmd, args, proxy) = (cmd.to_string(), args.clone(), reply_proxy.clone());
                    std::thread::spawn(move || {
                        let reply = kube_reply(&cmd, &args);
                        let _ = proxy.send_event(format!("\0{id}\0{reply}"));
                    });
                    return;
                }
                let reply = match msg["cmd"].as_str().unwrap_or("") {
                    "load" => load(&file),
                    "check" => check(args["text"].as_str().unwrap_or("")),
                    "pick" => pick(args),
                    // общий выключатель доступа агентов: не в настройках, а отдельным файлом
                    "mcp_get" => json!({ "enabled": agents::enabled_for(&file) }),
                    "mcp_set" => match agents::set_enabled(args["on"].as_bool() == Some(true), &file) {
                        Ok(()) => json!({ "enabled": agents::enabled_for(&file) }),
                        Err(e) => json!({ "error": e.to_string() }),
                    },
                    // «Телефон» в полосе разделов: то же окно переноса, что открывает меню значка
                    "pair" => match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg("--pair").arg(&file).spawn()) {
                        Ok(_) => json!({}),
                        Err(e) => json!({ "error": e.to_string() }),
                    },
                    "pref" => {
                        if let Some(dir) = prefs_file().parent() {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        let _ = std::fs::write(prefs_file(), args.to_string());
                        // рамка окна следует теме сразу, а не со следующего открытия
                        window.set_theme(window_theme(args["theme"].as_str().unwrap_or("")));
                        json!({})
                    }
                    // окно остаётся открытым; значок, открывший окно, узнаёт о сохранении из его вывода
                    // и перечитывает файл сразу (иначе заметил бы изменение сам за несколько секунд)
                    "save" => match save(&file, args["text"].as_str().unwrap_or("")) {
                        Ok(()) => {
                            use std::io::Write;
                            let mut out = std::io::stdout();
                            let _ = writeln!(out, "saved").and_then(|_| out.flush());
                            json!({ "saved": true })
                        }
                        Err(e) => json!({ "error": e }),
                    },
                    "close" => {
                        stop_socks();
                        std::process::exit(0)
                    }
                    _ => json!({}),
                };
                let _ = webview.evaluate_script(&format!("window.__reply({id}, {reply})"));
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_get_the_design_styles_inline() {
        for page in [PAGE, PAIR_PAGE, files_window::PAGE, screen_window::PAGE] {
            let html = with_theme(page);
            assert!(html.contains("--bg-window") && html.contains(".savebar"), "стили не встроены");
            assert!(!html.contains("<!--THEME-->") && !html.contains("href=\"tokens.css\""), "остались ссылки на файлы");
            assert!(html.contains("url(data:font/woff2;base64,d09GMg") && !html.contains("vendor/Inter.woff2"), "шрифт не встроен");
        }
    }
}
