//! Всё, что на Windows, Linux и macOS делается по-разному: вопросы «да / нет», окно терминала,
//! открытие ссылок и файлов, поиск браузера, автозапуск, запрет второй копии, судьба дочерних
//! процессов при выходе.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

// ---------------------------------------------------------------- вопросы

/// Вопрос «Да / Нет»; кнопка по умолчанию - «Нет». `danger` - значок предупреждения.
#[cfg(windows)]
pub fn confirm(title: &str, text: &str, danger: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let flags = MB_YESNO | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND | if danger { MB_ICONWARNING } else { MB_ICONQUESTION };
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), flags) == IDYES }
}

#[cfg(target_os = "macos")]
pub fn confirm(title: &str, text: &str, danger: bool) -> bool {
    // AppleScript: строки передаются аргументами, а не вставляются в текст сценария
    let (no, yes) = (crate::lang::t("platform.no"), crate::lang::t("platform.yes"));
    let script = format!("on run argv\ndisplay dialog (item 2 of argv) with title (item 1 of argv) buttons {{\"{no}\", \"{yes}\"}} default button \"{no}\" with icon (item 3 of argv as integer)\nend run");
    Command::new("osascript")
        .args(["-e", &script, title, text, if danger { "2" } else { "1" }])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(yes))
        .unwrap_or(false)
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn confirm(title: &str, text: &str, danger: bool) -> bool {
    let icon = if danger { "dialog-warning" } else { "dialog-question" };
    let tries: [(&str, Vec<&str>); 2] = [
        ("zenity", vec!["--question", "--default-cancel", "--no-markup", "--title", title, "--text", text, "--icon-name", icon]),
        ("kdialog", vec!["--title", title, "--warningyesno", text]),
    ];
    for (exe, args) in tries {
        if let Ok(st) = Command::new(exe).args(&args).status() {
            return st.success();
        }
    }
    false // спросить нечем - действие не выполняется
}

/// Сообщение с одной кнопкой «ОК».
#[cfg(windows)]
pub fn info(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND) };
}

#[cfg(target_os = "macos")]
pub fn info(title: &str, text: &str) {
    let script = "on run argv\ndisplay dialog (item 2 of argv) with title (item 1 of argv) buttons {\"OK\"} default button \"OK\" with icon 1\nend run";
    let _ = Command::new("osascript").args(["-e", script, title, text]).output();
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn info(title: &str, text: &str) {
    let tries: [(&str, Vec<&str>); 2] = [("zenity", vec!["--info", "--no-markup", "--title", title, "--text", text]), ("kdialog", vec!["--title", title, "--msgbox", text])];
    for (exe, args) in tries {
        if Command::new(exe).args(&args).status().is_ok() {
            return;
        }
    }
}

// ---------------------------------------------------------------- буфер обмена

/// Кладёт текст в буфер обмена.
#[cfg(windows)]
pub fn copy(text: &str) -> bool {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::Memory::*;
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        let mut ok = false;
        if !mem.is_null() {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                GlobalUnlock(mem);
                // после успеха памятью владеет буфер обмена
                ok = !SetClipboardData(CF_UNICODETEXT, mem as _).is_null();
            }
            if !ok {
                GlobalFree(mem);
            }
        }
        CloseClipboard();
        ok
    }
}

#[cfg(target_os = "macos")]
pub fn copy(text: &str) -> bool {
    use std::io::Write;
    let Ok(mut child) = Command::new("pbcopy").stdin(std::process::Stdio::piped()).spawn() else { return false };
    let wrote = child.stdin.take().map(|mut s| s.write_all(text.as_bytes()).is_ok()).unwrap_or(false);
    child.wait().map(|s| s.success()).unwrap_or(false) && wrote
}

/// Linux: буфер GTK (значок живёт в цикле GTK); текст держит программа, пока работает.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn copy(text: &str) -> bool {
    let cb = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
    cb.set_text(text);
    // менеджер буфера (если есть) сохранит текст и после выхода программы
    cb.store();
    true
}

/// Текст из буфера обмена; `None` - там не текст.
#[cfg(windows)]
#[allow(dead_code)] // нужна только окну экрана
pub fn paste() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::Memory::*;
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let mem = GetClipboardData(CF_UNICODETEXT);
        let p = if mem.is_null() { std::ptr::null() } else { GlobalLock(mem as _) as *const u16 };
        let text = (!p.is_null()).then(|| {
            // чужая программа могла не поставить ноль в конце: дальше блока не читаем
            let all = std::slice::from_raw_parts(p, GlobalSize(mem as _) / 2);
            let text = String::from_utf16_lossy(all.split(|c| *c == 0).next().unwrap_or(&[]));
            GlobalUnlock(mem as _);
            text
        });
        CloseClipboard();
        text
    }
}

