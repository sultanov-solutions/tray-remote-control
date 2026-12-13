//! Что уходит на телефон: текст настроек как есть и отпечатки ключей хостов, которым этот компьютер
//! уже доверяет. Ни к какой машине не подключаемся (ssh-keyscan поверил бы любому ответившему):
//! отпечатки берёт `ssh-keygen -l -F` из обычного known_hosts пользователя.

use crate::{config, ssh};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// ssh-keygen рядом с ssh (в Windows - из папки OpenSSH), иначе из PATH.
fn keygen() -> PathBuf {
    let name = if cfg!(windows) { "ssh-keygen.exe" } else { "ssh-keygen" };
    match ssh::exe().parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(dir) if dir.join(name).is_file() => dir.join(name),
        _ => PathBuf::from(name),
    }
}

/// Отпечатки `SHA256:...` из ответа `ssh-keygen -l -F`: строка `# Host h found: line N[ REVOKED| CA]`, затем
/// `хост ТИП SHA256:xxx`. Есть отозванная запись - хост не берём вовсе; записи центра сертификации
/// (CA) отпечатками хоста не являются.
pub fn fingerprints(out: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut ca = false;
    for line in out.lines() {
        if line.starts_with('#') {
            if line.ends_with("REVOKED") {
                return Vec::new();
            }
            ca = line.ends_with(" CA");
        } else if !ca {
            if let Some(fp) = line.split_whitespace().find(|f| f.starts_with("SHA256:")).filter(|f| f.len() < 100) {
                if !v.iter().any(|x| x == fp) {
                    v.push(fp.to_string());
                }
            }
        }
    }
    v
}

/// Настройки для телефона: без доступа агентов, без путей этого компьютера. Имена ключей остаются
/// (машины ссылаются на них), пути к ним пустеют.
pub fn sanitize(text: &str) -> Result<String, String> {
    let mut v: Value = serde_json::from_str(&config::strip_comments(text.trim_start_matches('\u{feff}')))
        .map_err(|e| tr!("pair.the_settings_file_cannot_be", e = e))?;
    let Some(root) = v.as_object_mut() else { return Err(tr!("pair.the_settings_file_curly_braces")) };
    root.remove("editor");
    root.remove("browser");
    // программы этого компьютера телефону не нужны: и прежним списком, и в «Быстрых ссылках»
    root.remove("programs");
    if let Some(q) = root.get_mut("quick").and_then(Value::as_array_mut) {
        q.retain(Value::is_string);
    }
    if let Some(keys) = root.get_mut("keys").and_then(Value::as_object_mut) {
        keys.values_mut().for_each(|p| *p = json!(""));
    }
    for (section, cluster) in [("machines", false), ("clusters", true)] {
        for entry in root.get_mut(section).and_then(Value::as_object_mut).into_iter().flat_map(|m| m.values_mut()).filter_map(Value::as_object_mut) {
            entry.remove("mcp");
            if cluster {
                entry.remove("kubeconfig");
            } else if entry.get("identity").and_then(Value::as_str).is_some_and(|s| s.contains(['/', '\\', ':', '~'])) {
                // identity задан путём, а не именем ключа - путь чужого компьютера телефону не нужен
                entry.insert("identity".into(), json!(""));
            }
        }
    }
    Ok(v.to_string())
}

/// Открытый текст для `pair::seal`: JSON `{v, settings, hosts, from, created}`; `hosts` - по id машины.
pub fn pair_payload(cfg_file: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(cfg_file).map_err(|e| tr!("pair.the_settings_file_cannot_be_2", e = e))?;
    let settings = sanitize(&text)?;
    let cfg = config::load(cfg_file, false);
    let tool = keygen();
    let mut hosts = Map::new();
    // промежуточные машины - тоже машины из настроек, отдельно их искать не нужно
    for m in cfg.machines.iter().filter(|m| !m.local) {
        // за промежуточной машиной ключ хранится под именем записи (HostKeyAlias в ssh::build_config), без порта
        let name = if !m.jump.is_empty() {
            m.alias()
        } else if m.port == 22 {
            m.host.clone()
        } else {
            format!("[{}]:{}", m.host, m.port)
        };
        let out = ssh::run_program(&tool, &["-l".to_string(), "-F".to_string(), name], Duration::from_secs(10));
        let fps = if out.code == 0 { fingerprints(&out.out) } else { Vec::new() };
        if !fps.is_empty() {
            hosts.insert(m.id.clone(), json!(fps));
        }
    }
    let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Ok(json!({ "v": 1, "settings": settings, "hosts": hosts, "from": crate::update::current_full(), "created": created }).to_string())
}
