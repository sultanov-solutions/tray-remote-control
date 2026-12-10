// Окно настроек Tray Remote Control: отдельная программа, которую значок в трее запускает по пункту «Настройки…».
//
// Интерфейс - страница внутри системного браузерного движка (WebView2, WKWebView, WebKitGTK); сама
// страница к файлам не обращается. Загрузку, проверку, сохранение настроек и выбор файла делает эта
// программа по сообщениям от страницы. Код завершения 0 - настройки сохранены (значок перечитает их),
// 1 - окно закрыли без сохранения.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![allow(dead_code)]

#[path = "../config.rs"]
mod config;
#[path = "../platform.rs"]
mod platform;
#[path = "../ssh.rs"]
mod ssh;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Icon, Theme, WindowBuilder};
use wry::{WebContext, WebViewBuilder};

const PAGE: &str = include_str!("../../ui/settings.html");

/// Мелочи вида окна (ширина боковой панели) лежат рядом с прочими служебными файлами программы.
fn prefs_file() -> PathBuf {
    ssh::config_path().with_file_name("settings-window.json")
}

fn load(file: &Path) -> Value {
    let prefs: Value = std::fs::read_to_string(prefs_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
    match std::fs::read_to_string(file) {
        // TRC_SETTINGS_TEST - проверка без человека: страница загружает настройки и сразу сохраняет их
        Ok(text) => json!({
            "text": config::strip_comments(text.trim_start_matches('\u{feff}')),
            "prefs": prefs,
            "auto": std::env::var("TRC_SETTINGS_TEST").is_ok(),
        }),
        Err(e) => json!({ "error": format!("Файл настроек не читается: {e}") }),
    }
}

/// Замечания, которые программа выдала бы на такой файл.
fn check(text: &str) -> Value {
    let tmp = std::env::temp_dir().join(format!("trc-check-{}.json", std::process::id()));
    let problems = match std::fs::write(&tmp, text) {
        Ok(()) => config::Config::load(&tmp, false).problems,
        Err(e) => vec![format!("не удалось проверить настройки: {e}")],
    };
    let _ = std::fs::remove_file(&tmp);
    json!({ "problems": problems })
}

/// Записывает настройки; прежний файл остаётся рядом с расширением .bak.
fn save(file: &Path, text: &str) -> Result<(), String> {
    if file.is_file() {
        let mut bak = file.as_os_str().to_owned();
        bak.push(".bak");
        std::fs::copy(file, PathBuf::from(bak)).map_err(|e| e.to_string())?;
    }
    std::fs::write(file, text).map_err(|e| e.to_string())
}

fn pick(args: &Value) -> Value {
    let mut dlg = rfd::FileDialog::new();
    if args["exe"].as_bool() == Some(true) && cfg!(windows) {
        dlg = dlg.add_filter("Программы", &["exe"]);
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

fn main() {
    let file = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(platform::config_file);
    config::Config::load(&file, true); // создаст файл с образцом, если его нет

    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<String>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        // окно настроек - обычное окно, хотя лежит в той же программе .app, что и значок без Dock
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Regular);
    }
    let window = WindowBuilder::new()
        .with_title("Tray Remote Control - настройки")
        .with_inner_size(LogicalSize::new(1040.0, 700.0))
        .with_min_inner_size(LogicalSize::new(700.0, 460.0))
        .with_theme(Some(Theme::Dark))
        .with_window_icon(Icon::from_rgba(include_bytes!("../../assets/icon-64.rgba").to_vec(), 64, 64).ok())
        .build(&event_loop)
        .expect("окно");

    // данные движка (кэш) - в служебной папке программы, а не рядом с исполняемым файлом
    let mut context = WebContext::new(Some(ssh::config_path().with_file_name("webview")));
    let proxy = event_loop.create_proxy();
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(PAGE)
        .with_background_color((24, 25, 28, 255))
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

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => std::process::exit(1),
            // сообщение от страницы: { id, cmd, args } → ответ уходит обратно в страницу
            Event::UserEvent(body) => {
                let Ok(msg) = serde_json::from_str::<Value>(&body) else { return };
                let args = &msg["args"];
                let reply = match msg["cmd"].as_str().unwrap_or("") {
                    "load" => load(&file),
                    "check" => check(args["text"].as_str().unwrap_or("")),
                    "pick" => pick(args),
                    "pref" => {
                        if let Some(dir) = prefs_file().parent() {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        let _ = std::fs::write(prefs_file(), args.to_string());
                        json!({})
                    }
                    "save" => match save(&file, args["text"].as_str().unwrap_or("")) {
                        Ok(()) => std::process::exit(0),
                        Err(e) => json!({ "error": e }),
                    },
                    "close" => std::process::exit(1),
                    _ => json!({}),
                };
                let id = msg["id"].as_u64().unwrap_or(0);
                let _ = webview.evaluate_script(&format!("window.__reply({id}, {reply})"));
            }
            _ => {}
        }
    });
}
