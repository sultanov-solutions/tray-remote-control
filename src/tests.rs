//! Проверки разбора настроек и ответа машины: то, что защищает командные строки от лишнего.

use crate::config::Config;
use crate::model::{self, MState};
use crate::poll::{self, SvcState};

fn load(json: &str) -> Config {
    crate::lang::pin("ru"); // тесты сверяют русские тексты
    let file = std::env::temp_dir().join(format!("trc-test-{}-{:?}.json", std::process::id(), std::thread::current().id()));
    std::fs::write(&file, json).unwrap();
    let c = Config::load(&file, false);
    let _ = std::fs::remove_file(&file);
    c
}

const GOOD: &str = r#"{
  // комментарий
  "refresh": 5,
  "machines": {
    "dev": {
      "label": "Dev server", "host": "10.0.0.15", "user": "admin", "docker": true,
      "services": {
        "vpn":  { "label": "VPN", "systemctl": "wg-quick@wg0", "iface": "wg0" },
        "mesh": { "label": "Mesh", "systemctl": "netbird", "iface": "wt0", "toggle": { "on": "netbird up", "off": "sudo netbird down" } },
        "dock": "unit:docker"
      },
      "commands": { "hosts": { "label": "Edit hosts", "run": "sudo vi /etc/hosts", "icon": "edit" }, "top": "htop" },
      "tunnels": {
        "admin": { "label": "Admin", "port": 8080, "to": "10.0.5.1:80", "path": "/admin", "requires": ["vpn"] },
        "wiki":  { "label": "Wiki", "type": "socks", "port": 1080, "url": "https://wiki.example.com" }
      }
    },
    "web1": { "host": "10.0.0.21", "user": "deploy", "jump": "dev" },
    "here": { "label": "This computer", "local": true, "docker": true }
  }
}"#;

