// Экран машины: проверка, есть ли на ней рабочий стол (для пункта меню), и соединение для окна
// «Экран». Всё идёт одним обычным ssh: сценарий src/screen.sh сам находит живой сеанс или заводит
// отдельный стол и дальше по тому же соединению передаёт поток RFB (VNC). Портов нет ни здесь, ни там.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};

const SCRIPT: &str = include_str!("screen.sh");

/// Есть ли на машине рабочий стол: ответ `@@screen`. Без кавычек - требование `ssh::script_args`.
pub const PROBE: &str = "for f in /usr/share/xsessions/*.desktop /usr/share/wayland-sessions/*.desktop; do [ -e $f ] && { echo @@screen; break; }; done; true";

/// Что ответил сценарий до начала потока.
#[derive(Default, Debug, PartialEq)]
pub struct Hello {
    /// `mirror` - живой сеанс X11, `kde` - живой сеанс KDE на Wayland, `desktop` и `kdedesk` - отдельный стол.
    pub kind: String,
    /// Код причины отказа; пусто - поток пошёл.
    pub error: String,
    /// Менеджер пакетов машины - для подсказки, как поставить недостающее.
    pub pm: String,
    /// Столы, которые можно открыть отдельно: имя для сценария и название.
    pub desks: Vec<(String, String)>,
    /// Какой из них открыт.
    pub opened: String,
    /// Чей сеанс на мониторе, если не того, кем входит ssh.
    pub who: String,
    pub log: String,
}

/// Строки `TRC ключ значение` до `TRC go` (или отказа). Остальное - приветствия оболочки - пропускается.
pub fn hello(r: &mut impl BufRead) -> Hello {
    let mut h = Hello::default();
    let mut left = 64 << 10;
    let mut line = Vec::new();
    loop {
        line.clear();
        match r.by_ref().take(left).read_until(b'\n', &mut line) {
            Ok(n) if n > 0 => left -= n as u64,
            _ => break,
        }
        let text = String::from_utf8_lossy(&line);
        let Some(rest) = text.trim_end().strip_prefix("TRC ") else { continue };
        let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
        let value = crate::poll::clean(value, 400);
        match key {
            "go" => return h,
            "kind" => h.kind = value,
            "pm" => h.pm = value,
            "desk" => {
                let (id, name) = value.split_once(' ').unwrap_or((&value, &value));
                if desk_ok(id) && h.desks.len() < 20 {
                    h.desks.push((id.into(), name.into()));
                }
            }
            "opened" => h.opened = value,
            "who" => h.who = value,
            "log" => h.log = value,
            "error" => {
                h.error = value;
                return h;
            }
            _ => {}
        }
    }
    h.error = "closed".into();
    h
}

/// Имя стола идёт в сценарий: только буквы, цифры и `._-`.
fn desk_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Команда установки недостающего пакета; пусто - менеджер пакетов незнаком.
pub fn install(pm: &str, what: &str) -> String {
    let (run, package) = match (pm, what) {
        ("apt-get", "tigervnc") => ("apt-get install", "tigervnc-standalone-server"),
        ("apt-get", p) => ("apt-get install", p),
        ("dnf", "tigervnc") => ("dnf install", "tigervnc-server"),
        ("dnf", p) => ("dnf install", p),
        ("pacman", "xauth") => ("pacman -S", "xorg-xauth"),
        ("pacman", p) => ("pacman -S", p),
        ("zypper", "tigervnc") => ("zypper install", "xorg-x11-Xvnc"),
        ("zypper", p) => ("zypper install", p),
        _ => return String::new(),
    };
    match what {
        "x11vnc" | "tigervnc" | "xauth" | "socat" | "krfb" => format!("sudo {run} {package}"),
        _ => String::new(),
    }
}

/// Запущенный ssh со сценарием на вводе; дальше ввод и вывод - поток RFB.
pub struct Link {
    pub child: Child,
    pub input: ChildStdin,
    pub output: BufReader<std::process::ChildStdout>,
}

pub fn open(ssh_cfg: &Path, alias: &str, mode: &str, desk: &str, again: bool, w: u32, h: u32) -> Result<Link, String> {
    let mut cmd = Command::new(crate::ssh::exe());
    cmd.args(crate::ssh::base_args(ssh_cfg)).arg(alias).arg("sh");
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = crate::ssh::quiet(&mut cmd).spawn().map_err(|e| tr!("app.could_not_start_ssh_e", e = e))?;
    crate::platform::tie_to_us(&child);
    let mut input = child.stdin.take().ok_or("stdin")?;
    let output = BufReader::with_capacity(256 << 10, child.stdout.take().ok_or("stdout")?);
    // размеры чётные и в разумных пределах: их задаёт окно
    let (w, h) = (w.clamp(640, 7680) & !1, h.clamp(400, 4320) & !1);
    let mode = if matches!(mode, "stop" | "desktop") { mode } else { "auto" };
    let desk = if desk_ok(desk) { desk } else { "" };
    // git в Windows мог дать файлу концы строк CRLF - sh на машине их не поймёт
    // номер этого окна (короткий: он входит в путь сокета, а тот ограничен): по нему машина отличает своё же оборванное соединение от другого окна
    static WIN: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
    let win = WIN.get_or_init(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() / 1000) % 1_000_000_000);
    let again = u8::from(again);
    let script = format!("MODE={mode} DESK={desk} AGAIN={again} WIN={win} W={w} H={h}\n{}", SCRIPT.replace('\r', ""));
    input.write_all(script.as_bytes()).and_then(|_| input.flush()).map_err(|e| e.to_string())?;
    Ok(Link { child, input, output })
}
