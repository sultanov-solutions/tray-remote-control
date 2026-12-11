// Окно-проводник: папка удалённой машины. Запускается значком как
//     tray-remote-control-settings --files <файл настроек ssh> <запись машины> <название> <путь> <файл настроек>
//
// Страница (ui/files.html) только показывает; всё, что касается машины и файлов этого компьютера,
// делает эта программа. Долгие действия (список, скачивание, отправка) идут в фоне, чтобы окно
// не замирало; окна выбора файлов открываются из главного потока, как того требуют системы.

use crate::files::{self, Remote};
use crate::{config, platform, ssh, term};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, Theme, WindowBuilder};
use wry::{WebContext, WebViewBuilder};

const PAGE: &str = include_str!("../ui/files.html");
// терминал на странице: xterm.js и подгонка размера (MIT), встраиваются в страницу целиком
const XTERM_JS: &str = include_str!("../ui/vendor/xterm.js");
const XTERM_CSS: &str = include_str!("../ui/vendor/xterm.css");
const XTERM_FIT: &str = include_str!("../ui/vendor/addon-fit.js");

/// Файл, открытый на этом компьютере: где лежит копия и какой она была сразу после скачивания.
struct Opened {
    local: PathBuf,
    seen: Option<SystemTime>,
}

type OpenedMap = Arc<Mutex<HashMap<String, Opened>>>;

/// Копии файлов для перетаскивания: путь на машине → (размер, время изменения, копия здесь).
/// Пока файл на машине не менялся, второй раз он не скачивается.
type DragCache = Arc<Mutex<HashMap<String, (u64, u64, PathBuf)>>>;