#[cfg(target_os = "macos")]
#[allow(dead_code)]
pub fn paste() -> Option<String> {
    Command::new("pbpaste").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

#[cfg(all(unix, not(target_os = "macos")))]
#[allow(dead_code)]
pub fn paste() -> Option<String> {
    gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).wait_for_text().map(|s| s.to_string())
}

// ---------------------------------------------------------------- терминал

/// Окно терминала с командой; окно остаётся открытым после её завершения, чтобы ошибка была видна.
pub fn terminal(title: &str, args: &[String]) -> std::io::Result<()> {
    terminal_env(title, args, &[], &[])
}

/// Терминал из настроек (`terminal`, `terminal_args`, `terminal_tabs`); пустая программа - терминал системы.
#[derive(Clone, Default)]
pub struct Term {
    pub path: String,
    pub args: Vec<String>,
    /// `machine` - окно на машину, `one` - всё в одном окне, `off` - каждое в своём.
    pub tabs: String,
}

static TERMINAL: std::sync::Mutex<Option<Term>> = std::sync::Mutex::new(None);

pub fn set_terminal(path: &str, args: &[String], tabs: &str) {
    *TERMINAL.lock().unwrap_or_else(|e| e.into_inner()) = Some(Term { path: path.into(), args: args.to_vec(), tabs: tabs.into() });
}

fn chosen_terminal() -> Option<Term> {
    TERMINAL.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|t| !t.path.is_empty())
}

/// Файл с командой для чужого терминала - в папке программы (не в общей temp): имя по содержимому,
/// старые файлы (старше суток) убираются при каждой записи.
#[cfg(any(windows, target_os = "macos"))]
fn term_file(ext: &str, body: &str) -> std::io::Result<PathBuf> {
    let dir = crate::ssh::config_path().with_file_name("term");
    std::fs::create_dir_all(&dir)?;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let day = std::time::Duration::from_secs(86_400);
        for e in rd.flatten() {
            if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > day) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let file = dir.join(format!("trc-term-{:016x}.{ext}", crate::ssh::fnv1a(body.as_bytes())));
    let _ = std::fs::remove_file(&file);
    std::fs::write(&file, body)?;
    Ok(file)
}

/// Известные аргументы терминала по имени программы (без пути и расширения, строчными), группами:
/// ключ (синонимы через `|`, пишется первый) и его значения. Ключ из `terminal_args` выбрасывает нашу
/// группу с тем же ключом. Метки: `{command}` - команда аргументами, `{command_line}` - одной строкой,
/// `{user}` - место аргументов пользователя, `{global}` - его общих ключей Windows Terminal (до
/// подкоманды), `{title}` - заголовок. `key` - имя окна машины (режим `machine`).
pub fn terminal_preset(name: &str, tabs: &str, key: &str) -> Vec<Vec<String>> {
    let off = tabs == "off";
    let tab_or = |tab: &str, win: &str| if off { format!("{win}|{tab}") } else { format!("{tab}|{win}") };
    let g: Vec<Vec<String>> = match name {
        // окно с именем Windows Terminal создаёт сам, если его ещё нет
        "wt" | "windowsterminal" => {
            let w = match tabs {
                "off" => "new".to_string(),
                "one" => "0".to_string(),
                _ => key.to_string(),
            };
            vec![v(&["{global}"]), vec!["-w|--window".into(), w], v(&["new-tab"]), v(&["--title", "{title}"]), v(&["{user}"]), v(&["{command}"])]
        }
        // заголовка WezTerm не берёт; окно машины - отдельный экземпляр со своим --class
        "wezterm" | "wezterm-gui" => {
            let mut a = vec![v(&["start"])];
            if !off {
                a.push(v(&["--new-tab"]));
            }
            if tabs == "machine" {
                a.push(vec!["--class".into(), key.into()]);
            }
            a.extend([v(&["{user}"]), v(&["--"]), v(&["{command}"])]);
            a
        }
        // ConEmu: всё после -run - команда
        "conemu" | "conemu64" => vec![v(&[if off { "-NoSingle|-Single" } else { "-Single|-NoSingle" }]), v(&["-Title", "{title}"]), v(&["{user}"]), v(&["-run"]), v(&["{command}"])],
        // Cmder передаёт ConEmu всё после --
        "cmder" => {
            let mut a = if off { vec![] } else { vec![v(&["/SINGLE"])] };
            a.extend([v(&["--"]), v(&["-Title", "{title}"]), v(&[if off { "-NoSingle" } else { "-Single" }]), v(&["{user}"]), v(&["-run"]), v(&["{command}"])]);
            a
        }
        // вкладка в уже открытом MobaXterm (или он запустится); команда - одной строкой
        "mobaxterm" | "mobaxterm_personal" => vec![v(&["{user}"]), v(&["-newtab"]), v(&["{command_line}"])],
        "kitty" | "foot" => vec![v(&["-T|--title", "{title}"]), v(&["{user}"]), v(&["{command}"])],
        "alacritty" => vec![v(&["-T|--title", "{title}"]), v(&["{user}"]), v(&["-e"]), v(&["{command}"])],
        // Ghostty берёт ключи только в виде --ключ=значение
        "ghostty" => vec![v(&["--title={title}"]), v(&["{user}"]), v(&["-e"]), v(&["{command}"])],
        "gnome-terminal" => vec![v(&[&tab_or("--tab", "--window")]), v(&["-t|--title", "{title}"]), v(&["{user}"]), v(&["--"]), v(&["{command}"])],
        "ptyxis" => vec![v(&[&tab_or("--tab", "--new-window")]), v(&["--title={title}"]), v(&["{user}"]), v(&["--"]), v(&["{command}"])],
        "xfce4-terminal" | "mate-terminal" => vec![v(&[&tab_or("--tab", "--window")]), v(&["-T|--title", "{title}"]), v(&["{user}"]), v(&["-x"]), v(&["{command}"])],
        "konsole" => {
            let mut a = if off { vec![] } else { vec![v(&["--new-tab"])] };
            a.extend([v(&["{user}"]), v(&["-e"]), v(&["{command}"])]);
            a
        }
        "terminator" => {
            let mut a = vec![v(&["-T|--title", "{title}"])];
            if !off {
                a.push(v(&["--new-tab"]));
            }
            a.extend([v(&["{user}"]), v(&["-x"]), v(&["{command}"])]);
            a
        }
        // у этих -e берёт команду одной строкой
        "tilix" | "lxterminal" => vec![v(&["-t|--title", "{title}"]), v(&["{user}"]), v(&["-e"]), v(&["{command_line}"])],
        "qterminal" | "kgx" => vec![v(&["{user}"]), v(&["-e"]), v(&["{command_line}"])],
        "rio" => vec![v(&["--title-placeholder", "{title}"]), v(&["{user}"]), v(&["-e"]), v(&["{command}"])],
        "xterm" | "uxterm" => vec![v(&["-T", "{title}"]), v(&["{user}"]), v(&["-e"]), v(&["{command}"])],
        _ => vec![v(&["{user}"]), v(&["-e"]), v(&["{command}"])],
    };
    g
}

