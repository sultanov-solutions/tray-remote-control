//! Запуск `ssh`: файл настроек со всеми машинами, выполнение одной команды с таймаутом и перевод
//! ошибок в понятные фразы. Программа сама ничего не слушает - вся связь идёт через системный ssh.

use crate::config::{Config, Machine};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Output {
    /// Код завершения; -1 - не дождались или не запустили.
    pub code: i32,
    pub out: String,
    pub err: String,
}

/// Путь к программе ssh.
pub fn exe() -> PathBuf {
    if cfg!(windows) {
        let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        for sub in ["System32", "Sysnative"] {
            let p = PathBuf::from(&win).join(sub).join("OpenSSH").join("ssh.exe");
            if p.is_file() {
                return p;
            }
        }
        PathBuf::from("ssh.exe")
    } else {
        PathBuf::from("ssh")
    }
}

/// Где лежит наш файл настроек ssh (переписывается при запуске).
pub fn config_path() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir())
    } else if let Ok(x) = std::env::var("XDG_CACHE_HOME") {
        PathBuf::from(x)
    } else {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".cache")
    };
    base.join(if cfg!(windows) { "TrayRemoteControl" } else { "tray-remote-control" }).join("ssh_config")
}

/// Файл настроек ssh со всеми машинами: запись `trc-ИМЯ` на каждую. Адрес, порт, пользователь и
/// ключ живут только здесь, поэтому в командных строках нет ничего, кроме имени записи.
pub fn build_config(c: &Config, file: &std::path::Path) -> String {
    let mut s = String::from("# создано Tray Remote Control из tray-remote-control.json, переписывается при запуске\n");
    for m in c.machines.iter().filter(|m| !m.local) {
        s += &format!("Host {}\n  HostName {}\n  Port {}\n  User {}\n", m.alias(), m.host, m.port, m.user);
        if !m.identity.is_empty() {
            s += &format!("  IdentityFile \"{}\"\n  IdentitiesOnly yes\n", m.identity);
        }
        s += "  StrictHostKeyChecking accept-new\n";
        if !m.jump.is_empty() {
            // адреса за разными промежуточными машинами могут совпадать - ключ хоста запоминается по имени
            s += &format!(
                "  HostKeyAlias {}\n  ProxyCommand \"{}\" -F \"{}\" -o BatchMode=yes -o ConnectTimeout=8 -W %h:%p trc-{}\n",
                m.alias(),
                exe().display(),
                file.display(),
                m.jump
            );
        }
    }
    s
}

/// Записывает файл настроек ssh, если он изменился: его читают идущие в это время ssh.
pub fn write_config(c: &Config) -> std::io::Result<PathBuf> {
    let file = config_path();
    let text = build_config(c, &file);
    if std::fs::read_to_string(&file).map(|old| old == text).unwrap_or(false) {
        return Ok(file);
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&file, text)?;
    Ok(file)
}

/// Общие параметры неинтерактивного вызова: без вопросов, с таймаутом соединения.
fn base_args(cfg_file: &std::path::Path) -> Vec<String> {
    ["-F", &cfg_file.display().to_string(), "-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=2"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// Аргументы ssh для сценария оболочки на машине; `None`, если в сценарии есть кавычки.
pub fn script_args(cfg_file: &std::path::Path, m: &Machine, script: &str) -> Option<Vec<String>> {
    if script.chars().any(|c| "\"'%`\r\n".contains(c)) {
        return None;
    }
    let mut a = base_args(cfg_file);
    a.push(m.alias());
    a.push(format!("sh -c 'export LC_ALL=C; {script}'"));
    Some(a)
}

/// Аргументы ssh для одной готовой команды (её собирает программа из проверенных частей).
pub fn command_args(cfg_file: &std::path::Path, m: &Machine, command: &str) -> Vec<String> {
    let mut a = base_args(cfg_file);
    a.push(m.alias());
    a.push(command.to_string());
    a
}

/// Новый процесс без окна консоли (на Windows иначе при каждом опросе мелькало бы чёрное окно).
pub fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// Запускает ssh и ждёт не дольше `timeout`. Ввод закрыт, вывод и ошибки читаются отдельными
/// потоками, чтобы процесс не завис на заполненном буфере. Не падает.
pub fn run(args: &[String], timeout: Duration) -> Output {
    run_program(&exe(), args, timeout)
}

/// То же для любой программы: так выполняются команды на этом компьютере (локальная машина).
pub fn run_program(program: &std::path::Path, args: &[String], timeout: Duration) -> Output {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match quiet(&mut cmd).spawn() {
        Ok(c) => c,
        Err(e) => return Output { code: -1, out: String::new(), err: format!("не удалось запустить {}: {e}", program.display()) },
    };
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = read(Box::new(child.stdout.take().unwrap()));
    let err = read(Box::new(child.stderr.take().unwrap()));
    let deadline = Instant::now() + timeout;
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(40)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Output { code: -1, out: String::new(), err: format!("нет ответа за {} с", timeout.as_secs()) };
            }
        }
    };
    Output { code, out: out.join().unwrap_or_default(), err: err.join().unwrap_or_default().trim().to_string() }
}

pub fn first_line(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("неизвестная ошибка");
    line.chars().take(160).collect()
}

/// Связь оборвалась уже после входа (а не «соединения и не было»).
pub fn connection_dropped(err: &str) -> bool {
    let e = err.to_lowercase();
    if e.contains("kex_exchange") || e.contains("banner exchange") || e.contains("connect to host") {
        return false;
    }
    e.contains("closed by remote host") || e.contains("connection reset") || e.contains("broken pipe") || e.contains("not responding")
}

/// Перевод ошибки ssh в понятную фразу.
pub fn explain(err: &str) -> String {
    let e = err.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    if has(&["address already in use", "cannot listen to port", "could not request local forwarding"]) {
        "локальный порт занят - возможно, туннель уже открыт другой программой".into()
    } else if has(&["could not resolve hostname"]) {
        "имя не найдено - сеть (VPN) на этом компьютере включена?".into()
    } else if has(&["timed out", "нет ответа", "no route to host", "network is unreachable"]) {
        "машина не отвечает - выключена или недоступна по сети".into()
    } else if has(&["bad permissions", "are too open"]) {
        "ssh не берёт файл ключа: он доступен другим пользователям (закройте к нему доступ)".into()
    } else if has(&["permission denied"]) {
        "ключ SSH не принят (нужен вход по ключу без запроса пароля)".into()
    } else if has(&["host key verification failed", "remote host identification has changed"]) {
        "изменился ключ хоста - проверьте файл known_hosts в папке .ssh".into()
    } else if has(&["connection refused"]) {
        "порт SSH закрыт".into()
    } else if has(&["no such identity", "identity file"]) {
        "не найден файл ключа из настроек".into()
    } else if has(&["no such file", "not found"]) {
        format!("на машине не найдена нужная команда: {}", first_line(err))
    } else {
        first_line(err)
    }
}