#[test]
fn good_config_loads() {
    let c = load(GOOD);
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    assert_eq!(c.refresh, 10, "период опроса не короче 10 секунд");
    assert!(c.editor.is_empty());
    let dev = c.machines.iter().find(|m| m.id == "dev").unwrap();
    assert_eq!(dev.commands.len(), 2);
    assert_eq!((dev.commands[0].label.as_str(), dev.commands[0].run.as_str()), ("Edit hosts", "sudo vi /etc/hosts"));
    assert_eq!(dev.commands[1].label, "htop", "короткая запись: название - сама команда");
    assert_eq!((dev.commands[0].icon.as_str(), dev.commands[1].icon.as_str()), ("✎", ">_"), "значок по имени; без имени - терминал");
    let odd_icon = load(r#"{ "local": false, "machines": { "m": { "host": "h", "user": "u", "commands": { "a": { "run": "ls", "icon": "rocket" }, "b": { "run": "ls", "icon": "none" } } } } }"#);
    assert_eq!(odd_icon.problems.len(), 1, "незнакомый значок - замечание: {:?}", odd_icon.problems);
    assert_eq!((odd_icon.machines[0].commands[0].icon.as_str(), odd_icon.machines[0].commands[1].icon.as_str()), (">_", ""));
    for bad in [r#""a": "echo 'x'""#, r#""a": "echo %PATH%""#, r#""a": { "run": "" }"#, r#""a": { "run": "ls", "sudo": true }"#, r#""bad name": "ls""#, r#""a": "ls \\""#] {
        let c = load(&format!(r#"{{ "local": false, "machines": {{ "m": {{ "host": "h", "user": "u", "commands": {{ {bad} }} }} }} }}"#));
        assert!(!c.problems.is_empty() && c.machines[0].commands.is_empty(), "команда должна быть отвергнута: {bad}");
    }
    let odd = load(r#"{ "editor": "C:/no/such/editor.exe", "browser": "bad%path" }"#);
    assert_eq!(odd.problems.len(), 2, "несуществующий редактор и недопустимый путь - замечания: {:?}", odd.problems);
    assert_eq!(c.machines.len(), 3);
    assert!(c.machines[2].local && c.machines[2].docker, "этому компьютеру не нужны host и user");
    assert!(!crate::ssh::build_config(&c, std::path::Path::new("cfg")).contains("trc-here"), "этот компьютер в настройки ssh не попадает");
    let dev = &c.machines[0];
    assert_eq!(dev.services.len(), 3);
    assert_eq!(dev.services[0].on, "{SUDO} systemctl start wg-quick@wg0");
    assert_eq!(dev.services[1].off, "{SUDO} netbird down", "sudo из настроек заменяется меткой");
    assert_eq!(dev.tunnels[0].url, "http://localhost:8080/admin");
    assert_eq!(c.machines[1].jump, "dev");
}

#[test]
fn this_computer_is_there_by_default() {
    let c = load(r#"{ "machines": { "dev": { "host": "h", "user": "u" } } }"#);
    assert_eq!(c.machines.len(), 2);
    assert!(c.machines[0].local && c.machines[0].docker_auto, "этот компьютер идёт первым и сам решает про контейнеры");
    assert_eq!(c.machines[0].label, "Этот компьютер");
    let off = load(r#"{ "local": false, "machines": { "dev": { "host": "h", "user": "u" } } }"#);
    assert_eq!(off.machines.len(), 1, "строка \"local\": false убирает его из меню");
    assert!(off.problems.is_empty(), "{:?}", off.problems);
    let named = load(r#"{ "machines": { "local": { "host": "h", "user": "u" } } }"#);
    assert_eq!(named.machines[0].id, "this-computer", "имя не должно совпасть с машиной из настроек");
    let jump = load(r#"{ "machines": { "a": { "host": "h", "user": "u", "jump": "local" } } }"#);
    assert!(jump.machines[1].jump.is_empty() && !jump.problems.is_empty(), "через этот компьютер входить нельзя");
}

#[test]
fn container_folders_are_found() {
    use crate::poll::{apply_mounts, container_names, containers, host_path};
    // Docker Desktop называет папки компьютера по-своему
    assert_eq!(host_path("/run/desktop/mnt/host/c/Users/me/site", true).as_deref(), Some("C:\\Users\\me\\site"));
    assert_eq!(host_path("/host_mnt/d/work", true).as_deref(), Some("D:\\work"));
    assert_eq!(host_path("/run/desktop/mnt/host/wsl/docker-desktop-bind-mounts/x", true), None, "внутренности виртуальной машины не открыть");
    assert_eq!(host_path("/var/lib/docker/volumes/v/_data", true), None);
    assert_eq!(host_path("/host_mnt/Users/me/site", false).as_deref(), Some("/Users/me/site"));
    assert_eq!(host_path("/home/me/site", false).as_deref(), Some("/home/me/site"));
    assert_eq!(host_path("/home/me/a\"b", false), None);

    let ps = r#"{"Names":"web","Image":"nginx","State":"running","Status":"Up 2 hours"}
{"Names":"db","Image":"mysql","State":"exited","Status":"Exited (0) 1 day ago"}"#;
    assert_eq!(container_names(ps), ["web", "db"]);
    let mut list = containers(&ps.lines().collect::<Vec<_>>());
    let dir = std::env::temp_dir().join(format!("trc-dirs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("one.conf");
    std::fs::write(&file, "x").unwrap();
    let answer = format!("/web\nbind::{}::/var/www\nbind::{}::/etc/one.conf\nvolume::/no/such/volume/_data::/data\n/db\n", dir.display(), file.display());
    apply_mounts(&mut list, &answer);
    let web = list.iter().find(|c| c.name == "web").unwrap();
    assert_eq!(web.dirs.len(), 1, "папка и файл из неё же - один пункт; несуществующий том пропущен: {:?}", web.dirs);
    assert_eq!(web.dirs[0], (dir.display().to_string(), "/var/www".to_string()));
    assert!(list.iter().find(|c| c.name == "db").unwrap().dirs.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remote_folders_and_listing() {
    use crate::files::{name_ok, parse_list, path_ok};
    // ответ машины: папки контейнеров
    let c = load(r#"{ "local": false, "machines": { "dev": { "host": "h", "user": "u", "docker": true } } }"#);
    let answer = "@@host\ndev\n@@cpu\n2\ncpu 1 1 1 1\n0.1 0.1 0.1 1/1 1\n10 10\n@@mem\nMemTotal: 1000 kB\nMemFree: 1 kB\nMemAvailable: 500 kB\n@@disk\nFilesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 1000 500 500 50% /\n@@os\nPRETTY_NAME=\"X\"\n@@conn 1 2 3 4\n@@addr\n@@links\n@@docker\n{\"Names\":\"web\",\"Image\":\"nginx\",\"State\":\"running\",\"Status\":\"Up\"}\n@@rc 0\n@@mounts\n/web\nbind::/srv/sites::/var/www\nbind::/srv/conf/nginx.conf::/etc/nginx/nginx.conf\nvolume::/var/lib/docker/volumes/v/_data::/data\n@@dirs\n/srv/sites\n@@end\n";
    let st = crate::poll::parse(answer, &c.machines[0], None).expect("ответ разобран");
    let web = &st.containers.as_ref().unwrap()[0];
    assert_eq!(web.dirs, [("/srv/sites".to_string(), "/var/www".to_string()), ("/srv/conf".to_string(), "/etc/nginx/nginx.conf".to_string())], "папка как есть, для файла - его папка, том пропущен");
    assert!(crate::poll::script(&c.machines[0]).contains("@@mounts") && crate::ssh::script_args(std::path::Path::new("cfg"), &c.machines[0], &crate::poll::script(&c.machines[0])).is_some());

    // ответ машины: содержимое папки
    let (path, list) = parse_list("/srv/sites\nf\t120\t1765300000.5\tb file.txt\nd\t4096\t1765300001.0\tZeta\nd\t4096\t1\talpha\nN\t0\t0\tbroken\n", "/srv/sites/");
    assert_eq!(path, "/srv/sites");
    assert_eq!(list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["alpha", "Zeta", "b file.txt", "broken"], "папки первыми, дальше по алфавиту");
    assert_eq!((list[2].kind, list[2].size, list[2].mtime), ('f', 120, 1765300000));
    let (_, plain) = parse_list("/x\nsub/\nfile\n", "/x");
    assert_eq!((plain[0].kind, plain[0].name.as_str(), plain[1].kind), ('d', "sub", 'f'), "запасной ответ ls");
    assert!(path_ok("/a b/c") && !path_ok("a/b") && !path_ok("/a\nb"));
    assert!(name_ok("a 'b' $c.txt") && !name_ok("a/b") && !name_ok("..") && !name_ok(""));
}

#[test]
fn dangerous_values_are_rejected() {
    let bad = [
        r#""host": "1.2.3.4 -oProxyCommand=calc", "user": "a""#,
        r#""host": "h", "user": "a b""#,
        r#""host": "h", "user": "u", "services": { "x": { "systemctl": "--version" } }"#,
        r#""host": "h", "user": "u", "services": { "x": { "systemctl": "a", "toggle": { "on": "sh -c 'rm -rf /'", "off": "true" } } }"#,
        r#""host": "h", "user": "u", "services": { "x": { "systemctl": "a", "toggle": { "on": "echo \" & calc", "off": "true" } } }"#,
        r#""host": "h", "user": "u", "services": { "x": { "toggle": { "on": "a", "off": "b" } } }"#,
        r#""host": "h", "user": "u", "tunnels": { "t": { "type": "socks", "port": 80, "url": "https://example.com" } }"#,
        r#""host": "h", "user": "u", "tunnels": { "t": { "port": 5000, "to": "10.0.0.1:80", "url": "http://evil.example.com/" } }"#,
        r#""host": "h", "user": "u", "tunnels": { "t": { "type": "socks", "port": 5001, "url": "https://example.com/\" --flag \"" } }"#,
        r#""host": "h", "user": "u", "tunnels": { "t": { "port": 5002, "to": "10.0.0.1;id:80" } }"#,
        r#""host": "h", "user": "u", "tunnels": { "t": { "port": 5003, "to": "10.0.0.1:80", "path": "/a\" & calc" } }"#,
    ];
    for body in bad {
        let c = load(&format!("{{ \"local\": false, \"machines\": {{ \"m\": {{ {body} }} }} }}"));
        assert!(!c.problems.is_empty(), "должно быть замечание: {body}");
        let m = c.machines.first();
        assert!(m.map(|m| m.services.is_empty() && m.tunnels.is_empty()).unwrap_or(true), "опасная запись не должна пройти: {body}");
    }
    assert!(load("{ \"local\": false, \"machines\": { \"bad name!\": { \"host\": \"h\", \"user\": \"u\" } } }").machines.is_empty());
    assert!(!load("{ \"machines\": { \"a\": { \"host\": \"h\" \"user\": \"u\" } } }").problems.is_empty(), "сломанная разметка - замечание, а не падение");
}

const ANSWER: &str = "@@host
devbox
@@cpu
2
cpu  180598 44 102236 3009975 23956 0 44253 0 0 0
1.96 1.55 1.22 1/778 139325
17603.72 30099.75
@@mem
MemTotal:        8132532 kB
MemFree:          874664 kB
MemAvailable:    4212584 kB
@@disk
Filesystem     1024-blocks     Used Available Capacity Mounted on
/dev/sda2        103017920 42112088  56380884      43% /
@@os
PRETTY_NAME=\"Ubuntu 24.04.5 LTS\"
@@conn 10.0.0.2 64441 10.0.0.15 22
@@addr
1: lo    inet 127.0.0.1/8 scope host lo
2: eth0    inet 10.0.0.15/24 brd 10.0.0.255 scope global eth0
20: wt0    inet 100.96.1.2/16 brd 100.96.255.255 scope global wt0
@@links
eth0
lo
wg0
wt0
@@units
active
active
inactive
@@docker
{\"Names\":\"web\",\"Image\":\"nginx\",\"State\":\"running\",\"Status\":\"Up 5 hours\"}
{\"Names\":\"bad;rm -rf\",\"Image\":\"x\",\"State\":\"running\",\"Status\":\"Up\"}
{\"Names\":\"old\",\"Image\":\"redis\",\"State\":\"exited\",\"Status\":\"Exited (0) 5 weeks ago\"}
@@rc 0
@@end
";

#[test]
fn answer_is_parsed() {
    let c = load(GOOD);
    let dev = &c.machines[0];
    let st = poll::parse(ANSWER, dev, None).expect("ответ должен разобраться");
    assert_eq!(st.name, "devbox");
    assert_eq!(st.cpus, 2);
    assert_eq!(st.os, "Ubuntu 24.04.5 LTS");
    assert_eq!(st.via_iface, "eth0");
    assert_eq!(st.root_used_pct, Some(43));
    assert_eq!(st.services["vpn"].state, SvcState::Starting, "интерфейс есть, адреса нет");
    assert_eq!(st.services["mesh"].state, SvcState::On);
    assert_eq!(st.services["mesh"].ip, "100.96.1.2");
    assert_eq!(st.services["dock"].state, SvcState::Off);
    let names: Vec<&str> = st.containers.as_ref().unwrap().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["web", "old"], "имя с лишними знаками отброшено, работающие идут первыми");
    assert!(poll::parse("Welcome to Ubuntu", dev, None).is_none());
}

#[test]
fn menu_follows_state() {
    let c = load(GOOD);
    let dev = &c.machines[0];
    let here = poll::parse_local_docker(0, "{\"Names\":\"db\",\"Image\":\"postgres\",\"State\":\"running\",\"Status\":\"Up 2 hours\"}\n", "");
    let mut states = vec![
        MState { answered: true, status: poll::parse(ANSWER, dev, None), ..Default::default() },
        MState::default(),
        MState { answered: true, status: Some(here), ..Default::default() },
    ];
    let mut text = String::new();
    model::dump(&model::build(&c, &states, &[], &[], false), 0, &mut text);
    assert!(text.contains("Dev server · devbox — работает"), "{text}");
    assert!(text.contains("Admin: открыть страницу  (сначала включите: VPN)  [недоступно]"), "{text}");
    assert!(text.contains("Mesh: включён (100.96.1.2)  →  выключить…"), "{text}");
    assert!(text.contains("Контейнеры Docker: работает 1 из 2"), "{text}");
    assert_eq!(model::badge(&c, &states).1, ".", "вторая машина ещё не ответила");
    states[1].answered = true;
    states[1].error = "машина не отвечает".into();
    assert_eq!(model::badge(&c, &states).1, "2");
    assert!(text.contains("[This computer — работает]") && text.contains("Этот компьютер, без SSH"), "{text}");
    assert!(text.contains("<m:2:ctr:stop:db>") && !text.contains("<m:2:stop>") && !text.contains("<m:2:term>"), "{text}");
    assert_eq!(poll::parse_local_docker(-1, "", "").docker_error, "docker на этом компьютере не найден");
    assert_eq!(model::cores(1), "1 ядро");
    assert_eq!(model::cores(3), "3 ядра");
    assert_eq!(model::cores(11), "11 ядер");
    assert_eq!(model::num(3.0), "3");
    assert_eq!(model::num(3.84), "3,8");
}

#[test]
fn names_from_machines_stay_in_their_folder() {
    use crate::files::{inside, local_name_ok};
    use std::path::Path;
    for good in ["a.txt", "папка $x", "-n.txt", ".env", "a 'b'"] {
        assert!(local_name_ok(good), "{good}");
    }
    for bad in ["COM¹", "conin$", "CONOUT$.txt", "D:", "C:x", "a:b", "..\\..\\x", "a\\b", "x?", "con", "CON.txt", "lpt1", "name.", "name ", "..", ".", "", "a/b"] {
        assert!(!local_name_ok(bad), "{bad}");
    }
    assert_eq!(inside(Path::new("./sub/f.txt")).unwrap(), Path::new("sub").join("f.txt"));
    assert_eq!(inside(Path::new("./")).unwrap(), Path::new(""));
    for bad in ["./../x", "/x", "./sub/../../x", "./C:/Users/x", "./a\\..\\..\\x", "./con"] {
        assert!(inside(Path::new(bad)).is_none(), "{bad}");
    }
}

#[test]
fn language_pairs() {
    crate::lang::pin("ru");
    let n = 5;
    assert_eq!(tr!("{n} машин", "{n} machines"), "5 машин");
    assert_eq!(tr!("{} из {}", "{} of {}", 1, 2), "1 из 2");
    assert_eq!(crate::lang::t("да", "yes"), "да");
}

/// Поток tar с машины, которой нельзя доверять: распаковка не выходит за пределы папки.
#[test]
fn hostile_folder_stream_stays_inside() {
    fn entry(out: &mut Vec<u8>, path: &str, kind: tar::EntryType, link: &str, body: &[u8]) {
        let mut h = tar::Header::new_gnu();
        h.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
        h.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
        h.set_entry_type(kind);
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        out.extend_from_slice(h.as_bytes());
        out.extend_from_slice(body);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    use tar::EntryType::{Directory, Link, Regular, Symlink};
    let mut t = Vec::new();
    entry(&mut t, "./", Directory, "", b"");
    entry(&mut t, "./ok.txt", Regular, "", b"hello");
    entry(&mut t, "./../evil.txt", Regular, "", b"x");
    entry(&mut t, "./sub/again.txt", Link, "./ok.txt", b"");
    entry(&mut t, "./outside.txt", Link, "./../../etc/passwd", b"");
    entry(&mut t, "./s", Symlink, "/etc", b"");
    entry(&mut t, "./con", Regular, "", b"x");
    entry(&mut t, "./a:b", Regular, "", b"x");
    entry(&mut t, "./sub/../../x.txt", Regular, "", b"x");
    entry(&mut t, "/abs.txt", Regular, "", b"x");
    t.extend_from_slice(&[0u8; 1024]);

    let base = std::env::temp_dir().join(format!("trc-unpack-{}", std::process::id()));
    let dest = base.join("top");
    std::fs::create_dir_all(&dest).unwrap();
    let mut tree = crate::files::Tree::default();
    let broken = crate::files::unpack(&t[..], &dest, &mut tree);
    let read = |p: &std::path::Path| std::fs::read_to_string(p).ok();
    assert_eq!(broken, "");
    assert_eq!(read(&dest.join("ok.txt")).as_deref(), Some("hello"));
    assert_eq!(read(&dest.join("sub").join("again.txt")).as_deref(), Some("hello"), "второе имя файла - копией");
    assert_eq!((tree.files, tree.skipped), (2, 7), "{tree:?}");
    assert!(!base.join("evil.txt").exists() && !dest.join("s").exists() && !dest.join("outside.txt").exists());
    let mut names: Vec<String> = std::fs::read_dir(&dest).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["ok.txt", "sub"]);
    let _ = std::fs::remove_dir_all(&base);

    // служебная запись в гигабайт: поток обрывается на заголовке, память не тратится
    let mut huge = Vec::new();
    entry(&mut huge, "././@LongLink", tar::EntryType::GNULongName, "", b"");
    let size = format!("{:011o}", 3u64 << 30);
    huge[124..135].copy_from_slice(size.as_bytes());
    let mut h = tar::Header::from_byte_slice(&huge[..512]).clone();
    h.set_cksum();
    huge[..512].copy_from_slice(h.as_bytes());
    std::fs::create_dir_all(&dest).unwrap();
    let mut tree = crate::files::Tree::default();
    let broken = crate::files::unpack(&huge[..], &dest, &mut tree);
    assert!(!broken.is_empty() && tree.files == 0, "огромная служебная запись должна остановить поток: {broken:?}");

    // размер больше 64 бит в двоичном виде - подлог, поток останавливается
    let mut forged = Vec::new();
    entry(&mut forged, "./x.txt", Regular, "", b"");
    forged[124] = 0x80;
    forged[125] = 1;
    forged[132..136].copy_from_slice(&[0, 0, 2, 0]);
    let mut h = tar::Header::from_byte_slice(&forged[..512]).clone();
    h.set_cksum();
    forged[..512].copy_from_slice(h.as_bytes());
    let mut tree = crate::files::Tree::default();
    assert!(!crate::files::unpack(&forged[..], &dest, &mut tree).is_empty(), "подлог размера должен остановить поток");
    assert_eq!(crate::files::header_size(&[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0]), Some(512));
    assert_eq!(crate::files::header_size(b"00000001000 "), Some(512));

    // обычное длинное имя (своя служебная запись) проходит
    let mut normal = Vec::new();
    {
        let mut b = tar::Builder::new(&mut normal);
        let long = format!("./{}file.txt", "папка-с-длинным-именем/".repeat(6)); // путь длиннее 100 байт
        let mut hd = tar::Header::new_gnu();
        hd.set_size(2);
        hd.set_mode(0o644);
        b.append_data(&mut hd, &long, &b"ok"[..]).unwrap();
        b.finish().unwrap();
    }
    let mut tree = crate::files::Tree::default();
    assert_eq!(crate::files::unpack(&normal[..], &dest, &mut tree), "");
    assert_eq!(tree.files, 1, "{tree:?}");
    let _ = std::fs::remove_dir_all(&base);
}