fn v(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// Общие ключи Windows Terminal: они стоят до подкоманды `new-tab`.
const WT_GLOBAL: &[&str] = &["-w", "--window", "-M", "--maximized", "-F", "--fullscreen", "-f", "--focus", "--pos", "--size"];

/// Имя ключа аргумента: `--title=x` → `--title`; не ключ (значение, `--`) - `None`.
fn arg_key(a: &str) -> Option<&str> {
    (a.starts_with('-') && a != "--").then(|| a.split('=').next().unwrap_or(a))
}

/// Имя программы для `terminal_preset`: `C:/x/wt.exe` → `wt`, `/Applications/WezTerm.app` → `wezterm`.
pub fn terminal_name(path: &str) -> String {
    let p = path.trim_end_matches(['/', '\\']);
    let file = p.rsplit(['/', '\\']).next().unwrap_or(p);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    stem.to_ascii_lowercase()
}

/// Команда одной строкой для терминалов, которые берут её так (`-e "…"`).
fn command_line(command: &[String]) -> String {
    let q = |a: &String| {
        if cfg!(windows) {
            if a.contains(' ') { format!("\"{a}\"") } else { a.clone() }
        } else {
            format!("'{}'", a.replace('\'', "'\\''"))
        }
    };
    command.iter().map(q).collect::<Vec<_>>().join(" ")
}

/// Аргументы терминала. `{command}` или `{command_line}` в своих аргументах - свой набор целиком;
/// иначе свои аргументы дополняют известные, а их ключи заменяют наши с тем же ключом.
pub fn terminal_line(t: &Term, title: &str, command: &[String]) -> Vec<String> {
    let name = terminal_name(&t.path);
    // окно машины: имя по первому слову заголовка (trc-машина или кластер)
    let first = title.split(' ').next().unwrap_or(title);
    let key = if first.starts_with("trc-") { first.to_string() } else { format!("trc-k-{first}") };
    let full = t.args.iter().any(|a| a == "{command}" || a == "{command_line}");
    let groups: Vec<Vec<String>> = if full { t.args.iter().map(|a| vec![a.clone()]).collect() } else { terminal_preset(&name, &t.tabs, &key) };
    // свои аргументы: ключ со значениями до следующего ключа
    let mut chunks: Vec<Vec<String>> = Vec::new();
    if !full {
        for a in &t.args {
            match chunks.last_mut() {
                Some(c) if arg_key(a).is_none() => c.push(a.clone()),
                _ => chunks.push(vec![a.clone()]),
            }
        }
    }
    let user_keys: Vec<&str> = chunks.iter().filter_map(|c| arg_key(&c[0])).collect();
    let has_global = groups.iter().any(|g| g[0] == "{global}");
    let is_global = |c: &Vec<String>| has_global && arg_key(&c[0]).is_some_and(|k| WT_GLOBAL.contains(&k));
    let mut out = Vec::new();
    for g in &groups {
        match g[0].as_str() {
            "{command}" => out.extend(command.iter().cloned()),
            "{command_line}" => out.push(command_line(command)),
            "{user}" => out.extend(chunks.iter().filter(|c| !is_global(c)).flatten().cloned()),
            "{global}" => out.extend(chunks.iter().filter(|c| is_global(c)).flatten().cloned()),
            first => {
                let aliases: Vec<&str> = first.split('|').collect();
                if aliases.iter().filter_map(|a| arg_key(a)).any(|k| user_keys.contains(&k)) {
                    continue;
                }
                out.push(aliases[0].replace("{title}", title));
                out.extend(g[1..].iter().map(|x| x.replace("{title}", title)));
            }
        }
    }
    out
}

/// Аргументы команды с переменными окружения впереди: `env -u ИМЯ ИМЯ=значение программа …`. Окно
/// терминала на macOS и Linux запускает команду своей оболочкой, а не нашим процессом, поэтому
/// окружение передаётся так.
#[cfg(unix)]
fn with_env(args: &[String], set: &[(&str, String)], unset: &[&str]) -> Vec<String> {
    if set.is_empty() && unset.is_empty() {
        return args.to_vec();
    }
    let mut a = vec!["env".to_string()];
    for k in unset {
        a.push("-u".into());
        a.push(k.to_string());
    }
    for (k, v) in set {
        a.push(format!("{k}={v}"));
    }
    a.extend(args.iter().cloned());
    a
}

/// Окно терминала с командой; окно остаётся открытым после её завершения, чтобы ошибка была видна.
/// `args` - программа и её аргументы; ничего из них не проходит через оболочку этого компьютера,
/// кроме Windows, где строка собирается для cmd.exe и каждый аргумент берётся в кавычки.
/// `set` и `unset` - переменные окружения команды.
#[cfg(windows)]
pub fn terminal_env(title: &str, args: &[String], set: &[(&str, String)], unset: &[&str]) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    // аргументы проверены при загрузке настроек: кавычек и знаков процента в них нет
    let line: String = args.iter().map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(" ");
    // cmd /k оставляет окно открытым; CREATE_NEW_CONSOLE даёт программе без консоли своё окно
    let mut cmd = Command::new("cmd.exe");
    for k in unset {
        cmd.env_remove(k);
    }
    for (k, v) in set {
        cmd.env(k, v);
    }
    if let Some(t) = chosen_terminal() {
        let term = t.path.clone();
        // в чужой терминал команда идёт файлом .cmd: его аргументы терминал разбирает по-своему, а
        // вкладка Windows Terminal берёт окружение своего окна, а не наше
        let mut bat = format!("@title {title}\r\n");
        for k in unset {
            bat += &format!("@set \"{k}=\"\r\n");
        }
        for (k, v) in set {
            bat += &format!("@set \"{k}={v}\"\r\n");
        }
        bat += &format!("@{line}\r\n");
        let name = terminal_name(&term);
        // PuTTY и KiTTY - сами клиенты SSH: чужую команду они не выполняют
        if matches!(name.as_str(), "putty" | "kitty" | "kitty_portable") {
            return Err(std::io::Error::other(crate::lang::t("platform.ssh_client_not_a_terminal")));
        }
        let file = term_file("cmd", &bat)?;
        // полный путь: терминалы (WezTerm, ConEmu) открывают окно в своей папке, а не в нашей.
        // shortcut: путь с & ^ ( ) в имени пользователя cmd разберёт неверно; если встретится - короткие имена 8.3
        let command = vec!["cmd.exe".to_string(), "/k".into(), file.to_string_lossy().into_owned()];
        let args = terminal_line(&t, title, &command);
        let mut c = Command::new(&term);
        if name.starts_with("wezterm") {
            // wezterm.exe лишь передаёт запуск wezterm-gui.exe рядом с собой (и даёт мелькнуть консоли)
            let gui = Path::new(&term).with_file_name("wezterm-gui.exe");
            if gui.is_file() {
                c = Command::new(gui);
            }
            // уже открытый WezTerm ищется по имени сокета без пути - от текущей папки; без этого
            // каждый запуск - новый экземпляр. shortcut: папка - как у WezTerm без своей runtime-папки,
            // проверено только по исходникам; если вкладки всё ещё не собираются - смотреть WEZTERM_LOG
            let home = std::env::var("USERPROFILE").unwrap_or_default();
            let dir = Path::new(&home).join(".local").join("share").join("wezterm");
            if dir.is_dir() {
                c.current_dir(dir);
            }
        }
        if matches!(name.as_str(), "wt" | "windowsterminal") {
            // «;» у Windows Terminal разделяет команды
            c.args(args.iter().map(|a| a.replace(';', "\\;")));
        } else {
            c.args(&args);
        }
        return c.spawn().map(|_| ());
    }
    cmd.raw_arg(format!("/k \"title {title} & {line}\"")).creation_flags(0x0000_0010).spawn().map(|_| ())
}

