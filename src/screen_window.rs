// Окно «Экран»: рабочий стол машины. Запускается значком как
//     tray-remote-control-settings --screen <файл настроек ssh> <запись машины> <название> <файл настроек>
//
// Рисует noVNC на странице ui/screen.html. Байты идут так: ssh (src/screen.rs) → эта программа →
// страница. К странице - ответами своей схемы адресов (долгие запросы /in), обратно - сообщениями
// страницы; локальный порт или WebSocket для этого не нужны.

use crate::{config, platform, screen, ssh};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Fullscreen, Icon, WindowBuilder};
use wry::http::Response;
use wry::{RequestAsyncResponder, WebContext, WebViewBuilder};

pub(crate) const PAGE: &str = include_str!("../ui/screen.html");
// клиент VNC (MPL 2.0, ui/vendor/LICENSE-novnc), собран в один модуль - см. vendor/README.md
const NOVNC: &str = include_str!("../ui/vendor/novnc.js");
const SCHEME: &str = "trcscreen";

/// Больше этого не копится: пока страница не забрала, чтение из ssh стоит.
const MAX_PENDING: usize = 8 << 20;

/// Байты от машины, ждущие страницу, или запрос страницы, ждущий байтов.
#[derive(Default)]
struct Feed {
    gen: u64,
    buf: Vec<u8>,
    eof: bool,
    waiter: Option<RequestAsyncResponder>,
}

type Shared = Arc<(Mutex<Feed>, Condvar)>;

fn answer(responder: RequestAsyncResponder, status: u16, kind: &str, body: impl Into<Cow<'static, [u8]>>) {
    let r = Response::builder().status(status).header("Content-Type", kind).header("Cache-Control", "no-store").body(body.into());
    if let Ok(r) = r {
        responder.respond(r);
    }
}

/// Отдаёт ждущему запросу то, что накопилось; 204 - поток закончился.
fn serve(feed: &Shared) {
    let mut f = feed.0.lock().unwrap_or_else(|e| e.into_inner());
    if f.buf.is_empty() && !f.eof {
        return;
    }
    let Some(w) = f.waiter.take() else { return };
    let body = std::mem::take(&mut f.buf);
    drop(f);
    feed.1.notify_all();
    let status = if body.is_empty() { 204 } else { 200 };
    answer(w, status, "application/octet-stream", body);
}