/// Скачивает файлы для перетаскивания (или берёт готовые копии) и возвращает их пути здесь.
fn fetch(remote: &Remote, cache: &DragCache, dir: &str, items: &Value) -> (Vec<PathBuf>, Vec<String>) {
    // по одному: перетаскивание, начатое во время скачивания «заранее», дождётся его и возьмёт готовую копию
    static ONE: Mutex<()> = Mutex::new(());
    let _turn = ONE.lock();
    let (mut paths, mut errors) = (Vec::new(), Vec::new());
    for item in items.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let name = item["name"].as_str().unwrap_or("").to_string();
        let (size, mtime) = (item["size"].as_u64().unwrap_or(0), item["mtime"].as_u64().unwrap_or(0));
        if !files::local_name_ok(&name) {
            errors.push(tr!("{name}: недопустимое имя", "{name}: invalid name"));
            continue;
        }
        let file = files::join(dir, &name);
        if item["kind"].as_str() == Some("d") {
            // папка: каждый раз заново (время изменения папки не говорит, менялось ли что-то внутри)
            let parent = local_copy(&remote.alias, &format!("{dir}\u{0}drag"), &name).parent().map(Path::to_path_buf).unwrap_or_default();
            match files::download_tree(remote, dir, &name, &parent, true) {
                Ok((path, tree)) => {
                    if !tree.warning.is_empty() {
                        errors.push(format!("{name}: {}", tree.warning));
                    }
                    paths.push(path);
                }
                Err(e) => errors.push(format!("{name}: {e}")),
            }
            continue;
        }
        let ready = cache.lock().ok().and_then(|c| c.get(&file).filter(|(s, t, p)| *s == size && *t == mtime && p.is_file()).map(|(_, _, p)| p.clone()));
        if let Some(p) = ready {
            paths.push(p);
            continue;
        }
        // своя папка, отдельная от копий «открытых» файлов: те пользователь мог изменить
        let local = local_copy(&remote.alias, &format!("{dir}\u{0}drag"), &name);
        match files::download(remote, &file, &local) {
            Ok(()) => {
                if let Ok(mut c) = cache.lock() {
                    c.insert(file, (size, mtime, local.clone()));
                }
                paths.push(local);
            }
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    (paths, errors)
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Папка для копий открытых файлов: своя на каждую папку машины, чтобы одинаковые имена не мешали.
fn local_copy(alias: &str, remote_dir: &str, name: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // и имя тоже: в Windows «A.txt» и «a.txt» с машины иначе делили бы одну копию
    (remote_dir, name).hash(&mut h);
    ssh::config_path().with_file_name("files").join(alias).join(format!("{:016x}", h.finish())).join(name)
}

fn list(r: &Remote, dir: &str) -> Value {
    match files::list(r, dir) {
        Ok((path, entries)) => json!({
            "path": path,
            "entries": entries.iter().map(|e| json!({ "name": e.name, "kind": e.kind.to_string(), "size": e.size, "mtime": e.mtime })).collect::<Vec<_>>(),
        }),
        Err(e) => json!({ "error": e }),
    }
}

fn done(r: Result<(), String>) -> Value {
    match r {
        Ok(()) => json!({}),
        Err(e) => json!({ "error": e }),
    }
}

/// Итог действия над несколькими файлами.
fn summary(ok: usize, errors: Vec<String>) -> Value {
    json!({ "done": ok, "errors": errors })
}

fn names(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

fn work(remote: &Remote, opened: &OpenedMap, cache: &DragCache, editor: &str, cmd: &str, args: &Value, picked: Vec<PathBuf>) -> Value {
    let s = |k: &str| args[k].as_str().unwrap_or("").to_string();
    match cmd {
        "list" => list(remote, &s("path")),
        "places" => match files::existing(remote, &names(&args["paths"]).iter().map(String::as_str).collect::<Vec<_>>()) {
            Ok(found) => json!({ "found": found }),
            Err(e) => json!({ "error": e }),
        },
        "mkdir" => done(files::mkdir(remote, &s("dir"), &s("name"))),
        "rename" => done(files::rename(remote, &s("dir"), &s("old"), &s("new"))),
        "delete" => done(files::delete(remote, &s("dir"), &s("name"), args["all"].as_bool() == Some(true))),
        // сколько всего в папке: для вопроса перед удалением со всем содержимым
        "measure" => match files::measure(remote, &s("dir"), &s("name")) {
            Ok((count, kb)) => json!({ "count": count, "kb": kb }),
            Err(e) => json!({ "error": e }),
        },
        // скачать копию и открыть её программой системы или редактором из настроек
        "open" => {
            let (dir, name) = (s("dir"), s("name"));
            if !files::local_name_ok(&name) {
                return json!({ "error": crate::lang::t("недопустимое имя", "invalid name") });
            }
            let (file, local) = (files::join(&dir, &name), local_copy(&remote.alias, &dir, &name));
            if let Err(e) = files::download(remote, &file, &local) {
                return json!({ "error": e });
            }
            if let Ok(mut map) = opened.lock() {
                map.insert(file, Opened { local: local.clone(), seen: modified(&local) });
            }
            let shown = if (args["editor"].as_bool() == Some(true) && !editor.is_empty()) || risky(&local) { platform::edit(&local, editor) } else { platform::open(&local.display().to_string()) };
            done(shown.map_err(|e| tr!("файл скачан, но открыть его не удалось: {e}", "the file was downloaded, but it could not be opened: {e}")))
        }
        // открытые файлы, копии которых с тех пор изменились
        "changed" => {
            let map = opened.lock().map(|m| m.iter().filter(|(_, o)| o.local.is_file() && modified(&o.local) != o.seen).map(|(k, _)| k.clone()).collect::<Vec<_>>()).unwrap_or_default();
            json!({ "files": map })
        }
        // отправить изменённую копию обратно на машину
        "push" => {
            let file = s("file");
            let Some(local) = opened.lock().ok().and_then(|m| m.get(&file).map(|o| o.local.clone())) else { return json!({ "error": crate::lang::t("этот файл не открыт", "this file is not open") }) };
            files::expect(files::local_size(&local));
            let stamp = modified(&local);
            let r = files::upload(remote, &local, &file);
            if r.is_ok() {
                if let Ok(mut map) = opened.lock() {
                    if let Some(o) = map.get_mut(&file) {
                        o.seen = stamp;
                    }
                }
            }
            done(r)
        }
        // забыть про изменения копии (не отправлять)
        "forget" => {
            if let Ok(mut map) = opened.lock() {
                map.remove(&s("file"));
            }
            json!({})
        }
        "download" => {
            let Some(folder) = picked.first() else { return json!({ "cancelled": true }) };
            let (dir, mut ok, mut errors) = (s("dir"), 0, Vec::new());
            for item in args["items"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                let name = item["name"].as_str().unwrap_or("").to_string();
                let result = if item["kind"].as_str() == Some("d") {
                    files::download_tree(remote, &dir, &name, folder, false).map(|(_, tree)| tree.warning)
                } else if !files::local_name_ok(&name) {
                    Err(crate::lang::t("такое имя недопустимо на этом компьютере", "this name is not allowed on this computer").into())
                } else {
                    files::download(remote, &files::join(&dir, &name), &folder.join(&name)).map(|_| String::new())
                };
                match result {
                    Ok(warning) => {
                        ok += 1;
                        if !warning.is_empty() {
                            errors.push(format!("{name}: {warning}"));
                        }
                    }
                    Err(e) => errors.push(format!("{name}: {e}")),
                }
            }
            if ok > 0 {
                let _ = platform::open(&folder.display().to_string());
            }
            summary(ok, errors)
        }
        // заранее скачать небольшие выбранные файлы, чтобы перетаскивание началось сразу
        "prefetch" => {
            fetch(remote, cache, &s("dir"), &args["items"]);
            json!({})
        }
        "upload" | "upload_dir" | "upload_paths" => {
            // «upload» и «upload_dir» - из окна выбора, «upload_paths» - брошенное в окно
            let picked: Vec<PathBuf> = if cmd == "upload_paths" { names(&args["paths"]).into_iter().map(PathBuf::from).collect() } else { picked };
            if picked.is_empty() {
                return json!({ "cancelled": true });
            }
            let (dir, mut ok, mut errors) = (s("dir"), 0, Vec::new());
            for from in &picked {
                let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if from.is_dir() {
                    match files::upload_tree(remote, from, &dir) {
                        Ok(_) => ok += 1,
                        Err(e) => errors.push(format!("{name}: {e}")),
                    }
                    continue;
                }
                if !files::name_ok(&name) {
                    errors.push(tr!("{name}: недопустимое имя", "{name}: invalid name"));
                    continue;
                }
                match files::upload(remote, from, &files::join(&dir, &name)) {
                    Ok(()) => ok += 1,
                    Err(e) => errors.push(format!("{name}: {e}")),
                }
            }
            summary(ok, errors)
        }
        _ => json!({}),
    }
}

/// Сколько байт ожидается в этом действии: размеры из списка папки, размеры папок на машине
/// (их приходится спросить) и размеры файлов на этом компьютере.
fn expect_for(remote: &Remote, cmd: &str, args: &Value, picked: &[PathBuf]) {
    let dir = args["dir"].as_str().unwrap_or("");
    let items = |key: &str| args[key].as_array().cloned().unwrap_or_default();
    match cmd {
        "open" => files::expect(args["size"].as_u64().unwrap_or(0)),
        "download" | "drag" => {
            for it in items("items") {
                if it["kind"].as_str() == Some("d") {
                    if let Ok((_, kb)) = files::measure(remote, dir, it["name"].as_str().unwrap_or("")) {
                        files::expect(kb * 1024);
                    }
                } else {
                    files::expect(it["size"].as_u64().unwrap_or(0));
                }
            }
        }
        // папка уходит потоком tar: заголовки и выравнивание тоже считаются
        "upload" | "upload_dir" | "upload_paths" => {
            let paths: Vec<PathBuf> = if cmd == "upload_paths" { names(&args["paths"]).into_iter().map(PathBuf::from).collect() } else { picked.to_vec() };
            for p in paths {
                files::expect(if p.is_dir() { files::local_tar_size(&p) } else { files::local_size(&p) });
            }
        }
        _ => {}
    }
}

/// Отдаёт странице следующий кусок вывода сессии; кончилась сессия - говорит и об этом.
fn pump(term: &mut Option<term::Term>, busy: &mut bool, webview: &wry::WebView) {
    let Some(t) = term.as_ref() else { return };
    let (chunk, ended) = t.take();
    if !chunk.is_empty() {
        *busy = true;
        let _ = webview.evaluate_script(&format!("window.__termData('{}')", term::base64(&chunk)));
    } else if ended {
        *term = None;
        let _ = webview.evaluate_script("window.__termExit()");
    }
}

fn reply(proxy: &EventLoopProxy<String>, id: u64, value: Value) {
    let _ = proxy.send_event(format!("\u{1}{id}\u{1}{value}"));
}

pub fn run(ssh_cfg: &str, alias: &str, title: &str, start: &str, cfg_file: &str) {
    run_remote(Remote { ssh_cfg: PathBuf::from(ssh_cfg), alias: alias.to_string(), pod: None }, title, start, cfg_file, false, alias);
}

/// Закрывает прокси окна пода (если он есть): выход через process::exit деструкторы не вызывает.
fn stop_proxy(remote: &Remote) {
    if let Some((slot, _)) = remote.pod.as_ref().and_then(|p| p.socks.as_ref()) {
        if let Ok(mut g) = slot.try_lock() {
            g.take();
        }
    }
}

/// Файлы, которые система по двойному щелчку не открывает, а запускает: из чужой машины или
/// контейнера они открываются только редактором.
fn risky(local: &Path) -> bool {
    const RISKY: &[&str] = &["exe", "com", "bat", "cmd", "lnk", "url", "scf", "hta", "cpl", "msi", "msc", "js", "jse", "vbs", "vbe", "wsf", "wsh", "ps1", "psm1", "jar", "reg", "inf", "appref-ms", "settingcontent-ms", "library-ms", "app", "command", "desktop", "sh"];
    local.extension().and_then(|e| e.to_str()).map(|e| RISKY.contains(&e.to_ascii_lowercase().as_str())).unwrap_or(false)
}

/// Окно с файлами машины или контейнера пода; `console` - сразу открыть консоль на всё окно.
/// `recent` - чьи «недавние» папки показывать.
pub fn run_remote(remote: Remote, title: &str, start: &str, cfg_file: &str, console: bool, recent: &str) {
    let recent = recent.to_string();
    // те же настройки, с которыми работает значок: язык и редактор берутся из них
    let editor = config::Config::load(Path::new(cfg_file), false).editor;
    let opened: OpenedMap = Arc::new(Mutex::new(HashMap::new()));
    // ход текущей передачи: страница спрашивает его, пока идёт действие
    let progress = Arc::new(files::Progress::new());
    let cache: DragCache = Arc::new(Mutex::new(HashMap::new()));
    // идёт перетаскивание ИЗ окна: брошенное в это время в само окно - наши же файлы, их не отправляем
    let dragging_out = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (title, start) = (title.to_string(), start.to_string());

    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<String>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Regular);
    }
    let window = WindowBuilder::new()
        .with_title(tr!("{title} - файлы", "{title} - files"))
        .with_inner_size(LogicalSize::new(900.0, 620.0))
        .with_min_inner_size(LogicalSize::new(560.0, 360.0))
        .with_theme(Some(Theme::Dark))
        .with_window_icon(Icon::from_rgba(include_bytes!("../assets/icon-64.rgba").to_vec(), 64, 64).ok())
        .build(&event_loop)
        .expect("окно");

    // у каждого окна свой кэш движка: несколько окон-проводников не мешают друг другу и окну настроек
    let mut context = WebContext::new(Some(ssh::config_path().with_file_name("webview-files")));
    let proxy = event_loop.create_proxy();
    let from_page = proxy.clone();
    let (dropped, outgoing) = (proxy.clone(), dragging_out.clone());
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(PAGE.replace("<!--XTERM-->", &format!("<style>{XTERM_CSS}</style><script>{XTERM_JS}</script><script>{XTERM_FIT}</script>")))
        .with_background_color((24, 25, 28, 255))
        .with_devtools(false)
        // файлы, брошенные в окно из проводника системы: страница отправит их в открытую папку
        .with_drag_drop_handler(move |event| {
            if outgoing.load(std::sync::atomic::Ordering::SeqCst) {
                return true;
            }
            match event {
                wry::DragDropEvent::Enter { paths, .. } if !paths.is_empty() => {
                    let _ = dropped.send_event("\u{4}true".to_string());
                }
                wry::DragDropEvent::Leave => {
                    let _ = dropped.send_event("\u{4}false".to_string());
                }
                wry::DragDropEvent::Drop { paths, .. } => {
                    let list: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                    let _ = dropped.send_event(format!("\u{3}{}", json!(list)));
                }
                _ => {}
            }
            true
        })
        .with_ipc_handler(move |request| {
            let _ = from_page.send_event(request.body().clone());
        });
    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
    let webview = builder.build(&window).expect("страница");
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("окно")).expect("страница")
    };

    // консоль: одна сессия оболочки на окно; номер отличает её вывод от вывода прежней
    let mut term: Option<term::Term> = None;
    let mut term_gen = 0u64;
    // кусок вывода отдан странице, она ещё не сказала, что нарисовала его
    let mut term_busy = false;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                term = None;
                stop_proxy(&remote);
                std::process::exit(0)
            }
            Event::UserEvent(body) => {
                // готовый ответ из фонового потока: «\u{1}номер\u{1}значение»
                if let Some(rest) = body.strip_prefix('\u{1}') {
                    if let Some((id, value)) = rest.split_once('\u{1}') {
                        let _ = webview.evaluate_script(&format!("window.__reply({id}, {value})"));
                    }
                    return;
                }
                // у сессии есть вывод: «\u{5}номер». Страница получает по куску и просит следующий,
                // когда нарисует предыдущий: поток вывода не обгоняет окно
                if let Some(g) = body.strip_prefix('\u{5}') {
                    if g.parse::<u64>().ok() == Some(term_gen) && !term_busy {
                        pump(&mut term, &mut term_busy, &webview);
                    }
                    return;
                }
                // над окном несут файлы (или перестали): страница показывает подсказку
                if let Some(on) = body.strip_prefix('\u{4}') {
                    let _ = webview.evaluate_script(&format!("window.__dragIn({on})"));
                    return;
                }
                // файлы, брошенные в окно
                if let Some(list) = body.strip_prefix('\u{3}') {
                    let _ = webview.evaluate_script(&format!("window.__dropped({list})"));
                    return;
                }
                // файлы скачаны - начинаем системное перетаскивание: «\u{2}{ id, paths, errors }»
                if let Some(rest) = body.strip_prefix('\u{2}') {
                    let Ok(msg) = serde_json::from_str::<Value>(rest) else { return };
                    let paths: Vec<PathBuf> = names(&msg["paths"]).into_iter().map(PathBuf::from).collect();
                    let mut errors = names(&msg["errors"]);
                    let count = paths.len();
                    if !paths.is_empty() {
                        dragging_out.store(true, std::sync::atomic::Ordering::SeqCst);
                        let flag = dragging_out.clone();
                        let finished = move |_: drag::DragResult, _: drag::CursorPosition| flag.store(false, std::sync::atomic::Ordering::SeqCst);
                        let image = drag::Image::Raw(include_bytes!("../assets/icon.png").to_vec());
                        #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
                        let started = drag::start_drag(&window, drag::DragItem::Files(paths), image, finished, drag::Options::default());
                        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
                        let started = {
                            use tao::platform::unix::WindowExtUnix;
                            drag::start_drag(window.gtk_window(), drag::DragItem::Files(paths), image, finished, drag::Options::default())
                        };
                        if let Err(e) = started {
                            dragging_out.store(false, std::sync::atomic::Ordering::SeqCst);
                            errors.push(tr!("система не начала перетаскивание: {e}", "the system did not start the drag: {e}"));
                        }
                        // в Windows перетаскивание к этому месту уже закончилось
                        if cfg!(windows) {
                            dragging_out.store(false, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                    reply(&proxy, msg["id"].as_u64().unwrap_or(0), summary(count, errors));
                    return;
                }
                let Ok(msg) = serde_json::from_str::<Value>(&body) else { return };
                let id = msg["id"].as_u64().unwrap_or(0);
                let cmd = msg["cmd"].as_str().unwrap_or("").to_string();
                let args = msg["args"].clone();
                match cmd.as_str() {
                    "progress" => {
                        let secs = progress.started.lock().map(|s| s.elapsed().as_secs_f64()).unwrap_or(0.0);
                        let (done, total) = (progress.done.load(std::sync::atomic::Ordering::Relaxed), progress.total.load(std::sync::atomic::Ordering::Relaxed));
                        reply(&proxy, id, json!({ "done": done, "total": total, "secs": secs }));
                    }
                    "init" => reply(&proxy, id, json!({ "title": title, "machine": recent, "path": start, "editor": !editor.is_empty(), "lang": crate::lang::code(), "pod": remote.pod.is_some(), "console": console })),
                    "close" => {
                        term = None;
                        stop_proxy(&remote);
                        std::process::exit(0)
                    }
                    "term_open" => {
                        term = None;
                        term_gen += 1;
                        term_busy = false;
                        let (g, out) = (term_gen, proxy.clone());
                        let cols = args["cols"].as_u64().unwrap_or(80) as u16;
                        let rows = args["rows"].as_u64().unwrap_or(24) as u16;
                        let token = term::new_token();
                        let started = term::Term::start(&remote, args["dir"].as_str().unwrap_or("~"), &token, cols, rows, move || {
                            let _ = out.send_event(format!("\u{5}{g}"));
                        });
                        match started {
                            Ok(t) => {
                                term = Some(t);
                                reply(&proxy, id, json!({ "token": token }));
                            }
                            Err(e) => reply(&proxy, id, json!({ "error": e })),
                        }
                    }
                    // страница нарисовала кусок - следующий
                    "term_ack" => {
                        term_busy = false;
                        pump(&mut term, &mut term_busy, &webview);
                        reply(&proxy, id, json!({}));
                    }
                    // ссылка из терминала: только http(s), в браузере системы
                    "open_url" => {
                        let url = args["url"].as_str().unwrap_or("");
                        let fine = (url.starts_with("http://") || url.starts_with("https://")) && url.len() < 2000 && !url.chars().any(|c| c.is_control() || c == ' ' || c == '"');
                        if fine {
                            let _ = platform::open(url);
                        }
                        reply(&proxy, id, json!({}));
                    }
                    "term_in" => {
                        if let Some(t) = term.as_mut() {
                            t.input(args["data"].as_str().unwrap_or("").as_bytes());
                        }
                        reply(&proxy, id, json!({}));
                    }
                    "term_resize" => {
                        if let Some(t) = term.as_ref() {
                            t.resize(args["cols"].as_u64().unwrap_or(80) as u16, args["rows"].as_u64().unwrap_or(24) as u16);
                        }
                        reply(&proxy, id, json!({}));
                    }
                    "term_close" => {
                        term = None;
                        reply(&proxy, id, json!({}));
                    }
                    _ => {
                        // окна выбора - здесь, в главном потоке; сама работа - в фоне
                        let picked: Vec<PathBuf> = match cmd.as_str() {
                            "download" => rfd::FileDialog::new().set_title(crate::lang::t("Куда скачать", "Download to")).pick_folder().into_iter().collect(),
                            "upload" => rfd::FileDialog::new().set_title(crate::lang::t("Что отправить на машину", "What to send to the machine")).pick_files().unwrap_or_default(),
                            "upload_dir" => rfd::FileDialog::new().set_title(crate::lang::t("Какую папку отправить на машину", "Which folder to send to the machine")).pick_folders().unwrap_or_default(),
                            _ => Vec::new(),
                        };
                        let (remote, opened, cache, editor, proxy) = (remote.clone(), opened.clone(), cache.clone(), editor.clone(), proxy.clone());
                        // скачивание «заранее» идёт молча; всё остальное считается с нуля
                        let counter = (cmd != "prefetch").then(|| progress.clone());
                        if let Some(p) = &counter {
                            p.reset();
                        }
                        std::thread::spawn(move || {
                            files::track(counter);
                            expect_for(&remote, &cmd, &args, &picked);
                            if cmd == "drag" {
                                // скачать в фоне, а само перетаскивание начнёт главный поток
                                let (paths, errors) = fetch(&remote, &cache, args["dir"].as_str().unwrap_or(""), &args["items"]);
                                let list: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                                let _ = proxy.send_event(format!("\u{2}{}", json!({ "id": id, "paths": list, "errors": errors })));
                                return;
                            }
                            let value = work(&remote, &opened, &cache, &editor, &cmd, &args, picked);
                            reply(&proxy, id, value);
                        });
                    }
                }
            }
            _ => {}
        }
    });
}