#[cfg(target_os = "macos")]
pub fn terminal_env(title: &str, args: &[String], set: &[(&str, String)], unset: &[&str]) -> std::io::Result<()> {
    let args = with_env(args, set, unset);
    let quoted: String = args.iter().map(|a| format!("'{}'", a.replace('\'', "'\\''"))).collect::<Vec<_>>().join(" ");
    if let Some(t) = chosen_terminal() {
        let term = t.path.clone();
        let name = terminal_name(&term);
        let run = format!("{quoted}; echo; exec \"${{SHELL:-sh}}\"");
        if name.starts_with("iterm") && t.args.is_empty() {
            // iTerm2: AppleScript; команда - файлом, набранным в оболочке новой вкладки
            let file = term_file("command", &format!("#!/bin/sh\n{run}\n"))?;
            let line = format!("exec /bin/sh '{}'", file.display().to_string().replace('\'', "'\\''"));
            let key = title.split(' ').next().unwrap_or(title).to_string();
            iterm(key, line, t.tabs.clone());
            return Ok(());
        }
        if name != "terminal" {
            let command = vec!["sh".to_string(), "-c".into(), run];
            let a = terminal_line(&t, title, &command);
            // программа .app запускается через open, её аргументы - после --args
            return if term.trim_end_matches('/').ends_with(".app") {
                Command::new("open").arg("-na").arg(&term).arg("--args").args(&a).spawn().map(|_| ())
            } else {
                Command::new(&term).args(&a).spawn().map(|_| ())
            };
        }
    }
    let script = "on run argv\ntell application \"Terminal\"\nactivate\ndo script (item 1 of argv)\nend tell\nend run";
    Command::new("osascript").args(["-e", script, &quoted]).spawn().map(|_| ())
}