/// Текущее соединение: процесс ssh и очередь того, что ему отправить.
struct Conn {
    child: Arc<Mutex<Child>>,
    send: Sender<Vec<u8>>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        if let Ok(mut c) = self.child.lock() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

enum Msg {
    Page(String),
    Reply(u64, Value),
    /// Соединение с этим номером готово к работе.
    Up(u64, Conn),
    /// Команда установки того, чего не хватило на машине: её запускает кнопка «Установить».
    Need(String),
    /// Системная клавиша, перехваченная у этого компьютера: код, нажата ли.
    Key(&'static str, bool),
}

/// Соединяется в фоне и сообщает итог странице; поток дальше читает этот же поток выполнения.
#[allow(clippy::too_many_arguments)]
fn connect(proxy: EventLoopProxy<Msg>, feed: Shared, gen: u64, id: u64, cfg: PathBuf, alias: String, mode: String, desk: String, again: bool, w: u32, h: u32) {
    std::thread::spawn(move || {
        let link = match screen::open(&cfg, &alias, &mode, &desk, again, w, h) {
            Ok(l) => l,
            Err(e) => {
                let _ = proxy.send_event(Msg::Reply(id, json!({ "error": "ssh", "text": e })));
                return;
            }
        };
        let screen::Link { mut child, mut input, mut output } = link;
        let errors = child.stderr.take();
        // ошибки вычитываются всегда: полный канал остановил бы ssh
        let errors = std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(mut e) = errors {
                let _ = (&mut e).take(64 << 10).read_to_end(&mut text);
                let _ = std::io::copy(&mut e, &mut std::io::sink());
            }
            String::from_utf8_lossy(&text).into_owned()
        });
        let hello = screen::hello(&mut output);
        if !hello.error.is_empty() {
            let _ = child.kill();
            let _ = child.wait();
            let err = errors.join().unwrap_or_default();
            let need = if hello.error == "bridge" { "socat" } else { &hello.error };
            // ssh не вошёл - его слова; иначе код причины, текст к нему у страницы
            let install = screen::install(&hello.pm, need);
            let _ = proxy.send_event(Msg::Need(install.clone()));
            let value = if hello.error == "closed" && !err.trim().is_empty() {
                json!({ "error": "ssh", "text": ssh::explain(&err) })
            } else {
                json!({ "error": hello.error, "desks": hello.desks, "who": hello.who, "install": install, "text": hello.log })
            };
            let _ = proxy.send_event(Msg::Reply(id, value));
            return;
        }
        let (send, queue) = channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for data in queue {
                if input.write_all(&data).and_then(|_| input.flush()).is_err() {
                    break;
                }
            }
        });
        let _ = proxy.send_event(Msg::Up(gen, Conn { child: Arc::new(Mutex::new(child)), send }));
        let _ = proxy.send_event(Msg::Reply(id, json!({ "gen": gen, "kind": hello.kind, "desks": hello.desks, "opened": hello.opened })));
        let mut chunk = vec![0u8; 256 << 10];
        loop {
            let n = output.read(&mut chunk).unwrap_or(0);
            {
                let mut f = feed.0.lock().unwrap_or_else(|e| e.into_inner());
                while f.gen == gen && f.buf.len() > MAX_PENDING {
                    f = feed.1.wait(f).unwrap_or_else(|e| e.into_inner());
                }
                if f.gen != gen {
                    return;
                }
                if n == 0 {
                    f.eof = true;
                } else {
                    f.buf.extend_from_slice(&chunk[..n]);
                }
            }
            serve(&feed);
            if n == 0 {
                return;
            }
        }
    });
}

