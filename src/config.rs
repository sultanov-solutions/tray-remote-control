//! Файл настроек `tray-remote-control.json`: разбор и проверки - в ядре (`trc_core::config`), здесь
//! чтение файла и образец для первого запуска.

pub use trc_core::config::*;
use std::path::Path;

/// Образец файла настроек для первого запуска.
pub const TEMPLATE: &str = r#"{
  // Настройки Tray Remote Control. После правки перезапустите программу.
  // Строки, которые начинаются с //, - комментарии. Кодировка файла - UTF-8.

  // Период опроса машин, секунд (10-600)
  "refresh": 30,

  // Язык интерфейса: "auto" - как в системе, "ru" или "en"
  // "language": "auto",

  // Редактор для правки этого файла руками (пункт меню «Открыть файл настроек в редакторе»):
  // полный путь к программе. Не задан - редактор системы.
  // "editor": "C:/Program Files/Sublime Text/sublime_text.exe",

  // Ключи SSH: имя и путь к файлу. У машины в identity указывается имя ключа отсюда.
  "keys": {
    // "work": "~/.ssh/id_ed25519"
  },

  // Машины. Обязательны только host и user. Образец (уберите // и подставьте своё):
  //
  //  "dev": {
  //    "label": "Сервер разработки",
  //    "host": "192.168.1.50",
  //    "user": "ivan",
  //    "identity": "work",
  //    "docker": true,
  //    "services": {
  //      "vpn": { "label": "WireGuard", "systemctl": "wg-quick@wg0", "iface": "wg0" },
  //      "mesh": { "label": "NetBird", "systemctl": "netbird", "iface": "wt0",
  //                "toggle": { "on": "netbird up", "off": "netbird down" } }
  //    },
  //    "commands": {
  //      "hosts": { "label": "Править /etc/hosts", "run": "sudo vi /etc/hosts", "icon": "edit" },
  //      "top": "htop"
  //    },
  //    "tunnels": {
  //      "admin": { "label": "Админка", "port": 8080, "to": "10.0.5.1:80", "path": "/admin", "requires": ["vpn"] },
  //      "wiki":  { "label": "Wiki", "type": "socks", "url": "https://wiki.example.com" }
  //    }
  //  },
  //
  //  Машина, до которой этот компьютер сам не достаёт: вход через машину dev
  //  "web1": { "host": "10.0.0.21", "user": "root", "jump": "dev" }
  //
  //  Этот компьютер есть в меню и без записи (контейнеры Docker видны, если docker установлен).
  //  Своя запись нужна, только чтобы его переименовать или настроить (в окне настроек это запись
  //  «Этот компьютер»; службы на нём работают только в Linux):
  //  "local": { "local": true, "label": "Мой ноутбук", "mcp": "read" }
  //  Убрать его из меню совсем - строка  "local": false  рядом с refresh.
  "machines": {
  }

  // Кластеры Kubernetes: поды в меню значка. kubectl входит в программу, kubeconfig только читается.
  //  "clusters": {
  //    "staging": {
  //      "label": "Staging",
  //      "kubeconfig": "C:/Users/ivan/.kube/staging.yaml",
  //      "via": "dev",                                  // ходить к кластеру через машину dev
  //      "namespaces": { "market": ["shop-*"], "payments": [] }   // без этого ключа - все поды
  //    }
  //  }
}
"#;

/// Тот же образец на английском.
pub const TEMPLATE_EN: &str = r#"{
  // Tray Remote Control settings. Restart the program after editing.
  // Lines that start with // are comments. The file encoding is UTF-8.

  // How often the machines are polled, in seconds (10-600)
  "refresh": 30,

  // Interface language: "auto" = system language, "ru" or "en"
  // "language": "auto",

  // Editor used to edit this file by hand (menu item "Open settings file in editor"):
  // full path to the program. If not set, the system editor is used.
  // "editor": "C:/Program Files/Sublime Text/sublime_text.exe",

  // SSH keys: a name and a path to the file. A machine's identity refers to a key name from here.
  "keys": {
    // "work": "~/.ssh/id_ed25519"
  },

  // Machines. Only host and user are required. Example (remove the // and fill in your own):
  //
  //  "dev": {
  //    "label": "Development server",
  //    "host": "192.168.1.50",
  //    "user": "ivan",
  //    "identity": "work",
  //    "docker": true,
  //    "services": {
  //      "vpn": { "label": "WireGuard", "systemctl": "wg-quick@wg0", "iface": "wg0" },
  //      "mesh": { "label": "NetBird", "systemctl": "netbird", "iface": "wt0",
  //                "toggle": { "on": "netbird up", "off": "netbird down" } }
  //    },
  //    "commands": {
  //      "hosts": { "label": "Edit /etc/hosts", "run": "sudo vi /etc/hosts", "icon": "edit" },
  //      "top": "htop"
  //    },
  //    "tunnels": {
  //      "admin": { "label": "Admin panel", "port": 8080, "to": "10.0.5.1:80", "path": "/admin", "requires": ["vpn"] },
  //      "wiki":  { "label": "Wiki", "type": "socks", "url": "https://wiki.example.com" }
  //    }
  //  },
  //
  //  A machine this computer cannot reach by itself: log in through the dev machine
  //  "web1": { "host": "10.0.0.21", "user": "root", "jump": "dev" }
  //
  //  This computer is in the menu even without an entry (Docker containers are shown if docker is installed).
  //  An entry of its own is only needed to rename or configure it (in the settings window it is the
  //  "This computer" entry; services on it work only on Linux):
  //  "local": { "local": true, "label": "My laptop", "mcp": "read" }
  //  To remove it from the menu completely, add the line  "local": false  next to refresh.
  "machines": {
  }

  // Kubernetes clusters: pods in the tray menu. kubectl ships with the program, kubeconfig is only read.
  //  "clusters": {
  //    "staging": {
  //      "label": "Staging",
  //      "kubeconfig": "C:/Users/ivan/.kube/staging.yaml",
  //      "via": "dev",                                  // reach the cluster through the dev machine
  //      "namespaces": { "market": ["shop-*"], "payments": [] }   // without this key - all pods
  //    }
  //  }
}
"#;

/// Читает файл настроек; если его нет и `create` - создаёт файл с образцом. Никогда не падает.
pub fn load(path: &Path, create: bool) -> Config {
    let mut c = Config::default();
    let raw = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            crate::lang::set("auto");
            if create {
                let _ = std::fs::write(path, if crate::lang::ru() { TEMPLATE } else { TEMPLATE_EN });
            }
            "{}".to_string() // настроек ещё нет, но этот компьютер в меню быть должен
        }
        Err(e) => {
            crate::lang::set("auto");
            c.problems.push(tr!("config.the_file_cannot_be_read", e = e));
            c.unreadable = true;
            return c;
        }
    };
    Config::from_text(&raw)
}