/// Окна iTerm2 машин, которые открыла эта программа: имя окна (машина) → id окна.
#[cfg(target_os = "macos")]
static ITERM_WINDOWS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Вкладка iTerm2 с командой `line`: в окне машины (`machine`), в текущем окне (`one`) или в новом
/// окне (`off`). Ответ (id окна) ждём в своей нити, чтобы меню не замирало.
#[cfg(target_os = "macos")]
fn iterm(key: String, line: String, tabs: String) {
    const SCRIPT: &str = r#"on run argv
set wid to item 1 of argv
set cmdline to item 2 of argv
set mode to item 3 of argv
tell application "iTerm2"
activate
set w to missing value
if mode is "one" and (count of windows) > 0 then set w to current window
if mode is "machine" and wid is not "" then
repeat with x in windows
if (id of x as text) is wid then set w to x
end repeat
end if
if w is missing value then
set w to (create window with default profile)
set s to current session of w
else
tell w to set t to (create tab with default profile)
set s to current session of t
end if
tell s to write text cmdline
return id of w as text
end tell
end run"#;
    std::thread::spawn(move || {
        let known = ITERM_WINDOWS.lock().ok().and_then(|g| g.iter().find(|(k, _)| *k == key).map(|(_, id)| id.clone())).unwrap_or_default();
        let Ok(out) = Command::new("osascript").args(["-e", SCRIPT, &known, &line, &tabs]).output() else { return };
        let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !id.is_empty() {
            if let Ok(mut g) = ITERM_WINDOWS.lock() {
                g.retain(|(k, _)| *k != key);
                g.push((key, id));
            }
        }
        // shortcut: отказ iTerm2 (нет разрешения на управление) молча теряется; при жалобах - уведомлением
    });
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn terminal_env(title: &str, args: &[String], set: &[(&str, String)], unset: &[&str]) -> std::io::Result<()> {
    let args = with_env(args, set, unset);
    // после команды - обычная оболочка, чтобы окно не закрылось вместе с ошибкой
    let quoted: String = args.iter().map(|a| format!("'{}'", a.replace('\'', "'\\''"))).collect::<Vec<_>>().join(" ");
    let run = format!("{quoted}; echo; exec \"${{SHELL:-sh}}\"");
    if let Some(t) = chosen_terminal() {
        let command = vec!["sh".to_string(), "-c".into(), run];
        return Command::new(&t.path).args(terminal_line(&t, title, &command)).spawn().map(|_| ());
    }
    let tries: [(&str, Vec<&str>); 6] = [
        ("x-terminal-emulator", vec!["-e", "sh", "-c", &run]),
        ("gnome-terminal", vec!["--title", title, "--", "sh", "-c", &run]),
        ("konsole", vec!["-e", "sh", "-c", &run]),
        ("xfce4-terminal", vec!["--title", title, "-x", "sh", "-c", &run]),
        ("kitty", vec!["sh", "-c", &run]),
        ("xterm", vec!["-T", title, "-e", "sh", "-c", &run]),
    ];
    let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, crate::lang::t("platform.no_terminal_program_found"));
    for (exe, a) in tries {
        match Command::new(exe).args(&a).spawn() {
            Ok(_) => return Ok(()),
            Err(e) => last = e,
        }
    }
    Err(last)
}