/// base64 от страницы (стандартный алфавит); чужих знаков в нём не бывает.
pub(crate) fn unbase64(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => break,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

pub fn run(ssh_cfg: &str, alias: &str, title: &str, cfg_file: &str) {
    let (ssh_cfg, alias, title) = (PathBuf::from(ssh_cfg), alias.to_string(), title.to_string());
    let c = config::load(Path::new(cfg_file), false); // язык окна - из настроек
    platform::set_terminal(&c.terminal, &c.terminal_args, &c.terminal_tabs);
    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<Msg>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Regular);
    }
    let window = WindowBuilder::new()
        .with_title(tr!("app.title_screen", title = title))
        .with_inner_size(LogicalSize::new(1280.0, 844.0))
        .with_min_inner_size(LogicalSize::new(640.0, 440.0))
        .with_theme(crate::window_theme(&crate::theme()))
        .with_window_icon(Icon::from_rgba(include_bytes!("../assets/icon-64.rgba").to_vec(), 64, 64).ok())
        .build(&event_loop)
        .expect("окно");
    let feed: Shared = Default::default();
    let proxy = event_loop.create_proxy();
    let (from_page, serving) = (proxy.clone(), feed.clone());
    let mut context = WebContext::new(Some(ssh::config_path().with_file_name("webview-screen")));
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_asynchronous_custom_protocol(SCHEME.into(), move |_, request, responder| match request.uri().path() {
            "/" => answer(responder, 200, "text/html; charset=utf-8", crate::with_theme(PAGE).into_bytes()),
            "/vendor/novnc.js" => answer(responder, 200, "text/javascript; charset=utf-8", NOVNC.as_bytes()),
            "/in" => {
                let gen = request.uri().query().and_then(|q| q.strip_prefix("g=")).and_then(|g| g.parse::<u64>().ok());
                {
                    let mut f = serving.0.lock().unwrap_or_else(|e| e.into_inner());
                    if gen != Some(f.gen) {
                        drop(f);
                        return answer(responder, 204, "application/octet-stream", Vec::new());
                    }
                    f.waiter = Some(responder);
                }
                serve(&serving);
            }
            _ => answer(responder, 404, "text/plain", Vec::new()),
        })
        .with_url(format!("{SCHEME}://localhost/"))
        .with_background_color(crate::page_background(&window))
        .with_devtools(false)
        .with_ipc_handler(move |request| {
            let _ = from_page.send_event(Msg::Page(request.body().clone()));
        });
    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
    let webview = builder.build(&window).expect("страница");
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("окно")).expect("страница")
    };
    #[cfg(windows)]
    {
        use tao::platform::windows::WindowExtWindows;
        grab::start(window.hwnd() as isize, proxy.clone());
    }

    let mut conn: Option<Conn> = None;
    let mut gen = 0u64;
    let mut need = String::new();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let msg = match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                conn = None;
                std::process::exit(0)
            }
            Event::UserEvent(m) => m,
            _ => return,
        };
        let body = match msg {
            Msg::Reply(id, value) => {
                let _ = webview.evaluate_script(&format!("window.__reply({id}, {value})"));
                return;
            }
            Msg::Up(g, c) => {
                // опоздавшее соединение (страница уже начала новое) закрывается само
                if g == gen {
                    conn = Some(c);
                }
                return;
            }
            Msg::Need(command) => {
                need = command;
                return;
            }
            Msg::Key(name, down) => {
                let _ = webview.evaluate_script(&format!("window.__key({}, {down})", json!(name)));
                return;
            }
            Msg::Page(b) => b,
        };
        // байты машине: «\u{1}base64»
        if let Some(data) = body.strip_prefix('\u{1}') {
            if let Some(c) = &conn {
                let _ = c.send.send(unbase64(data));
            }
            return;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&body) else { return };
        let id = msg["id"].as_u64().unwrap_or(0);
        let args = &msg["args"];
        let value = match msg["cmd"].as_str().unwrap_or("") {
            "init" => json!({ "title": title, "lang": crate::lang::code(), "texts": crate::lang::texts(&["page.screen."]), "theme": crate::theme(), "grab": cfg!(windows) }),
            "start" => {
                conn = None;
                gen += 1;
                {
                    let mut f = feed.0.lock().unwrap_or_else(|e| e.into_inner());
                    let old = f.waiter.take();
                    *f = Feed { gen, ..Default::default() };
                    drop(f);
                    feed.1.notify_all();
                    if let Some(w) = old {
                        answer(w, 204, "application/octet-stream", Vec::new());
                    }
                }
                let size = |k: &str| args[k].as_u64().unwrap_or(0).min(10_000) as u32;
                connect(proxy.clone(), feed.clone(), gen, id, ssh_cfg.clone(), alias.clone(), args["mode"].as_str().unwrap_or("auto").into(), args["desk"].as_str().unwrap_or("").into(), args["again"] == true, size("w"), size("h"));
                return;
            }
            // отдельный стол закрыть совсем: вместе с программами в нём
            "stop" => {
                let (cfg, alias, proxy, desk) = (ssh_cfg.clone(), alias.clone(), proxy.clone(), args["desk"].as_str().unwrap_or("").to_string());
                std::thread::spawn(move || {
                    if let Ok(mut l) = screen::open(&cfg, &alias, "stop", &desk, false, 0, 0) {
                        drop(l.input);
                        let _ = std::io::copy(&mut l.output, &mut std::io::sink());
                        let _ = l.child.wait();
                    }
                    let _ = proxy.send_event(Msg::Reply(id, json!({})));
                });
                return;
            }
            // терминал на машине с командой установки; саму команду страница не передаёт
            "install" => {
                let line = [ssh::exe().display().to_string(), "-F".into(), ssh_cfg.display().to_string(), "-t".into(), alias.clone(), need.clone()];
                match (!need.is_empty()).then(|| platform::terminal(&alias, &line)) {
                    Some(Err(e)) => json!({ "error": e.to_string() }),
                    _ => json!({}),
                }
            }
            "full" => {
                let on = args["on"].as_bool().unwrap_or(false);
                window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
                json!({})
            }
            "grab" => {
                #[cfg(windows)]
                grab::ON.store(args["on"].as_bool().unwrap_or(false), std::sync::atomic::Ordering::SeqCst);
                json!({})
            }
            "copy" => json!({ "ok": platform::copy(args["text"].as_str().unwrap_or("")) }),
            "paste" => json!({ "text": platform::paste().unwrap_or_default() }),
            "close" => {
                conn = None;
                std::process::exit(0)
            }
            _ => json!({}),
        };
        let _ = webview.evaluate_script(&format!("window.__reply({id}, {value})"));
    });
}

