//! Доступ агентов через MCP: общий выключатель и журнал вызовов.
//!
//! Выключатель - отдельный файл рядом со служебными файлами программы, а не ключ в настройках:
//! его переключает пункт меню значка, и сервер MCP проверяет его перед каждым вызовом, так что
//! выключение действует сразу, даже посреди разговора с агентом. В файле записан полный путь к
//! файлу настроек, для которого доступ включён: сервер, запущенный с другим файлом настроек (где
//! кто-то мог раздать себе доступ), выключенным его и видит. Нет файла - доступа нет.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Файл-выключатель.
pub fn switch_file() -> PathBuf {
    crate::ssh::config_path().with_file_name("mcp-enabled")
}

/// Журнал вызовов агентов.
pub fn log_file() -> PathBuf {
    crate::ssh::config_path().with_file_name("agents.log")
}

fn canonical(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok()
}

/// Включён ли доступ агентов для этого файла настроек.
pub fn enabled_for(cfg: &Path) -> bool {
    let on = std::fs::read_to_string(switch_file()).ok().and_then(|s| canonical(Path::new(s.trim())));
    on.is_some() && on == canonical(cfg)
}

/// Включает доступ для этого файла настроек или выключает совсем.
pub fn set_enabled(on: bool, cfg: &Path) -> std::io::Result<()> {
    let f = switch_file();
    if on {
        let path = canonical(cfg).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, crate::lang::t("файл настроек не найден", "the settings file was not found")))?;
        if let Some(dir) = f.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&f, format!("{}\n", path.display()))
    } else {
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// Самый большой журнал; больше - он уходит в agents.log.1 (а тот - в .2, .3).
const MAX_LOG: u64 = 1 << 20;

/// Запись в журнал: время, инструмент, цель, итог, подробности (команда целиком). Управляющие
/// знаки и знаки направления письма убираются: запись остаётся одной честной строкой.
pub fn log(tool: &str, target: &str, outcome: &str, details: &str) {
    let f = log_file();
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&f).map(|m| m.len() > MAX_LOG).unwrap_or(false) {
        let old = |n: u32| f.with_extension(format!("log.{n}"));
        let _ = std::fs::remove_file(old(3));
        let _ = std::fs::rename(old(2), old(3));
        let _ = std::fs::rename(old(1), old(2));
        let _ = std::fs::rename(&f, old(1));
    }
    let one = |s: &str, max: usize| crate::kube::clean_text(&s.replace(['\t', '\n', '\r'], " "), max);
    let line = format!("{}\t{}\t{}\t{}\t{}\n", crate::platform::stamp(), one(tool, 40), one(target, 200), one(outcome, 300), one(details, 9000));
    if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
        let _ = out.write_all(line.as_bytes());
    }
}