// ---------------------------------------------------------------- открыть ссылку или файл

/// Открывает ссылку в браузере по умолчанию (или файл - в программе по умолчанию).
pub fn open(target: &str) -> std::io::Result<()> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("rundll32.exe");
        c.args(["url.dll,FileProtocolHandler", target]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(target);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(target);
        c
    };
    cmd.spawn().map(|_| ())
}

/// Запускает программу этого компьютера из «Быстрых ссылок»; рабочая папка - папка программы.
pub fn launch(path: &str, args: &str) -> std::io::Result<()> {
    let dir = Path::new(path).parent().filter(|d| d.is_dir()).map(Path::to_path_buf).unwrap_or_else(std::env::temp_dir);
    let mut cmd = if cfg!(windows) && !args.is_empty() {
        // параметры передаются только самой программе: оболочка их ярлыку не передаёт
        if !path.to_ascii_lowercase().ends_with(".exe") {
            return Err(std::io::Error::other(crate::lang::t("app.launch_parameters_need_exe")));
        }
        #[allow(unused_mut)]
        let mut c = Command::new(path);
        // строка как в командной строке Windows, без своих кавычек поверх
        #[cfg(windows)]
        std::os::windows::process::CommandExt::raw_arg(&mut c, args);
        c
    } else if cfg!(windows) {
        // через оболочку: так запускаются и .exe, и ярлыки .lnk
        let mut c = Command::new("rundll32.exe");
        c.args(["url.dll,FileProtocolHandler", path]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(path);
        if !args.is_empty() {
            c.arg("--args").args(split_args(args));
        }
        c
    } else if path.ends_with(".desktop") {
        let mut c = Command::new("gio");
        c.arg("launch").arg(path);
        c
    } else {
        // xdg-open программы не запускает, а открывает как файлы
        let mut c = Command::new(path);
        c.args(split_args(args));
        c
    };
    let mut child = cmd.current_dir(dir).stdin(std::process::Stdio::null()).spawn()?;
    // на Linux программа - прямой потомок значка: дождаться, чтобы после неё не висел зомби
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Строка параметров -> аргументы без оболочки: пробелы делят, двойные кавычки склеивают.
pub fn split_args(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for ch in s.chars() {
        match ch {
            '"' => (quoted, any) = (!quoted, true),
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// Открывает текстовый файл для правки.
pub fn edit(file: &Path, editor: &str) -> std::io::Result<()> {
    if !editor.is_empty() {
        // свой редактор из настроек; на macOS программа - это папка .app, её открывает система
        return if cfg!(target_os = "macos") && editor.ends_with(".app") {
            Command::new("open").arg("-a").arg(editor).arg(file).spawn().map(|_| ())
        } else {
            Command::new(editor).arg(file).spawn().map(|_| ())
        };
    }
    if cfg!(windows) {
        Command::new("notepad.exe").arg(file).spawn().map(|_| ())
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg("-t").arg(file).spawn().map(|_| ())
    } else {
        Command::new("xdg-open").arg(file).spawn().map(|_| ())
    }
}

// ---------------------------------------------------------------- браузер для прокси

pub struct Browser {
    pub exe: PathBuf,
    pub firefox: bool,
}

fn is_firefox(p: &Path) -> bool {
    p.file_stem().map(|s| s.to_string_lossy().to_lowercase().contains("firefox")).unwrap_or(false)
}

/// Браузер для туннеля-прокси: указанный в настройках, а без него - первый найденный.
pub fn browser(preferred: &str) -> Option<Browser> {
    if !preferred.is_empty() {
        let p = PathBuf::from(preferred);
        return p.is_file().then(|| Browser { firefox: is_firefox(&p), exe: p });
    }
    let mut found: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        let roots: Vec<String> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "LOCALAPPDATA"].iter().filter_map(|v| std::env::var(v).ok()).collect();
        for rel in [
            "Google\\Chrome\\Application\\chrome.exe",
            "Microsoft\\Edge\\Application\\msedge.exe",
            "BraveSoftware\\Brave-Browser\\Application\\brave.exe",
            "Chromium\\Application\\chrome.exe",
            "Vivaldi\\Application\\vivaldi.exe",
            "Mozilla Firefox\\firefox.exe",
        ] {
            found.extend(roots.iter().map(|r| PathBuf::from(r).join(rel)));
        }
    } else if cfg!(target_os = "macos") {
        for app in ["Google Chrome", "Microsoft Edge", "Brave Browser", "Chromium", "Vivaldi", "Firefox"] {
            let bin = if app == "Firefox" { "firefox" } else { app };
            found.push(PathBuf::from(format!("/Applications/{app}.app/Contents/MacOS/{bin}")));
        }
    } else {
        let dirs: Vec<PathBuf> = std::env::var("PATH").unwrap_or_default().split(':').map(PathBuf::from).collect();
        for exe in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge", "brave-browser", "vivaldi", "firefox"] {
            found.extend(dirs.iter().map(|d| d.join(exe)));
        }
    }
    found.into_iter().find(|p| p.is_file()).map(|p| Browser { firefox: is_firefox(&p), exe: p })
}

/// Папка с текстами, которые можно править без пересборки: lang рядом с программой, а на macOS -
/// в Resources внутри .app.
pub fn lang_dir() -> PathBuf {
    let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())).unwrap_or_default();
    #[cfg(target_os = "macos")]
    if dir.join("../Resources/lang").is_dir() {
        return dir.join("../Resources/lang");
    }
    dir.join("lang")
}