/// Перехват клавиш, которые Windows забирает себе: Win, Alt+Tab, Alt+Esc, Ctrl+Esc, Alt+F4, Alt+Пробел.
/// Работает, только пока окно активно и захват включён; остальные клавиши страница получает сама.
#[cfg(windows)]
mod grab {
    use super::Msg;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst};
    use std::sync::OnceLock;
    use tao::event_loop::EventLoopProxy;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub static ON: AtomicBool = AtomicBool::new(false);
    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    static PROXY: OnceLock<std::sync::Mutex<EventLoopProxy<Msg>>> = OnceLock::new();
    /// Какие из наших клавиш сейчас нажаты на машине: их отпускание тоже наше, даже если окно уже не активно.
    static HELD: AtomicU32 = AtomicU32::new(0);

    pub fn start(window: isize, proxy: EventLoopProxy<Msg>) {
        WINDOW.store(window, SeqCst);
        let _ = PROXY.set(std::sync::Mutex::new(proxy));
        // свой поток с очередью сообщений: занятый главный поток не должен тормозить клавиатуру системы
        std::thread::spawn(|| unsafe {
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), std::ptr::null_mut(), 0);
            if hook.is_null() {
                return;
            }
            let mut m: MSG = std::mem::zeroed();
            while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {}
        });
    }

    unsafe extern "system" fn on_key(code: i32, wparam: usize, lparam: isize) -> isize {
        if code == HC_ACTION as i32 {
            let k = &*(lparam as *const KBDLLHOOKSTRUCT);
            let down = k.flags & LLKHF_UP == 0;
            let alt = k.flags & LLKHF_ALTDOWN != 0;
            let ctrl = GetAsyncKeyState(VK_CONTROL as i32) < 0;
            let key = match k.vkCode as u16 {
                VK_LWIN => Some((0, "win", true)),
                VK_RWIN => Some((1, "rwin", true)),
                VK_TAB => Some((2, "tab", alt)),
                VK_ESCAPE => Some((3, "esc", alt || ctrl)),
                VK_F4 => Some((4, "f4", alt)),
                VK_SPACE => Some((5, "space", alt)),
                _ => None,
            };
            if let Some((bit, name, wanted)) = key {
                let bit = 1u32 << bit;
                let ours = HELD.load(SeqCst) & bit != 0;
                let active = ON.load(SeqCst) && GetForegroundWindow() as isize == WINDOW.load(SeqCst);
                if if down { active && (wanted || ours) } else { ours } {
                    if down {
                        HELD.fetch_or(bit, SeqCst);
                    } else {
                        HELD.fetch_and(!bit, SeqCst);
                    }
                    if let Some(p) = PROXY.get().and_then(|p| p.lock().ok()) {
                        let _ = p.send_event(Msg::Key(name, down));
                    }
                    return 1;
                }
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }
}