/// Папка, где лежит программа (её открывает пункт меню): рядом с исполняемым файлом, а на macOS -
/// папка, в которой лежит Tray Remote Control.app.
pub fn program_dir() -> PathBuf {
    let dir = own_exe().parent().map(|p| p.to_path_buf()).unwrap_or_default();
    #[cfg(target_os = "macos")]
    if let Some(app) = dir.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")) {
        return app.parent().map(|p| p.to_path_buf()).unwrap_or(dir);
    }
    dir
}

// ---------------------------------------------------------------- автозапуск

fn own_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

#[cfg(windows)]
const RUN_KEY: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";

#[cfg(windows)]
pub fn autostart_enabled() -> bool {
    let mut cmd = Command::new("reg.exe");
    cmd.args(["query", RUN_KEY, "/v", "TrayRemoteControl"]);
    crate::ssh::quiet(&mut cmd).output().map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains(&own_exe().display().to_string().to_lowercase())).unwrap_or(false)
}

#[cfg(windows)]
pub fn set_autostart(on: bool) -> std::io::Result<()> {
    let mut cmd = Command::new("reg.exe");
    if on {
        cmd.args(["add", RUN_KEY, "/v", "TrayRemoteControl", "/t", "REG_SZ", "/d", &format!("\"{}\"", own_exe().display()), "/f"]);
    } else {
        cmd.args(["delete", RUN_KEY, "/v", "TrayRemoteControl", "/f"]);
    }
    crate::ssh::quiet(&mut cmd).status().map(|_| ())
}

#[cfg(not(windows))]
fn autostart_file() -> PathBuf {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    if cfg!(target_os = "macos") {
        home.join("Library/LaunchAgents/io.github.sultanov-solutions.tray-remote-control.plist")
    } else {
        std::env::var("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|_| home.join(".config")).join("autostart/tray-remote-control.desktop")
    }
}

#[cfg(not(windows))]
pub fn autostart_enabled() -> bool {
    std::fs::read_to_string(autostart_file()).map(|t| t.contains(&own_exe().display().to_string())).unwrap_or(false)
}

#[cfg(not(windows))]
pub fn set_autostart(on: bool) -> std::io::Result<()> {
    let file = autostart_file();
    if !on {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let exe = own_exe().display().to_string();
    let text = if cfg!(target_os = "macos") {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>io.github.sultanov-solutions.tray-remote-control</string>\n<key>ProgramArguments</key><array><string>{exe}</string></array>\n<key>RunAtLoad</key><true/>\n</dict></plist>\n"
        )
    } else {
        format!("[Desktop Entry]\nType=Application\nName=Tray Remote Control\nExec=\"{exe}\"\nX-GNOME-Autostart-enabled=true\n")
    };
    std::fs::write(file, text)
}

// ---------------------------------------------------------------- одна копия

/// `false` - программа уже запущена. Пока значение живо, вторая копия не стартует.
#[cfg(windows)]
pub fn single_instance() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = "TrayRemoteControl_single_instance\0".encode_utf16().collect();
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS // дескриптор не закрываем: он держит имя до конца работы
    }
}

#[cfg(not(windows))]
pub fn single_instance() -> bool {
    // файл с номером процесса: если тот процесс жив - мы вторые
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let file = PathBuf::from(dir).join(format!("trc-{}.pid", std::env::var("USER").unwrap_or_default()));
    if let Ok(pid) = std::fs::read_to_string(&file) {
        let pid = pid.trim();
        if !pid.is_empty() && pid != std::process::id().to_string() && Command::new("kill").args(["-0", pid]).status().map(|s| s.success()).unwrap_or(false) {
            return false;
        }
    }
    std::fs::write(&file, std::process::id().to_string()).is_ok()
}

// ---------------------------------------------------------------- дочерние процессы

/// Привязывает процесс туннеля к жизни программы. На Windows это «задание», которое система закрывает
/// вместе с программой, как бы та ни завершилась; иначе осиротевший ssh держал бы локальный порт.
#[cfg(windows)]
pub fn tie_to_us(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::*;
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(h, JobObjectExtendedLimitInformation, &info as *const _ as *const _, std::mem::size_of_val(&info) as u32);
        h as usize
    });
    unsafe {
        AssignProcessToJobObject(job as _, child.as_raw_handle() as _);
    }
}

/// На Linux и macOS туннели закрываются при выходе из программы; отдельной привязки пока нет.
#[cfg(not(windows))]
pub fn tie_to_us(_child: &Child) {}

// ---------------------------------------------------------------- где лежат настройки

/// Файл настроек: `tray-remote-control.json` рядом с программой, если он там есть (переносной вариант),
/// иначе - в папке настроек пользователя.
pub fn config_file() -> PathBuf {
    let beside = own_exe().with_file_name("tray-remote-control.json");
    if beside.is_file() {
        return beside;
    }
    let dir = if cfg!(windows) {
        PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("TrayRemoteControl")
    } else if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Application Support/TrayRemoteControl")
    } else {
        std::env::var("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config")).join("tray-remote-control")
    };
    let _ = std::fs::create_dir_all(&dir);
    dir.join("tray-remote-control.json")
}

// ---------------------------------------------------------------- время

/// Местное время «ЧЧ:ММ:СС» для строки «Проверено в …».
#[cfg(windows)]
pub fn clock() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

/// Дата и время для журнала: 2026-12-11 17:05:01.
#[cfg(windows)]
pub fn stamp() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

#[cfg(not(windows))]
pub fn clock() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// Дата и время для журнала: 2026-12-11 17:05:01.
#[cfg(not(windows))]
pub fn stamp() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

// ---------------------------------------------------------------- PATH на macOS

/// Папки программ, которых нет в коротком PATH: Docker Desktop, Homebrew (Intel и Apple Silicon).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn path_with_extra(path: &str, home: &str) -> String {
    let mut dirs: Vec<String> = path.split(':').filter(|d| !d.is_empty()).map(String::from).collect();
    let mut extra = vec!["/usr/local/bin".to_string(), "/opt/homebrew/bin".to_string()];
    if !home.is_empty() {
        extra.push(format!("{home}/.docker/bin"));
    }
    for dir in extra {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs.join(":")
}

/// Программа, запущенная из Finder или при входе, получает от macOS PATH /usr/bin:/bin:/usr/sbin:/sbin,
/// и `docker` из Docker Desktop не находится: контейнеры этого компьютера молча пропадают из меню.
/// Свои папки пользователя остаются впереди. Вызывать первым делом в main, пока нет других потоков.
pub fn extend_path() {
    #[cfg(target_os = "macos")]
    {
        let path = std::env::var("PATH").unwrap_or_default();
        let home = std::env::var("HOME").unwrap_or_default();
        std::env::set_var("PATH", path_with_extra(&path, &home));
    }
}

// ---------------------------------------------------------------- этот компьютер

/// Сведения об этом компьютере, взятые у самой Windows (без запуска других программ).
#[cfg(windows)]
pub struct Facts {
    pub mem_total: u64,
    pub mem_free: u64,
    pub drive: String,
    pub disk_total: u64,
    pub disk_free: u64,
    pub uptime_s: u64,
    /// Счётчики времени процессора: загрузка - разница между двумя опросами.
    pub cpu_total: u64,
    pub cpu_idle: u64,
}

#[cfg(windows)]
pub fn facts() -> Facts {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows_sys::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let root: Vec<u16> = format!("{drive}\\").encode_utf16().chain(std::iter::once(0)).collect();
    let ticks = |t: &FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    unsafe {
        let mut mem: MEMORYSTATUSEX = std::mem::zeroed();
        mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        GlobalMemoryStatusEx(&mut mem);
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free);
        let (mut idle, mut kernel, mut user): (FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
        GetSystemTimes(&mut idle, &mut kernel, &mut user);
        Facts {
            mem_total: mem.ullTotalPhys,
            mem_free: mem.ullAvailPhys,
            drive,
            disk_total: total,
            disk_free: avail,
            uptime_s: GetTickCount64() / 1000,
            cpu_total: ticks(&kernel) + ticks(&user), // время ядра уже включает простой
            cpu_idle: ticks(&idle),
        }
    }
}

/// Название системы этого компьютера; узнаётся один раз.
#[cfg(windows)]
pub fn os_name() -> String {
    use std::sync::OnceLock;
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/c", "ver"]);
        let text = crate::ssh::quiet(&mut cmd).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        // «Microsoft Windows [Version 10.0.19045.5131]»: Windows 11 - это сборки от 22000
        let build = text.split('.').nth(2).and_then(|x| x.trim().parse::<u32>().ok()).unwrap_or(0);
        match build {
            0 => "Windows".into(),
            b if b >= 22000 => tr!("platform.windows_11_build_b", b = b),
            b => tr!("platform.windows_10_build_b", b = b),
        }
    })
    .clone()
}
