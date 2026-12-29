//! Проверки разбора настроек и ответа машины: то, что защищает командные строки от лишнего.

use crate::config::Config;
use crate::model::{self, MState};
use crate::poll::{self, SvcState};

fn load(json: &str) -> Config {
    crate::lang::pin("ru"); // тесты сверяют русские тексты
    let file = std::env::temp_dir().join(format!("trc-test-{}-{:?}.json", std::process::id(), std::thread::current().id()));
    std::fs::write(&file, json).unwrap();
    let c = crate::config::load(&file, false);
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
    assert!(text.contains("[Dev server · devbox]"), "{text}");
    assert!(text.contains("Admin: открыть страницу  (сначала включите: VPN)  [недоступно]"), "{text}");
    assert!(text.contains("Mesh: включён (100.96.1.2)  →  выключить…"), "{text}");
    assert!(text.contains("Контейнеры Docker: работает 1 из 2"), "{text}");
    assert_eq!(model::badge(&c, &states).1, ".", "вторая машина ещё не ответила");
    states[1].answered = true;
    states[1].error = "машина не отвечает".into();
    assert_eq!(model::badge(&c, &states).1, "2");
    assert!(text.contains("[This computer]") && text.contains("Этот компьютер, без SSH"), "{text}");
    assert!(text.contains("<m:2:ctr:stop:db>") && !text.contains("<m:2:stop>") && !text.contains("<m:2:term>"), "{text}");
    assert_eq!(poll::parse_local_docker(-1, "", "").docker_error, "docker на этом компьютере не найден");
    assert_eq!(model::cores(1), "1 ядро");
    assert_eq!(model::cores(3), "3 ядра");
    assert_eq!(model::cores(11), "11 ядер");
    assert_eq!(model::num(3.0), "3");
    assert_eq!(model::num(3.84), "3,8");
}

#[test]
fn proxy_item_and_socks_without_port() {
    let c = load(GOOD);
    let states = vec![MState { answered: true, status: poll::parse(ANSWER, &c.machines[0], None), ..Default::default() }, MState::default(), MState::default()];
    let dump = |open: &[String], starting: &[String]| {
        let mut t = String::new();
        model::dump(&model::build(&c, &states, open, starting, false), 0, &mut t);
        t
    };
    let t = dump(&[], &[]);
    assert!(t.contains("Прокси: выключен  →  включить") && t.contains("Wiki: открыть в браузере через прокси"), "{t}");
    let t = dump(&["proxy:dev:41080".into()], &[]);
    assert!(t.contains("Прокси: включён (порт 41080)  →  выключить"), "{t}");
    let t = dump(&[], &["proxy:dev".into()]);
    assert!(t.contains("Прокси: включается…"), "{t}");
    let c = load(r#"{ "local": false, "machines": { "m": { "host": "h", "user": "u", "tunnels": {
        "a": { "type": "socks", "url": "https://example.com" },
        "b": { "type": "socks", "port": 80, "url": "https://example.com" },
        "c": { "to": "10.0.0.1:80" } } } } }"#);
    assert_eq!(c.machines[0].tunnels.len(), 1, "{:?}", c.problems);
    assert!(c.machines[0].tunnels[0].socks && c.machines[0].tunnels[0].port == 0);
    assert_eq!(c.problems.len(), 2, "{:?}", c.problems);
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

// ---------------------------------------------------------------- кластеры Kubernetes

#[test]
fn kube_names_and_filters() {
    use crate::kube::{context_ok, glob, label_ok, name_ok, pattern_ok};
    assert!(label_ok("market") && label_ok("kube-system") && !label_ok("-x") && !label_ok("Market") && !label_ok("a_b") && !label_ok(&"a".repeat(64)));
    assert!(name_ok("shop-app-7d9f8-x2k4q") && name_ok("a.b-c") && !name_ok("a..b") && !name_ok("a;rm") && !name_ok("a b") && !name_ok(""));
    assert!(pattern_ok("shop-*") && !pattern_ok("shop market") && !pattern_ok("a'b") && !pattern_ok("A*"));
    assert!(context_ok("admin@staging") && context_ok("arn:aws:eks:eu/x") && !context_ok("a b") && !context_ok("a\"b") && !context_ok("50%"));
    assert!(glob("shop-*", "shop-app-abc"));
    assert!(glob("shop-toolbox-*", "shop-toolbox-1-x"));
    assert!(!glob("shop-toolbox-*", "shop-app-x"));
    assert!(glob("*-queue-*", "imarket-queue-5d-x") && glob("*", "anything") && glob("exact", "exact"));
    assert!(!glob("exact", "exactly") && !glob("a*b", "ac") && glob("a*b*c", "aXbYc"));
}

const PODS: &str = r#"{ "items": [
  { "metadata": { "namespace": "market", "name": "shop-app-7d9f8c6b5-x2k4q", "creationTimestamp": "2026-12-10T12:00:00Z",
      "labels": { "pod-template-hash": "7d9f8c6b5" }, "ownerReferences": [ { "kind": "ReplicaSet", "name": "shop-app-7d9f8c6b5" } ] },
    "spec": { "nodeName": "node-1", "containers": [ { "name": "app" }, { "name": "nginx" } ] },
    "status": { "phase": "Running", "containerStatuses": [
      { "name": "app", "ready": true, "restartCount": 2, "state": { "running": {} } },
      { "name": "nginx", "ready": true, "restartCount": 1, "state": { "running": {} } } ] } },
  { "metadata": { "namespace": "market", "name": "shop-queue-5c4b-abcde", "ownerReferences": [ { "kind": "ReplicaSet", "name": "shop-queue-5c4b" } ],
      "labels": { "pod-template-hash": "5c4b" } },
    "spec": { "containers": [ { "name": "queue" } ] },
    "status": { "phase": "Running", "containerStatuses": [ { "name": "queue", "ready": false, "restartCount": 7, "state": { "waiting": { "reason": "CrashLoopBackOff" } } } ] } },
  { "metadata": { "namespace": "market", "name": "payment-schedule-29949673-q8w2z", "ownerReferences": [ { "kind": "Job", "name": "payment-schedule-29949673" } ] },
    "spec": { "containers": [ { "name": "job" } ] },
    "status": { "phase": "Succeeded", "containerStatuses": [ { "name": "job", "ready": false, "restartCount": 0, "state": { "terminated": { "reason": "Completed", "exitCode": 0 } } } ] } },
  { "metadata": { "namespace": "market", "name": "redis-0", "deletionTimestamp": "2026-12-11T00:00:00Z", "ownerReferences": [ { "kind": "StatefulSet", "name": "redis" } ] },
    "spec": { "containers": [ { "name": "redis" } ] }, "status": { "phase": "Running" } },
  { "metadata": { "namespace": "market", "name": "init-me", "creationTimestamp": "garbage" },
    "spec": { "containers": [ { "name": "c" } ] },
    "status": { "phase": "Pending", "initContainerStatuses": [ { "name": "i0", "state": { "terminated": { "exitCode": 0 } } }, { "name": "i1", "state": { "waiting": { "reason": "PodInitializing" } } } ] } },
  { "metadata": { "namespace": "kube-system", "name": "kube-apiserver-master-1", "ownerReferences": [ { "kind": "Node", "name": "master-1" } ] },
    "spec": { "containers": [ { "name": "kube-apiserver" } ] }, "status": { "phase": "Running", "containerStatuses": [ { "ready": true, "restartCount": 99999999999, "state": { "running": {} } } ] } },
  { "metadata": { "namespace": "market", "name": "evil;rm -rf ~" }, "spec": { "containers": [ { "name": "x" } ] }, "status": { "phase": "Running" } },
  { "metadata": { "namespace": "Bad NS", "name": "ok" }, "spec": {}, "status": {} },
  { "metadata": { "namespace": "market", "name": "odd-container" }, "spec": { "containers": [ { "name": "x'y" }, { "name": "fine" } ] }, "status": { "phase": "Pending" } }
] }"#;

#[test]
fn kube_pods_are_parsed() {
    use crate::kube::{parse_pods, suggestions, Health};
    let pods = parse_pods(PODS).unwrap();
    let get = |n: &str| pods.iter().find(|p| p.name == n).unwrap_or_else(|| panic!("нет пода {n}"));
    // поды с непригодными именами не попадают в список вовсе
    assert!(!pods.iter().any(|p| p.name.contains(';') || p.ns.contains(' ')));
    let app = get("shop-app-7d9f8c6b5-x2k4q");
    assert_eq!((app.status.as_str(), app.ready, app.restarts, app.node.as_str()), ("Running", (2, 2), 3, "node-1"));
    assert_eq!(app.containers, vec!["app", "nginx"]);
    assert_eq!(app.family, "shop-app-*");
    assert_eq!(app.health(), Health::Good);
    assert_eq!(app.created, 1_796_904_000);
    let q = get("shop-queue-5c4b-abcde");
    assert_eq!((q.status.as_str(), q.health()), ("CrashLoopBackOff", Health::Bad));
    assert_eq!(q.family, "shop-queue-*");
    let job = get("payment-schedule-29949673-q8w2z");
    assert_eq!((job.status.as_str(), job.health(), job.family.as_str()), ("Completed", Health::Done, "payment-schedule-*"));
    assert_eq!(get("redis-0").status, "Terminating");
    assert_eq!(get("redis-0").family, "redis-*");
    let init = get("init-me");
    assert_eq!((init.status.as_str(), init.health(), init.created), ("Init:1/2", Health::Wait, 0));
    let api = get("kube-apiserver-master-1");
    assert_eq!((api.family.as_str(), api.restarts), ("kube-apiserver-*", u32::MAX));
    // контейнер с непригодным именем в меню не попадает
    assert_eq!(get("odd-container").containers, vec!["fine"]);
    let s = suggestions(&pods);
    assert!(s.contains(&"shop-app-*".to_string()) && s.contains(&"payment-schedule-*".to_string()));
    // мусор вместо ответа - понятная ошибка, а не паника
    assert!(parse_pods("not json").is_err());
    assert!(parse_pods("{\"items\": 5}").is_err());
    assert!(parse_pods("[]").is_err());
}

#[test]
fn kube_settings_are_checked() {
    let key = std::env::temp_dir().join(format!("trc-kube-{}.yaml", std::process::id()));
    std::fs::write(&key, "apiVersion: v1").unwrap();
    let k = key.display().to_string().replace('\\', "/");
    let c = load(&format!(
        r#"{{ "machines": {{ "jump": {{ "host": "10.0.0.1", "user": "u" }}, "me": {{ "local": true }} }},
        "clusters": {{
          "staging": {{ "label": "Staging", "kubeconfig": "{k}", "via": "jump", "context": "admin@staging",
                        "namespaces": {{ "market": ["shop-*", "shop-*", "BAD", "a;b"], "payments": [], "Bad NS": [], "web": "app-*, worker-*" }} }},
          "all": {{ "kubeconfig": "{k}", "via": "me", "context": "a b" }},
          "nofile": {{ "label": "x" }},
          "bad name!": {{ "kubeconfig": "{k}" }}
        }} }}"#
    ));
    let _ = std::fs::remove_file(&key);
    assert_eq!(c.clusters.len(), 2, "{:?}", c.problems);
    let s = &c.clusters[0];
    assert_eq!((s.label.as_str(), s.via.as_str(), s.context.as_str()), ("Staging", "jump", "admin@staging"));
    let only = s.only.as_ref().unwrap();
    assert_eq!(only[0], ("market".to_string(), vec!["shop-*".to_string()]));
    assert_eq!(only[1], ("payments".to_string(), vec![]));
    assert_eq!(only[2], ("web".to_string(), vec!["app-*".to_string(), "worker-*".to_string()]));
    assert_eq!(only.len(), 3);
    // вход через этот компьютер невозможен, контекст с пробелом не принимается
    let a = &c.clusters[1];
    assert!(a.via.is_empty() && a.context.is_empty() && a.only.is_none());
    let p = c.problems.join("\n");
    for want in ["BAD", "a;b", "Bad NS", "via=me", "context", "nofile", "bad name!"] {
        assert!(p.contains(want), "нет замечания про {want}:\n{p}");
    }
}

#[test]
fn kube_filters_and_menu() {
    use crate::config::Cluster;
    use crate::kube::{parse_pods, proxy_env, wanted};
    let pods = parse_pods(PODS).unwrap();
    let only = |list: &[(&str, &[&str])]| Cluster { id: "s".into(), label: "S".into(), kubeconfig: "k".into(), only: Some(list.iter().map(|(n, p)| (n.to_string(), p.iter().map(|x| x.to_string()).collect())).collect()), ..Default::default() };
    let c = only(&[("market", &["shop-toolbox-*", "shop-queue-*"])]);
    let names: Vec<&str> = pods.iter().filter(|p| wanted(&c, p)).map(|p| p.name.as_str()).collect();
    assert_eq!(names, vec!["shop-queue-5c4b-abcde"]);
    let c = only(&[("kube-system", &[])]);
    assert_eq!(pods.iter().filter(|p| wanted(&c, p)).count(), 1);
    assert!(pods.iter().all(|p| wanted(&Cluster::default(), p)));
    // через машину: прокси задан и исключения пользователя убраны; напрямую - окружение не трогается
    let (set, unset) = proxy_env(Some(41234));
    assert!(set.iter().any(|(k, v)| *k == "HTTPS_PROXY" && v == "socks5://127.0.0.1:41234") && unset.contains(&"NO_PROXY") && unset.contains(&"no_proxy"));
    assert_eq!(proxy_env(None), (vec![], vec![]));

    let mut cfg = load(r#"{ "local": false }"#);
    cfg.clusters.push(Cluster { id: "s".into(), label: "Staging".into(), kubeconfig: "k".into(), ..Default::default() });
    let ks = vec![model::KState { answered: true, answer: Some(crate::kube::Answer { pods: pods.clone(), warnings: vec!["payments: нет прав".into()] }), last_ok: "12:00:00".into(), ..Default::default() }];
    let mut text = String::new();
    model::dump(&model::build_with(&cfg, &[], &ks, &[], &[], false), 0, &mut text);
    assert!(text.contains("[Staging — 7 подов, с ошибкой: 1]"), "{text}");
    assert!(text.contains("[market — 6 подов, с ошибкой: 1]"), "{text}");
    assert!(text.contains("⚠ payments: нет прав"));
    // журнал: у пода с двумя контейнерами - выбор контейнера, у пода с одним - сразу пункт
    assert!(text.contains("<k:0:log:market:shop-app-7d9f8c6b5-x2k4q:nginx>"), "{text}");
    assert!(text.contains("<k:0:log:market:shop-queue-5c4b-abcde:queue>"));
    // пункты меню разбираются обратно ровно на шесть частей
    for line in text.lines().filter(|l| l.contains("<k:")) {
        let id = &line[line.find("<k:").unwrap() + 1..line.len() - 1];
        assert_eq!(id.splitn(6, ':').count(), 6, "{id}");
    }
    let mut empty = String::new();
    let failed = vec![model::KState { answered: true, error: "сервер API не отвечает".into(), ..Default::default() }];
    model::dump(&model::build_with(&cfg, &[], &failed, &[], &[], false), 0, &mut empty);
    assert!(empty.contains("⚠ сервер API не отвечает"));
}

#[test]
fn kube_times_and_errors() {
    use crate::kube::{age, explain, parse_namespaces, parse_time};
    crate::lang::pin("ru");
    assert_eq!(parse_time("1970-01-01T00:00:00Z"), 0);
    assert_eq!(parse_time("2000-03-01T00:00:00Z"), 951_868_800);
    assert_eq!(parse_time("2024-02-29T23:59:59Z"), 1_709_251_199);
    assert_eq!(parse_time("2026-13-01T00:00:00Z"), 0);
    assert_eq!(parse_time("garbage"), 0);
    assert_eq!((age(100, 145), age(0, 5), age(0, 90000), age(1, 1 + 3 * 86400)), ("45s".to_string(), "?".to_string(), "?".to_string(), "3d".to_string()));
    assert_eq!(parse_namespaces("namespace/default\nnamespace/kube-system\nnamespace/BAD x\njunk\n"), vec!["default", "kube-system"]);
    assert!(explain("error: You must be logged in to the server (Unauthorized)").contains("учётные данные"));
    assert!(explain("Error from server (Forbidden): pods is forbidden: User \"x\" cannot list").starts_with("нет прав"));
    assert!(explain("Unable to connect to the server: dial tcp 10.0.0.1:6443: i/o timeout").contains("не отвечает"));
    assert!(explain("error: context \"x\" does not exist").contains("контекст"));
    assert!(explain("proxyconnect tcp: socks connect tcp 127.0.0.1:1->10.0.0.1:6443: unknown error host unreachable").contains("через машину"));
}

#[test]
fn kube_review_fixes() {
    use crate::kube::{clean_text, parse_pods};
    // «родной» sidecar не держит под в Init, неготовый под с законченным контейнером - NotReady,
    // удаляемый, но уже завершённый под - не Terminating
    let pods = parse_pods(r#"{ "items": [
      { "metadata": { "namespace": "a", "name": "with-sidecar" },
        "spec": { "initContainers": [ { "name": "proxy", "restartPolicy": "Always" } ], "containers": [ { "name": "app" } ] },
        "status": { "phase": "Running", "initContainerStatuses": [ { "name": "proxy", "started": true, "ready": true, "state": { "running": {} } } ],
                    "containerStatuses": [ { "name": "app", "ready": true, "state": { "running": {} } } ] } },
      { "metadata": { "namespace": "a", "name": "not-ready" }, "spec": { "containers": [ { "name": "a" }, { "name": "b" } ] },
        "status": { "phase": "Running", "conditions": [ { "type": "Ready", "status": "False" } ],
                    "containerStatuses": [ { "name": "a", "ready": true, "state": { "running": {} } }, { "name": "b", "state": { "terminated": { "reason": "Completed", "exitCode": 0 } } } ] } },
      { "metadata": { "namespace": "a", "name": "done-deleting", "deletionTimestamp": "2026-12-11T00:00:00Z" }, "spec": { "containers": [ { "name": "a" } ] },
        "status": { "phase": "Succeeded", "containerStatuses": [ { "name": "a", "state": { "terminated": { "reason": "Completed", "exitCode": 0 } } } ] } },
      { "metadata": { "namespace": "a", "name": "spoof" }, "spec": { "containers": [ { "name": "a" } ] },
        "status": { "phase": "Pending", "reason": "Ok\u202egnp.exe\u0007" } }
    ] }"#).unwrap();
    let st = |n: &str| pods.iter().find(|p| p.name == n).unwrap().status.clone();
    assert_eq!(st("with-sidecar"), "Running");
    assert_eq!(st("not-ready"), "NotReady");
    assert_eq!(st("done-deleting"), "Completed");
    assert_eq!(st("spoof"), "Okgnp.exe");
    assert_eq!(clean_text("a\u{200f}b\u{2066}c\td", 10), "abcd");
    // kubeconfig - только файл этого компьютера с полным путём
    let c = load(r#"{ "clusters": { "unc": { "kubeconfig": "\\\\evil\\share\\kc.yaml" }, "fwd": { "kubeconfig": "//evil/share/kc.yaml" }, "rel": { "kubeconfig": "kc.yaml" } } }"#);
    assert!(c.clusters.is_empty(), "{:?}", c.clusters);
    assert_eq!(c.problems.iter().filter(|p| p.contains("сетевая папка")).count(), 3, "{:?}", c.problems);
    // непонятный namespaces - не показывать ничего, а не всё
    let k = std::env::temp_dir().join("trc-k.yaml").display().to_string().replace('\\', "/");
    let c = load(&format!(r#"{{ "clusters": {{ "x": {{ "kubeconfig": "{k}", "namespaces": ["market"] }} }} }}"#));
    assert_eq!(c.clusters[0].only, Some(vec![]));
}

#[test]
fn kube_pod_entry() {
    use crate::config::Cluster;
    use crate::files::{pod_script, PodTarget};
    let t = PodTarget { cluster: Cluster { id: "s".into(), kubeconfig: "k".into(), ..Default::default() }, ns: "market".into(), pod: "shop-app-1".into(), container: "app".into(), socks: None };
    // команда в контейнер: всё отдельными аргументами, после -- только то, что выполнит контейнер
    assert_eq!(t.exec_args(false, &["sh", "-c", "x"]), vec!["exec", "-i", "-n", "market", "shop-app-1", "-c", "app", "--", "sh", "-c", "x"]);
    assert_eq!(t.exec_args(true, &["sh"])[1], "-it");
    assert_eq!(t.port(std::path::Path::new("none")), Ok(None));
    let s = pod_script("sh -c 'pwd'");
    assert!(s.starts_with("[ \"$PWD\" = / ] || HOME=\"$PWD\"; export HOME;") && s.ends_with("sh -c 'pwd'"));

    let mut cfg = load(r#"{ "local": false }"#);
    cfg.clusters.push(Cluster { id: "s".into(), label: "S".into(), kubeconfig: "k".into(), ..Default::default() });
    let pods = crate::kube::parse_pods(PODS).unwrap();
    let ks = vec![model::KState { answered: true, answer: Some(crate::kube::Answer { pods, warnings: vec![] }), ..Default::default() }];
    let mut text = String::new();
    model::dump(&model::build_with(&cfg, &[], &ks, &[], &[], false), 0, &mut text);
    // работающий под: консоль и файлы по каждому контейнеру
    assert!(text.contains("<k:0:con:market:shop-app-7d9f8c6b5-x2k4q:app>") && text.contains("<k:0:fil:market:shop-app-7d9f8c6b5-x2k4q:nginx>"), "{text}");
    // законченный под: войти некуда, журнал остаётся
    let line = |id: &str| text.lines().find(|l| l.contains(id)).unwrap_or_else(|| panic!("нет {id}\n{text}")).to_string();
    assert!(line("<k:0:con:market:payment-schedule-29949673-q8w2z:job>").contains("[недоступно]"));
    assert!(!line("<k:0:log:market:payment-schedule-29949673-q8w2z:job>").contains("[недоступно]"));
}

/// Окно файлов через «под»: вместо kubectl - сценарий, который выполняет всё после `--` здесь же.
/// Так проверяется, что сценарии доходят до sh контейнера целыми, со всеми кавычками.
#[cfg(unix)]
#[test]
fn kube_pod_files_end_to_end() {
    use crate::files::{self, PodTarget, Remote};
    use std::os::unix::fs::PermissionsExt;
    let fake = crate::kube::kubectl();
    // рядом и переименованием: файл, который в этот миг выполняет другой тест, Linux переписать не даёт (Text file busy)
    let tmp = fake.with_extension(format!("new-{}", std::process::id()));
    std::fs::write(&tmp, "#!/bin/sh\nwhile [ \"$1\" != \"--\" ]; do shift; done\nshift\nexec \"$@\"\n").unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&tmp, &fake).unwrap();
    let work = std::env::temp_dir().join(format!("trc-pod-{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    let dir = work.display().to_string();
    let r = Remote {
        ssh_cfg: "none".into(),
        alias: "kube-test".into(),
        pod: Some(PodTarget { cluster: crate::config::Cluster { kubeconfig: "k".into(), ..Default::default() }, ns: "a".into(), pod: "p".into(), container: "c".into(), socks: None }),
    };
    files::mkdir(&r, &dir, "папка 'x' $y").unwrap();
    let local = work.join("src.txt");
    std::fs::write(&local, "привет \" ' $HOME").unwrap();
    files::upload(&r, &local, &files::join(&files::join(&dir, "папка 'x' $y"), "a b.txt")).unwrap();
    let (real, entries) = files::list(&r, &files::join(&dir, "папка 'x' $y")).unwrap();
    assert!(real.ends_with("папка 'x' $y"), "{real}");
    assert_eq!(entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["a b.txt"]);
    let back = work.join("back.txt");
    files::download(&r, &files::join(&files::join(&dir, "папка 'x' $y"), "a b.txt"), &back).unwrap();
    assert_eq!(std::fs::read_to_string(&back).unwrap(), "привет \" ' $HOME");
    files::delete(&r, &dir, "папка 'x' $y", true).unwrap();
    assert!(!work.join("папка 'x' $y").exists());
    // «домашняя» папка пода - рабочая папка, если это не корень
    let (home, _) = files::list(&r, "~").unwrap();
    assert_eq!(home, std::env::current_dir().unwrap().display().to_string());
    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::remove_file(&fake);
}

#[test]
fn kube_console_script() {
    let s = crate::kube::console_script();
    // одна строка без кавычек и процентов: так она проходит через cmd.exe
    assert!(!s.contains('"') && !s.contains('%') && !s.contains('\n') && !s.ends_with('\\'), "{s}");
}

/// Консоль пода в оболочке, как её увидит контейнер: без TERM, bash есть.
#[cfg(unix)]
#[test]
fn kube_console_colors() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    if Command::new("bash").arg("-c").arg("true").status().is_err() {
        return;
    }
    let mut child = Command::new("sh").arg("-c").arg(crate::kube::console_script()).env_remove("TERM").env("HOME", std::env::temp_dir()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"echo TERM=$TERM; alias ls; case $PS1 in *32m*) echo COLOR;; esac; exit\n").unwrap();
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("TERM=xterm-256color"), "{text}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("ls --color=auto"), "{text}");
    assert!(text.contains("COLOR"), "{text}");
}

/// Выбор TERM по тому, какие описания терминалов есть в образе.
#[cfg(unix)]
#[test]
fn kube_term_choice() {
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("trc-terminfo-{}", std::process::id()));
    let pick = |files: &[&str], term: Option<&str>| -> String {
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        for f in files {
            let p = base.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        }
        // каталоги образа подменяются пробными; несуществующие пропускаются
        let b = base.display().to_string();
        let script = crate::kube::PICK_TERM.replace("/usr/share/terminfo", &format!("{b}/a")).replace("/lib/terminfo", &format!("{b}/b")).replace("/etc/terminfo", &format!("{b}/c")).replace("/usr/lib/terminfo", &format!("{b}/d"));
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(format!("{script} echo $TERM"));
        match term {
            Some(t) => cmd.env("TERM", t),
            None => cmd.env_remove("TERM"),
        };
        String::from_utf8_lossy(&cmd.output().unwrap().stdout).trim().to_string()
    };
    assert_eq!(pick(&["b/x/xterm"], None), "xterm");
    assert_eq!(pick(&["a/x/xterm", "c/x/xterm-256color"], None), "xterm-256color");
    assert_eq!(pick(&["d/78/xterm-256color"], Some("dumb")), "xterm-256color");
    assert_eq!(pick(&[], None), "xterm-256color");
    assert_eq!(pick(&["a/x/xterm"], Some("screen")), "screen");
    let _ = std::fs::remove_dir_all(&base);
}

/// «Бедный» образ: ни bash, ни base64. Консоль запускается без ошибок и мусора во временной папке.
#[cfg(unix)]
#[test]
fn kube_console_poor_image() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let base = std::env::temp_dir().join(format!("trc-poor-{}", std::process::id()));
    let (bin, tmp) = (base.join("bin"), base.join("tmp"));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&tmp).unwrap();
    for b in ["sh", "mktemp", "rm", "cat", "ls"] {
        let Ok(out) = Command::new("sh").arg("-c").arg(format!("command -v {b}")).output() else { return };
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if path.is_empty() {
            return;
        }
        std::os::unix::fs::symlink(path, bin.join(b)).unwrap();
    }
    let mut child = Command::new(bin.join("sh"))
        .arg("-c")
        .arg(crate::kube::console_script())
        .env_clear()
        .env("PATH", &bin)
        .env("HOME", &tmp)
        .env("TMPDIR", &tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"echo TERM=$TERM; exit 0\n").unwrap();
    let out = child.wait_with_output().unwrap();
    let (text, err) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("TERM=xterm"), "{text}\n{err}");
    assert!(out.status.success(), "{text}\n{err}");
    assert!(!err.contains("not found") && !err.contains("rror"), "{err}");
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "во временной папке остался мусор");
    let _ = std::fs::remove_dir_all(&base);
}

/// Краткий ответ по шаблону POD_FIELDS разбирается так же, как полный JSON.
#[test]
fn kube_compact_answer() {
    use crate::kube::{parse_compact, parse_pods};
    let full = parse_pods(PODS).unwrap();
    // строки в том виде, в каком их печатает kubectl по шаблону: 15 полей через табуляцию
    let line = |f: [&str; 15]| f.join("\t");
    let text = [
        line(["market", "shop-app-7d9f8c6b5-x2k4q", "", "2026-12-10T12:00:00Z", "7d9f8c6b5", "ReplicaSet", "shop-app-7d9f8c6b5", "node-1", "Running", "", "", "app,nginx,", "",
            r#"[{"name":"app","ready":true,"restartCount":2,"state":{"running":{}}},{"name":"nginx","ready":true,"restartCount":1,"state":{"running":{}}}]"#, ""]),
        line(["market", "shop-queue-5c4b-abcde", "", "", "5c4b", "ReplicaSet", "shop-queue-5c4b", "", "Running", "", "", "queue,", "",
            r#"[{"name":"queue","ready":false,"restartCount":7,"state":{"waiting":{"reason":"CrashLoopBackOff"}}}]"#, ""]),
        line(["market", "redis-0", "2026-12-11T00:00:00Z", "", "", "StatefulSet", "redis", "", "Running", "", "", "redis,", "", "", ""]),
        line(["market", "init-me", "", "garbage", "", "", "", "", "Pending", "", "", "c,", "",
            "", r#"[{"name":"i0","state":{"terminated":{"exitCode":0}}},{"name":"i1","state":{"waiting":{"reason":"PodInitializing"}}}]"#]),
        line(["kube-system", "kube-apiserver-master-1", "", "", "", "Node", "master-1", "", "Running", "", "", "kube-apiserver,", "",
            r#"[{"ready":true,"restartCount":99999999999,"state":{"running":{}}}]"#, ""]),
        line(["market", "with-sidecar", "", "", "", "", "", "", "Running", "", "True", "app,", "proxy=Always,",
            r#"[{"name":"app","ready":true,"state":{"running":{}}}]"#, r#"[{"name":"proxy","started":true,"ready":true,"state":{"running":{}}}]"#]),
        line(["Bad NS", "x", "", "", "", "", "", "", "", "", "", "", "", "", ""]),
    ]
    .join("\n");
    let short = parse_compact(&text).unwrap();
    let pick = |list: &[crate::kube::Pod], n: &str| list.iter().find(|p| p.name == n).cloned();
    for n in ["shop-app-7d9f8c6b5-x2k4q", "shop-queue-5c4b-abcde", "redis-0", "init-me", "kube-apiserver-master-1"] {
        assert_eq!(pick(&short, n), pick(&full, n), "{n}");
    }
    assert_eq!(pick(&short, "with-sidecar").unwrap().status, "Running");
    assert!(!short.iter().any(|p| p.ns == "Bad NS"));
    // строка не по шаблону - понятная ошибка
    assert!(parse_compact("a\tb\tc").is_err());
    assert_eq!(parse_compact("").unwrap().len(), 0);
}

// ---------------------------------------------------------------- MCP

/// Тесты MCP делят один файл-выключатель: по одному.
static MCP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn mcp_protocol_and_access() {
    use crate::mcp::Server;
    use serde_json::json;
    crate::lang::pin("ru"); // язык общий на все тесты, они идут параллельно
    let _one = MCP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let file = std::env::temp_dir().join(format!("trc-mcp-{}.json", std::process::id()));
    let kc = std::env::temp_dir().join(format!("trc-mcp-{}.yaml", std::process::id()));
    std::fs::write(&kc, "apiVersion: v1").unwrap();
    let k = kc.display().to_string().replace('\\', "/");
    std::fs::write(
        &file,
        format!(
            r#"{{ "local": false, "machines": {{
                "open":   {{ "host": "10.0.0.1", "user": "u", "mcp": "read" }},
                "closed": {{ "host": "10.0.0.2", "user": "u" }},
                "bad":    {{ "host": "10.0.0.3", "user": "u", "mcp": "root" }} }},
              "clusters": {{ "k": {{ "kubeconfig": "{k}", "mcp": "act", "namespaces": {{ "shop": [] }} }} }} }}"#
        ),
    )
    .unwrap();
    let mut s = Server::new(&file.display().to_string());
    let call = |s: &mut Server, name: &str, args: serde_json::Value| s.handle(&json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap()["result"].clone();
    let text = |r: &serde_json::Value| r["content"][0]["text"].as_str().unwrap_or("").to_string();

    // рукопожатие и список инструментов
    let init = s.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } })).unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], "tray-remote-control");
    assert!(s.handle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
    assert_eq!(s.handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "nope" })).unwrap()["error"]["code"], -32601);
    let tools = s.handle(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })).unwrap();
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"list_targets") && names.contains(&"cluster_workloads") && names.contains(&"pod_logs"));

    // общий выключатель: выключен - отказ на всё
    
    crate::agents::set_enabled(false, &file).unwrap();
    let r = call(&mut s, "list_targets", json!({}));
    assert_eq!(r["isError"], true);
    assert!(text(&r).contains("turned off"));

    // включён - видно только открытое агентам
    crate::agents::set_enabled(true, &file).unwrap();
    let r = call(&mut s, "list_targets", json!({}));
    assert_eq!(r["isError"], false, "{}", text(&r));
    let v: serde_json::Value = serde_json::from_str(&text(&r)).unwrap();
    assert_eq!(v["machines"].as_array().unwrap().len(), 1);
    assert_eq!(v["machines"][0]["name"], "open");
    assert_eq!(v["machines"][0]["access"], "read");
    assert_eq!(v["clusters"][0]["access"], "act");
    assert_eq!(v["clusters"][0]["namespaces"], json!(["shop"]));
    assert_eq!(v["not_open_to_agents"], 2);
    // закрытая машина, Docker без docker, чужое пространство имён, неизвестный инструмент
    assert!(text(&call(&mut s, "machine_status", json!({ "machine": "closed" }))).contains("not open to agents"));
    assert!(text(&call(&mut s, "machine_status", json!({ "machine": "nope" }))).contains("no machine"));
    assert!(text(&call(&mut s, "container_logs", json!({ "machine": "open", "container": "web" }))).contains("Docker is not enabled"));
    assert!(text(&call(&mut s, "container_logs", json!({ "machine": "open", "container": "a;b" }))).contains("invalid container"));
    assert!(text(&call(&mut s, "cluster_events", json!({ "cluster": "k", "namespace": "kube-system" }))).contains("not among the namespaces"));
    assert!(text(&call(&mut s, "read_file", json!({ "machine": "open" }))).contains("\"path\" is required"));
    assert_eq!(call(&mut s, "drop_everything", json!({}))["isError"], true);
    // каждый вызов записан в журнал
    let log = std::fs::read_to_string(crate::agents::log_file()).unwrap_or_default();
    assert!(log.contains("drop_everything") && log.contains("machine_status"));

    crate::agents::set_enabled(false, &file).unwrap();
    let _ = std::fs::remove_file(&file);
    let _ = std::fs::remove_file(&kc);
}

#[test]
fn mcp_actions_need_act() {
    use crate::mcp::Server;
    use serde_json::json;
    crate::lang::pin("ru"); // язык общий на все тесты, они идут параллельно
    let _one = MCP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let file = std::env::temp_dir().join(format!("trc-mcp-act-{}.json", std::process::id()));
    let kc = std::env::temp_dir().join(format!("trc-mcp-act-{}.yaml", std::process::id()));
    std::fs::write(&kc, "apiVersion: v1").unwrap();
    let k = kc.display().to_string().replace('\\', "/");
    std::fs::write(
        &file,
        format!(
            r#"{{ "local": false, "machines": {{
                "ro": {{ "host": "10.0.0.1", "user": "u", "mcp": "read", "docker": true }},
                "rw": {{ "host": "10.0.0.2", "user": "u", "mcp": "act", "services": {{ "vpn": {{ "systemctl": "wg-quick@wg0", "iface": "wg0" }} }} }} }},
              "clusters": {{ "view": {{ "kubeconfig": "{k}", "mcp": "read" }}, "ops": {{ "kubeconfig": "{k}", "mcp": "act", "namespaces": {{ "shop": [] }} }} }} }}"#
        ),
    )
    .unwrap();
    
    crate::agents::set_enabled(true, &file).unwrap();
    let mut s = Server::new(&file.display().to_string());
    let mut text = |name: &str, args: serde_json::Value| -> String {
        let r = s.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap();
        r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
    };
    // уровень read: действия запрещены
    assert!(text("run_command", json!({ "machine": "ro", "command": "id" })).contains("reading only"));
    assert!(text("container_action", json!({ "machine": "ro", "container": "web", "action": "stop" })).contains("reading only"));
    assert!(text("pod_exec", json!({ "cluster": "view", "namespace": "shop", "pod": "a-*", "command": "id" })).contains("reading only"));
    // уровень act: проверки до выполнения
    assert!(text("container_action", json!({ "machine": "rw", "container": "web", "action": "kill" })).contains("start, stop or restart"));
    assert!(text("service_action", json!({ "machine": "rw", "service": "nope", "action": "on" })).contains("no service"));
    assert!(text("service_action", json!({ "machine": "rw", "service": "vpn", "action": "pause" })).contains("on or off"));
    assert!(text("pod_exec", json!({ "cluster": "ops", "namespace": "other", "pod": "a-*", "command": "id" })).contains("not among the namespaces"));
    assert!(text("pod_exec", json!({ "cluster": "ops", "namespace": "shop", "pod": "a;b", "command": "id" })).contains("invalid pod"));
    assert!(text("write_file", json!({ "machine": "rw", "path": "/tmp/x" })).contains("\"content\" is required"));
    assert!(text("run_command", json!({ "machine": "rw", "command": "x".repeat(9000) })).contains("too long"));
    // выключатель выключен - даже уровень act ничего не может
    crate::agents::set_enabled(false, &file).unwrap();
    assert!(text("run_command", json!({ "machine": "rw", "command": "id" })).contains("turned off"));
    crate::agents::set_enabled(false, &file).unwrap();
    let _ = std::fs::remove_file(&file);
    let _ = std::fs::remove_file(&kc);
}

#[test]
fn mcp_review_fixes() {
    use crate::mcp::Server;
    use serde_json::json;
    crate::lang::pin("ru"); // язык общий на все тесты, они идут параллельно
    let _one = MCP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir();
    let (a, b) = (dir.join(format!("trc-mcp-a-{}.json", std::process::id())), dir.join(format!("trc-mcp-b-{}.json", std::process::id())));
    let body = r#"{ "local": false, "machines": {
        "gw":  { "host": "10.0.0.1", "user": "u", "mcp": "act", "label": "web", "services": { "vpn": { "systemctl": "wg-quick@wg0", "iface": "wg0" } } },
        "web": { "host": "10.0.0.2", "user": "u", "mcp": "read", "jump": "gw" },
        "Web": { "host": "10.0.0.3", "user": "u", "mcp": "act" } } }"#;
    std::fs::write(&a, body).unwrap();
    std::fs::write(&b, body).unwrap();
    // выключатель включён для файла a - сервер с файлом b его не видит
    crate::agents::set_enabled(true, &a).unwrap();
    let mut sb = Server::new(&b.display().to_string());
    let r = sb.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "list_targets", "arguments": {} } })).unwrap();
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("turned off"));
    let mut s = Server::new(&a.display().to_string());
    let mut text = |name: &str, args: serde_json::Value| -> String {
        let r = s.handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap();
        r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
    };
    // точное имя побеждает; неоднозначное по регистру и названию - отказ
    assert!(text("run_command", json!({ "machine": "web", "command": "id" })).contains("reading only"));
    assert!(text("run_command", json!({ "machine": "WEB", "command": "id" })).contains("several entries"));
    // машина-шлюз: свою сеть агенту не выключить
    assert!(text("service_action", json!({ "machine": "gw", "service": "vpn", "action": "off" })).contains("way to other machines"));
    crate::agents::set_enabled(false, &a).unwrap();
    // протокол: ответы клиента без method не получают ответа, tools/call без имени - ошибка
    assert!(s.handle(&json!({ "jsonrpc": "2.0", "id": 5, "result": {} })).is_none());
    assert_eq!(s.handle(&json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {} })).unwrap()["error"]["code"], -32602);
    let _ = std::fs::remove_file(&a);
    let _ = std::fs::remove_file(&b);
}

/// Чтение начала файла и запись из памяти - через «под» с поддельным kubectl, как в окне файлов.
#[cfg(unix)]
#[test]
fn files_read_head_and_upload_bytes() {
    use crate::files::{self, PodTarget, Remote};
    use std::os::unix::fs::PermissionsExt;
    let fake = crate::kube::kubectl();
    if !fake.exists() {
        // как в kube_pod_files_end_to_end: переименованием, не поверх выполняемого файла
        let tmp = fake.with_extension(format!("head-{}", std::process::id()));
        std::fs::write(&tmp, "#!/bin/sh\nwhile [ \"$1\" != \"--\" ]; do shift; done\nshift\nexec \"$@\"\n").unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&tmp, &fake).unwrap();
    }
    let work = std::env::temp_dir().join(format!("trc-head-{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    let r = Remote { ssh_cfg: "none".into(), alias: "t".into(), pod: Some(PodTarget { cluster: crate::config::Cluster { kubeconfig: "k".into(), ..Default::default() }, ns: "a".into(), pod: "p".into(), container: "c".into(), socks: None }) };
    let f = files::join(&work.display().to_string(), "big.txt");
    files::upload_bytes(&r, "x".repeat(5000).into_bytes(), &f).unwrap();
    let (size, head) = files::read_head(&r, &f, 100).unwrap();
    assert_eq!((size, head.len()), (5000, 100));
    // устройство и папка - не обычные файлы
    assert!(files::read_head(&r, "/dev/zero", 100).is_err());
    assert!(files::read_head(&r, &work.display().to_string(), 100).is_err());
    let _ = std::fs::remove_dir_all(&work);
}

// ---------------------------------------------------------------- обновление программы

#[test]
fn update_sha256_and_versions() {
    use crate::update::{hex, parse_version, sha256};
    assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(hex(&sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    assert_eq!(hex(&sha256(&vec![b'a'; 1_000_000])), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    assert!(parse_version("v0.10.0") > parse_version("0.9.9"));
    assert!(parse_version("1.0.0") > parse_version("0.99.99"));
    assert_eq!(parse_version("v0.3.0"), parse_version("0.3.0"));
    assert_eq!(parse_version("garbage"), (0, 0, 0));
}

#[test]
fn update_release_answer() {
    use crate::update::{archive_name, parse_latest};
    crate::lang::pin("ru"); // язык общий на все тесты, они идут параллельно
    let name = archive_name("v0.4.0");
    let rel = |tag: &str, extra: &str, assets: &str| format!(r#"{{ "tag_name": "{tag}", "body": "notes\n- one", {extra} "assets": [{assets}] }}"#);
    let both = format!(r#"{{ "name": "{name}", "browser_download_url": "https://example.com/a.zip" }}, {{ "name": "{name}.sha256", "browser_download_url": "https://example.com/a.sha256" }}"#);
    let r = parse_latest(&rel("v0.4.0", "", &both), "0.3.0").unwrap().unwrap();
    assert_eq!((r.version.as_str(), r.archive_url.as_str(), r.sum_url.as_str()), ("0.4.0", "https://example.com/a.zip", "https://example.com/a.sha256"));
    assert!(r.notes.contains("- one"));
    // не новее, черновик, предварительный - обновления нет
    assert_eq!(parse_latest(&rel("v0.3.0", "", &both), "0.3.0").unwrap(), None);
    assert_eq!(parse_latest(&rel("v0.2.9", "", &both), "0.3.0").unwrap(), None);
    assert_eq!(parse_latest(&rel("v0.4.0", r#""draft": true,"#, &both), "0.3.0").unwrap(), None);
    assert_eq!(parse_latest(&rel("v0.4.0", r#""prerelease": true,"#, &both), "0.3.0").unwrap(), None);
    // без архива для этой системы или без суммы - понятная ошибка, не скачивание
    assert!(parse_latest(&rel("v0.4.0", "", ""), "0.3.0").unwrap_err().contains("нет архива"));
    let only = format!(r#"{{ "name": "{name}", "browser_download_url": "https://example.com/a.zip" }}"#);
    assert!(parse_latest(&rel("v0.4.0", "", &only), "0.3.0").unwrap_err().contains("нет контрольной суммы"));
    assert!(parse_latest("not json", "0.3.0").is_err());
}

#[test]
fn update_nightly_answer() {
    use crate::update::{archive_name, parse_nightly};
    let name = archive_name("nightly");
    let assets = format!(r#"{{ "name": "{name}", "browser_download_url": "https://example.com/n.zip" }}, {{ "name": "{name}.sha256", "browser_download_url": "https://example.com/n.sha256" }}"#);
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let rel = |body: &str| format!(r#"{{ "tag_name": "nightly", "prerelease": true, "body": "{body}", "assets": [{assets}] }}"#);
    let r = parse_nightly(&rel(&format!("Not a release\\n\\ncommit: {sha}\\n")), "").unwrap().unwrap();
    assert_eq!((r.version.as_str(), r.tag.as_str(), r.archive_url.as_str()), ("nightly 0123456", "nightly", "https://example.com/n.zip"));
    // тот же коммит, ещё собирается (строки нет), мусор вместо коммита - обновления нет
    assert_eq!(parse_nightly(&rel(&format!("commit: {sha}")), sha).unwrap(), None);
    assert_eq!(parse_nightly(&rel("Building..."), "").unwrap(), None);
    assert_eq!(parse_nightly(&rel("commit: ; rm -rf /"), "").unwrap(), None);
    let c = crate::config::Config::from_text(r#"{ "updates": "nightly" }"#);
    assert!(c.nightly && c.updates && c.problems.is_empty());
    assert!(!crate::config::Config::from_text(r#"{ "updates": "beta" }"#).problems.is_empty());
}

/// Полный путь обновления в Linux: «выпуск» по file://, скачивание со сверкой суммы, замена файлов.
#[cfg(unix)]
#[test]
fn update_download_and_apply() {
    use crate::update::{apply, download, hex, sha256, Release};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    crate::lang::pin("ru"); // язык общий на все тесты, они идут параллельно
    let base = std::env::temp_dir().join(format!("trc-upd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    // новый выпуск: папка верхнего уровня с программой (значок - сценарий, который сразу выходит)
    let rel = base.join("build").join("tray-remote-control-v9.9.9-linux-x86_64");
    std::fs::create_dir_all(rel.join("skills").join("x")).unwrap();
    // программа там же, где её запускает обновление (на macOS - внутри .app)
    let new_tray = crate::update::tray_path(&rel);
    std::fs::create_dir_all(new_tray.parent().unwrap()).unwrap();
    std::fs::write(&new_tray, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&new_tray, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(rel.join("README.md"), "new readme").unwrap();
    std::fs::create_dir_all(rel.join("lang")).unwrap();
    std::fs::write(rel.join("lang").join("ru.json"), "{ \"new\": \"1\" }").unwrap();
    std::fs::write(rel.join("skills").join("x").join("SKILL.md"), "new skill").unwrap();
    let archive = base.join("tray-remote-control-v9.9.9-linux-x86_64.tar.gz");
    assert!(Command::new("tar").arg("-czf").arg(&archive).arg("-C").arg(base.join("build")).arg("tray-remote-control-v9.9.9-linux-x86_64").status().unwrap().success());
    let sum = base.join("sum.sha256");
    std::fs::write(&sum, format!("{}  x.tar.gz\n", hex(&sha256(&std::fs::read(&archive).unwrap())))).unwrap();
    let url = |p: &std::path::Path| format!("file://{}", p.display());
    // адреса file:// разрешены только в проверочном режиме
    let mut r = Release { version: "9.9.9".into(), tag: "v9.9.9".into(), notes: String::new(), archive_url: url(&archive), sum_url: url(&sum), archive_name: "tray-remote-control-v9.9.9-linux-x86_64.tar.gz".into() };
    std::env::remove_var("TRC_UPDATE_URL");
    assert!(download(&r).unwrap_err().contains("не из выпусков"));
    std::env::set_var("TRC_UPDATE_URL", "file:///nowhere");
    // подменённая сумма - отказ, архив не остаётся
    let bad = base.join("bad.sha256");
    std::fs::write(&bad, format!("{}  x\n", "0".repeat(64))).unwrap();
    let good_sum = std::mem::replace(&mut r.sum_url, url(&bad));
    assert!(download(&r).unwrap_err().contains("контрольная сумма"));
    r.sum_url = good_sum;
    let (got, sum) = download(&r).unwrap();
    // установленная «старая» версия в своей папке: файлы программы и настройки пользователя
    let dir = base.join("tray-remote-control-v0.3.0-linux-x86_64");
    std::fs::create_dir_all(dir.join("skills").join("old")).unwrap();
    std::fs::write(dir.join("tray-remote-control"), "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::write(dir.join("README.md"), "old readme").unwrap();
    std::fs::create_dir_all(dir.join("lang")).unwrap();
    std::fs::write(dir.join("lang").join("ru.json"), "{ \"stale\": \"1\" }").unwrap();
    std::fs::write(dir.join("tray-remote-control.json"), "{ \"refresh\": 30 }").unwrap();
    let text = apply(&got, &sum, &dir, 0).unwrap();
    assert!(text.contains(".trc-previous"), "{text}");
    assert_eq!(std::fs::read_to_string(dir.join("README.md")).unwrap(), "new readme");
    assert_eq!(std::fs::read_to_string(dir.join("skills").join("x").join("SKILL.md")).unwrap(), "new skill");
    assert_eq!(std::fs::read_to_string(dir.join(".trc-previous").join("README.md")).unwrap(), "old readme");
    assert!(dir.join(".trc-previous").join("skills").join("old").is_dir());
    assert_eq!(std::fs::read_to_string(dir.join("lang").join("ru.json")).unwrap(), "{ \"new\": \"1\" }", "папка lang заменяется целиком");
    assert!(dir.join(".trc-previous").join("lang").join("ru.json").is_file());
    assert!(!dir.join(".trc-new").exists());
    // настройки не тронуты и не перенесены
    assert_eq!(std::fs::read_to_string(dir.join("tray-remote-control.json")).unwrap(), "{ \"refresh\": 30 }");
    assert!(!dir.join(".trc-previous").join("tray-remote-control.json").exists());
    // общая папка (как ~/bin): заменяется только сама программа, чужой README не трогается
    std::fs::write(base.join("again.tar.gz"), std::fs::read(&archive).unwrap()).ok();
    let shared = base.join("bin");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("README.md"), "someone else's readme").unwrap();
    std::fs::write(shared.join("tray-remote-control"), "old").unwrap();
    let again = base.join("again.tar.gz");
    let s2 = crate::update::hex(&sha256(&std::fs::read(&again).unwrap()));
    apply(&again, &s2, &shared, 0).unwrap();
    assert_eq!(std::fs::read_to_string(shared.join("README.md")).unwrap(), "someone else's readme");
    assert!(!shared.join("NEW.txt").exists() && !shared.join("skills").exists());
    assert!(shared.join("lang").join("ru.json").is_file(), "lang - часть программы и в общей папке");
    assert!(std::fs::read_to_string(crate::update::tray_path(&shared)).unwrap().starts_with("#!/bin/sh"));
    // архив, изменившийся после проверки, не распаковывается
    assert!(apply(&again, &"0".repeat(64), &shared, 0).is_err());
    std::env::remove_var("TRC_UPDATE_URL");
    let _ = std::fs::remove_dir_all(&base);
}

// ---------------------------------------------------------------- значки сайтов

fn test_png(w: u32, h: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(color);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(data).unwrap();
    out
}

#[test]
fn favicon_decodes_png() {
    // 32x32 красный непрозрачный → 16x16 красный
    let px: Vec<u8> = (0..32 * 32).flat_map(|_| [200u8, 0, 0, 255]).collect();
    let out = crate::favicon::decode(&test_png(32, 32, png::ColorType::Rgba, &px)).unwrap();
    assert_eq!(out.len(), 1024);
    assert_eq!(&out[0..4], &[200, 0, 0, 255]);
    // серый 4x4 растягивается ближайшим
    let out = crate::favicon::decode(&test_png(4, 4, png::ColorType::Grayscale, &[90u8; 16])).unwrap();
    assert_eq!(&out[1020..1024], &[90, 90, 90, 255]);
    // серый с альфой
    let out = crate::favicon::decode(&test_png(1, 1, png::ColorType::GrayscaleAlpha, &[50, 0])).unwrap();
    assert_eq!(out[3], 0);
}

#[test]
fn favicon_decodes_ico() {
    let img = test_png(16, 16, png::ColorType::Rgb, &[7u8; 16 * 16 * 3]);
    let mut ico = vec![0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0];
    ico.extend((img.len() as u32).to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    ico.extend(&img);
    assert_eq!(&crate::favicon::decode(&ico).unwrap()[0..4], &[7, 7, 7, 255]);

    // 32 бита BGRA: верхняя строка (в файле последняя) синяя, остальные зелёные
    let mut dib = Vec::new();
    for v in [40u32, 2, 4, 0] {
        dib.extend(v.to_le_bytes()); // размер, ширина, высота*2 (2 строки), planes/bpp ниже
    }
    dib.clear();
    dib.extend(40u32.to_le_bytes());
    dib.extend(2u32.to_le_bytes());
    dib.extend(4u32.to_le_bytes());
    dib.extend([1, 0, 32, 0]);
    dib.extend([0u8; 24]);
    dib.extend([0, 255, 0, 255, 0, 255, 0, 255]); // нижняя строка: зелёный
    dib.extend([255, 0, 0, 255, 255, 0, 0, 255]); // верхняя строка: синий
    dib.extend([0u8; 8]); // маска
    let mut ico = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0];
    ico.extend((dib.len() as u32).to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    ico.extend(&dib);
    let out = crate::favicon::decode(&ico).unwrap();
    assert_eq!(&out[0..4], &[0, 0, 255, 255]);
    assert_eq!(&out[1020..1024], &[0, 255, 0, 255]);
}

#[test]
fn favicon_rejects_garbage() {
    let good = test_png(8, 8, png::ColorType::Rgba, &[1u8; 8 * 8 * 4]);
    assert!(crate::favicon::decode(&[]).is_none());
    assert!(crate::favicon::decode(b"<html>not an image</html>").is_none());
    assert!(crate::favicon::decode(&good[..good.len() / 2]).is_none());
    // большой значок (как fluidicon 512x512) уменьшается, слишком большой - нет
    assert!(crate::favicon::decode(&test_png(512, 512, png::ColorType::Grayscale, &vec![0u8; 512 * 512])).is_some());
    assert!(crate::favicon::decode(&test_png(1100, 4, png::ColorType::Grayscale, &vec![0u8; 1100 * 4])).is_none());
    // ICO: ноль записей, много записей, запись за пределами файла, усечённая
    assert!(crate::favicon::decode(&[0, 0, 1, 0, 0, 0]).is_none());
    assert!(crate::favicon::decode(&[0, 0, 1, 0, 255, 0]).is_none());
    let mut ico = vec![0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0, 0xff, 0xff, 0xff, 0xff, 22, 0, 0, 0];
    assert!(crate::favicon::decode(&ico).is_none());
    ico.extend([0u8; 10]);
    assert!(crate::favicon::decode(&ico).is_none());
    // BMP с огромными размерами
    let mut ico = vec![0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0, 40, 0, 0, 0, 22, 0, 0, 0];
    ico.extend(40u32.to_le_bytes());
    ico.extend(u32::MAX.to_le_bytes());
    ico.extend(u32::MAX.to_le_bytes());
    ico.extend([1, 0, 32, 0]);
    ico.extend([0u8; 24]);
    assert!(crate::favicon::decode(&ico).is_none());
}

#[test]
fn favicon_finds_links() {
    use crate::favicon::find_icons;
    let page = "http://app.example.com/a/b/index.html";
    let one = |html: &str| find_icons(html, page);
    assert_eq!(one(r#"<link rel="icon" href="x.png">"#), ["http://app.example.com/a/b/x.png"]);
    assert_eq!(one(r#"<link href="/img/f.ico" rel="shortcut icon">"#), ["http://app.example.com/img/f.ico"]);
    assert_eq!(one(r#"<link rel='icon' href='//cdn.example.com/f.png'>"#), ["http://cdn.example.com/f.png"]);
    assert_eq!(one(r#"<LINK REL="ICON" HREF="https://other.example.com/F.PNG" />"#), ["https://other.example.com/F.PNG"]);
    // SVG, data: и не-значки пропускаются
    assert!(one(r#"<link rel="icon" type="image/svg+xml" href="/f.svg"><link rel="icon" href="data:image/png;base64,AAAA"><link rel="stylesheet" href="/s.css">"#).is_empty());
    // с размером 32 раньше apple-touch
    assert_eq!(one(r#"<link rel="apple-touch-icon" href="/a.png"><link rel="icon" sizes="32x32" href="/b.png">"#), ["http://app.example.com/b.png", "http://app.example.com/a.png"]);
    // небезопасный адрес отбрасывается
    assert!(one(r#"<link rel="icon" href="http://u@evil.example.com/f.png">"#).is_empty());
    assert!(one("<html>без значка</html>").is_empty());
}

/// Запись «этого компьютера» из окна настроек: одна, первая, с доступом MCP; "local": false убирает и её.
#[test]
fn local_entry_from_settings_window() {
    let c = Config::from_text(r#"{ "machines": { "local": { "local": true, "mcp": "act", "label": "X" }, "web": { "host": "10.0.0.1", "user": "me" } } }"#);
    assert_eq!(c.machines.iter().filter(|m| m.local).count(), 1);
    let m = &c.machines[0];
    assert!(m.local && m.label == "X" && m.mcp == crate::config::Access::Act && m.docker && m.docker_auto);
    let c = Config::from_text(r#"{ "machines": { "local": { "local": true, "docker": false } } }"#);
    assert!(!c.machines[0].docker && !c.machines[0].docker_auto);
    assert!(!Config::from_text(r#"{ "local": false, "machines": { "local": { "local": true } } }"#).machines.iter().any(|m| m.local));
    assert!(!Config::from_text(r#"{ "local": false }"#).machines.iter().any(|m| m.local));
    assert!(Config::from_text("{}").machines[0].local);
}

#[test]
fn interfaces_for_the_settings_pick_list() {
    let out = "@@addr\n1: lo    inet 127.0.0.1/8 scope host lo\n2: eth0    inet 10.0.0.5/24 brd 10.0.0.255 scope global eth0\n3: wg0    inet 10.8.0.2/32 scope global wg0\n@@links\nlo\neth0\nwg0\ndocker0\nveth1a2b3c\n-bad\nx y\n\n@@end\n";
    let v = poll::ifaces(out);
    let pairs: Vec<(&str, &str)> = v.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(pairs, [("eth0", "10.0.0.5"), ("wg0", "10.8.0.2"), ("docker0", "")]);
    assert!(poll::ifaces("junk").is_empty());
    let many: String = (0..100).map(|i| format!("e{i}\n")).collect();
    assert_eq!(poll::ifaces(&format!("@@links\n{many}")).len(), 64);
}

#[test]
fn units_for_the_settings_pick_list() {
    let out = "@@uloaded\n  ssh.service loaded active running OpenBSD Secure Shell server\n● bad.service loaded failed failed Bad\n  wg-quick@wg0.service loaded inactive dead WireGuard\n  we ird.service loaded active running x\n@@ufiles\nssh.service enabled enabled\nnetbird.service disabled enabled\nwg-quick@.service disabled enabled\nfoo.socket enabled enabled\n@@end\n";
    let v = poll::service_units(out);
    let pairs: Vec<(&str, &str)> = v.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(pairs, [("ssh", "active, running"), ("bad", "failed, failed"), ("wg-quick@wg0", "inactive, dead"), ("netbird", "disabled"), ("wg-quick@", "disabled")]);
    assert!(poll::service_units("junk").is_empty());
}

#[test]
fn pair_fingerprints_parse() {
    use crate::pair_payload::fingerprints as fp;
    let out = "# Host example.com found: line 3\nexample.com ED25519 SHA256:AbC+/123\n# Host example.com found: line 4\n|1|salt=|hash= RSA SHA256:Zz9\n# Host example.com found: line 5\nexample.com ED25519 SHA256:AbC+/123\n";
    assert_eq!(fp(out), vec!["SHA256:AbC+/123", "SHA256:Zz9"]);
    assert!(fp("").is_empty());
    // отозванный ключ: хост не берём вовсе; запись CA - не отпечаток хоста
    assert!(fp("# Host h found: line 1\nh ED25519 SHA256:A\n# Host h found: line 2 REVOKED\nh RSA SHA256:B\n").is_empty());
    assert_eq!(fp("# Host h found: line 1 CA\nh RSA SHA256:CA1\n# Host h found: line 2\nh ED25519 SHA256:K\n"), vec!["SHA256:K"]);
}

#[test]
fn pair_settings_are_sanitized() {
    let text = "// комментарий\n{ \"editor\": \"/usr/bin/vi\", \"programs\": [{ \"path\": \"/opt/heidi\" }], \"quick\": [{ \"path\": \"/opt/heidi2\" }], \"browser\": \"/usr/bin/x\", \"keys\": { \"work\": \"/home/me/.ssh/k\" },\n \"machines\": { \"web1\": { \"host\": \"10.0.0.5\", \"user\": \"admin\", \"identity\": \"work\", \"mcp\": \"act\" },\n  \"web2\": { \"host\": \"10.0.0.6\", \"user\": \"admin\", \"identity\": \"/home/me/.ssh/k2\" } },\n \"clusters\": { \"shop\": { \"kubeconfig\": \"/home/me/.kube/c\", \"mcp\": \"read\" } } }";
    let out = crate::pair_payload::sanitize(text).unwrap();
    for gone in ["editor", "browser", "programs", "/opt/heidi", "mcp", "kubeconfig", "/home/me", "/usr/bin"] {
        assert!(!out.contains(gone), "{gone}: {out}");
    }
    assert!(out.contains("\"work\":\"\""), "{out}");
    let c = Config::from_text(&out);
    let names: Vec<&str> = c.machines.iter().map(|m| m.id.as_str()).collect();
    assert!(names.contains(&"web1") && names.contains(&"web2"), "{names:?}");
    assert!(crate::pair_payload::sanitize("[1]").is_err());
}

#[test]
fn settings_submenu_contents() {
    let c = load(GOOD);
    let states: Vec<MState> = c.machines.iter().map(|_| MState::default()).collect();
    let items = model::build(&c, &states, &[], &[], true);
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(&ids[ids.len() - 3..], ["refresh", "settings-menu", "quit"], "{ids:?}");
    let mut t = String::new();
    model::dump(&items, 0, &mut t);
    let sub = t.split("[Настройки]\n").nth(1).unwrap();
    let sub: Vec<&str> = sub.lines().take_while(|l| l.starts_with("   ")).map(str::trim).collect();
    let ids: Vec<&str> = sub.iter().filter_map(|l| l.rsplit_once('<')).map(|(_, id)| id.trim_end_matches('>')).collect();
    assert_eq!(ids, ["settings", "pair", "mcp", "mcplog", "folder", "edit", "autostart", "notify"], "{t}");
    assert!(sub[0].starts_with("Конфигурация…") && sub[1].starts_with("Подключить устройство…") && sub.contains(&"(x) Запускать вместе с системой   <autostart>"), "{sub:?}");
}

// ---------------------------------------------------------------- тексты lang/*.json

fn lang_file(code: &str) -> String {
    std::fs::read_to_string(format!("{}/lang/{code}.json", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn lang_map(code: &str) -> std::collections::BTreeMap<String, String> {
    serde_json::from_str(&lang_file(code)).unwrap()
}

/// Имена подстановок {имя} в тексте ({{ и }} - не подстановки).
fn placeholders(s: &str) -> std::collections::BTreeSet<String> {
    let s = s.replace("{{", "").replace("}}", "");
    s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string())).collect()
}

/// Ключи, на которые ссылаются файлы: t("…"), tr!("…"), bad("…") в Rust; t("…"), tf("…"), data-t="…" в страницах.
fn referenced_keys() -> std::collections::BTreeSet<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![];
    for dir in ["src", "src/bin", "ui"] {
        for e in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
            let p = e.path();
            if matches!(p.extension().and_then(|x| x.to_str()), Some("rs" | "html")) && p.file_name().unwrap() != "tests.rs" && p.file_name().unwrap() != "lang.rs" {
                files.push(p);
            }
        }
    }
    let mut keys: std::collections::BTreeSet<String> = ["lang.name".to_string()].into(); // читается в lang::names, не по литералу
    for p in files {
        let text = std::fs::read_to_string(&p).unwrap();
        let html = p.extension().unwrap() == "html";
        let pats: &[&str] = if html { &["t(\"", "tx(\"", "tf(\"", "data-t=\"", "data-t-title=\"", "data-t-placeholder=\""] } else { &["t(\"", "tr!(\"", "bad(\""] };
        for pat in pats {
            for (i, _) in text.match_indices(pat) {
                let before = text[..i].chars().next_back().unwrap_or(' ');
                if (before.is_alphanumeric() || before == '_' || before == '.') && !pat.starts_with("data-") {
                    continue;
                }
                let rest = &text[i + pat.len()..];
                if let Some(k) = rest.split('"').next() {
                    if k.contains('.') && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.') {
                        keys.insert(k.to_string());
                    }
                }
            }
        }
    }
    keys
}

#[test]
fn lang_files_match_each_other() {
    let (ru, en) = (lang_map("ru"), lang_map("en"));
    assert_eq!(ru.keys().collect::<Vec<_>>(), en.keys().collect::<Vec<_>>(), "наборы ключей ru и en должны совпадать");
    for (k, r) in &ru {
        assert_eq!(placeholders(r), placeholders(&en[k]), "подстановки ключа {k} в ru и en разные");
    }
}

#[test]
fn lang_files_are_sorted_and_tidy() {
    for code in ["ru", "en"] {
        let text = lang_file(code);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!((lines[0], *lines.last().unwrap()), ("{", "}"), "{code}");
        let keys: Vec<&str> = lines[1..lines.len() - 1].iter().map(|l| l.strip_prefix("  \"").and_then(|l| l.split("\": ").next()).unwrap_or_else(|| panic!("{code}: строка не по форме: {l}"))).collect();
        assert!(keys.windows(2).all(|w| w[0] < w[1]), "{code}: ключи должны идти по алфавиту без повторов");
        assert!(text.ends_with("}\n"));
    }
}

#[test]
fn every_referenced_key_exists() {
    let en = lang_map("en");
    let used = referenced_keys();
    // общие ключи - в ядре: их t() знает и без lang/en.json трея
    let missing: Vec<_> = used.iter().filter(|k| !en.contains_key(*k) && crate::lang::t(k) == k.as_str()).collect();
    assert!(missing.is_empty(), "нет ключей ни в lang/en.json, ни в ядре: {missing:?}");
    let unused: Vec<_> = en.keys().filter(|k| !used.contains(*k)).collect();
    if !unused.is_empty() {
        eprintln!("предупреждение: ключи без ссылок в коде и страницах: {unused:?}");
    }
}

#[test]
fn tr_replaces_named_values() {
    let st = crate::lang::fill("{n} из {m}, {{скобки}}, {нет}", &[("n", 1.to_string()), ("m", "x".to_string())]);
    assert_eq!(st, "1 из x, {скобки}, {нет}", "значение без подстановки остаётся видимым");
    let s = tr!("app.container_name_done", name = "web");
    assert!(s.contains("web") && s.contains("{done}"), "{s}");
}

#[test]
fn ssh_command_for_copy() {
    let key = std::env::temp_dir().join("trc test key");
    std::fs::write(&key, "x").unwrap();
    let k = key.display().to_string().replace('\\', "/");
    let c = Config::from_text(&format!(
        r#"{{ "machines": {{ "edge": {{ "host": "10.0.0.1", "user": "u", "port": 2200 }}, "db": {{ "host": "10.0.0.3", "user": "w", "port": 2222, "identity": "{k}", "jump": "edge" }} }} }}"#
    ));
    let db = c.machines.iter().find(|m| m.id == "db").unwrap();
    assert_eq!(crate::model::ssh_command(db, &c.machines), format!("ssh -p 2222 -i \"{}\" -J u@10.0.0.1:2200 w@10.0.0.3", db.identity));
    // ключ промежуточной машины едет в ProxyCommand
    let c2 = Config::from_text(&format!(
        r#"{{ "machines": {{ "edge": {{ "host": "10.0.0.1", "user": "u", "port": 2200, "identity": "{k}" }}, "db": {{ "host": "10.0.0.3", "user": "w", "jump": "edge" }} }} }}"#
    ));
    let m2 = |id: &str| c2.machines.iter().find(|m| m.id == id).unwrap();
    let (e2, db2) = (m2("edge"), m2("db"));
    assert_eq!(crate::model::ssh_command(db2, &c2.machines), format!("ssh -o ProxyCommand=\"ssh -i '{}' -p 2200 -W %h:%p u@10.0.0.1\" w@10.0.0.3", e2.identity));
    let edge = c.machines.iter().find(|m| m.id == "edge").unwrap();
    assert_eq!(crate::model::ssh_command(edge, &c.machines), "ssh -p 2200 u@10.0.0.1");
    let _ = std::fs::remove_file(key);
}

/// Постоянное соединение опросов: вместо ssh - местный sh с тем же вводом.
#[cfg(unix)]
#[test]
fn poll_session_is_reused_and_reopened() {
    use crate::session;
    let slot = session::Slot::default();
    let sh = std::path::Path::new("/bin/sh");
    let run = |script: &str| session::poll(&slot, sh, &[], script, std::time::Duration::from_secs(5));
    // exit в опросе не закрывает сеанс, код доходит; ввод закрыт - cat не съедает следующий опрос
    let a = run("echo $$; cat; echo two; exit 3");
    assert_eq!(a.code, 3);
    let mut l = a.out.lines();
    let pid = l.next().unwrap().to_string();
    assert_eq!(l.next(), Some("two"));
    let b = run("echo $$; printf no-newline");
    assert_eq!(b.code, 0);
    assert_eq!(b.out, format!("{pid}\nno-newline"));
    // сеанс умер сам (как после сна компьютера) - следующий опрос открывает новый сразу
    let _ = std::process::Command::new("kill").arg(&pid).status();
    std::thread::sleep(std::time::Duration::from_millis(200));
    let c = run("echo $$");
    assert_eq!(c.code, 0);
    assert_ne!(c.out.trim(), pid);
    // не ответил вовремя - ошибка, соединение закрыто
    let d = session::poll(&slot, sh, &[], "sleep 3", std::time::Duration::from_millis(300));
    assert_eq!(d.code, -1);
    assert!(slot.lock().unwrap().is_none());
}

#[test]
fn machines_in_groups() {
    let c = Config::from_text(r#"{ "local": false, "machines": {
        "a": { "host": "10.0.0.1", "user": "u", "group": "Home" },
        "b": { "host": "10.0.0.2", "user": "u" },
        "c": { "host": "10.0.0.3", "user": "u", "group": " Work\t" },
        "d": { "host": "10.0.0.4", "user": "u", "group": "Home" } } }"#);
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    let mut states: Vec<MState> = (0..4).map(|_| MState::default()).collect();
    states[3].error = "down".into();
    let items = model::build(&c, &states, &[], &[], false);
    let top: Vec<&str> = items.iter().map(|i| i.id.as_str()).filter(|id| id.starts_with("sub:")).collect();
    // без группы - сверху; группы - в порядке первого появления; номера машин прежние
    assert_eq!(top, ["sub:1", "sub:g0", "sub:g1"]);
    let home = items.iter().find(|i| i.id == "sub:g0").unwrap();
    assert_eq!(home.text, "Home");
    let crate::model::Kind::Sub(inside) = &home.kind else { panic!() };
    assert_eq!(inside.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["sub:0", "sub:3"]);
    assert!(home.dot == Some(crate::icon::Color::RED), "a machine in the group is down");
    assert_eq!(items.iter().find(|i| i.id == "sub:g1").unwrap().text, "Work");
}

#[test]
fn quick_links_copy_proxy_sites() {
    let c = Config::from_text(r#"{ "local": false, "machines": {
        "work": { "label": "Work", "host": "10.0.0.1", "user": "u", "group": "Jobs", "tunnels": {
            "git": { "label": "Gitlab", "type": "socks", "url": "https://git.example.com" },
            "wiki": { "label": "Wiki", "type": "socks", "url": "https://wiki.example.com" } } } },
        "quick": ["work/wiki", "Work/git", "work/git"] }"#);
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    let states = vec![MState { answered: true, status: Some(Default::default()), ..Default::default() }];
    let items = model::build(&c, &states, &[], &[], false);
    // прямо в меню, сразу под итогом, затем разделитель
    let inside: Vec<_> = items.iter().filter(|i| i.id.starts_with("q:")).collect();
    assert!(items[1].id == "s:top" && items[2].id.starts_with("q:") && items[4].id == "s:quick");
    // порядок списка, повтор убран
    assert_eq!(inside.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["q:m:0:tun:wiki", "q:m:0:tun:git"]);
    assert_eq!(inside[1].text, "Gitlab · Work");
    let bad = Config::from_text(r#"{ "local": false, "machines": { "a": { "host": "10.0.0.1", "user": "u" } }, "quick": ["a/nope"] }"#);
    assert!(bad.quick.is_empty() && bad.problems.len() == 1, "{:?}", bad.problems);
    // без отмеченных сайтов подменю нет
    let none = Config::from_text(r#"{ "local": false, "machines": { "a": { "host": "10.0.0.1", "user": "u" } } }"#);
    assert!(!model::build(&none, &[MState::default()], &[], &[], false).iter().any(|i| i.id.starts_with("q:") || i.id == "s:quick"));
}

#[test]
fn proxy_address_is_copied_while_on() {
    let c = load(GOOD);
    let states: Vec<MState> = c.machines.iter().map(|_| MState::default()).collect();
    let mut t = String::new();
    model::dump(&model::build(&c, &states, &["proxy:dev:1080".to_string()], &[], false), 0, &mut t);
    assert!(t.contains("📋 Прокси: socks5://127.0.0.1:1080   <copy:0.proxy#socks5://127.0.0.1:1080>"), "{t}");
    let mut off = String::new();
    model::dump(&model::build(&c, &states, &[], &[], false), 0, &mut off);
    assert!(!off.contains("Прокси: socks5"), "{off}");
}

#[test]
fn connection_ip_is_copied() {
    let c = load(GOOD);
    let mut states: Vec<MState> = c.machines.iter().map(|_| MState::default()).collect();
    let mut t = String::new();
    model::dump(&model::build(&c, &states, &[], &[], false), 0, &mut t);
    assert!(!t.contains("📋 IP:"), "без ответа машины адреса нет: {t}");
    states[0].status = poll::parse(ANSWER, &c.machines[0], None);
    let mut t = String::new();
    model::dump(&model::build(&c, &states, &[], &[], false), 0, &mut t);
    assert!(t.contains("📋 IP: 10.0.0.15   <copy:0.ip#10.0.0.15>"), "{t}");
}

#[test]
fn prod_machine_is_marked_in_the_menu() {
    let c = Config::from_text(r#"{ "local": false, "machines": { "shop-prod": { "host": "10.0.0.1", "user": "u", "prod": true }, "shop-stage": { "host": "10.0.0.2", "user": "u" } } }"#);
    let mut t = String::new();
    model::dump(&model::build(&c, &[MState::default(), MState::default()], &[], &[], false), 0, &mut t);
    assert!(t.contains("shop-prod · БОЕВАЯ") && !t.contains("shop-stage · БОЕВАЯ"), "{t}");
}

#[test]
fn machine_items_are_grouped() {
    let c = Config::from_text(r#"{ "local": false, "machines": { "shop": { "host": "10.0.0.1", "user": "u",
        "commands": { "top": { "run": "htop", "group": "Tools" }, "up": "uptime", "df": { "run": "df -h", "group": "Shop" } },
        "tunnels": { "web": { "port": 8080, "to": "10.0.0.2:80", "group": "Shop" } } } } }"#);
    let mut t = String::new();
    model::dump(&model::build(&c, &[MState::default()], &[], &[], false), 0, &mut t);
    // без группы - прямо в меню машины; группы - подменю в порядке первого появления, туннели раньше команд
    let (up, shop, web, df, tools, top) = ["uptime", "Shop", "web", "df -h", "Tools", "htop"].map(|x| t.find(x).unwrap_or_else(|| panic!("{x}: {t}"))).into();
    assert!(up < shop && shop < web && web < df && df < tools && tools < top, "{t}");
    // "groups" у машины задаёт порядок групп
    let c = Config::from_text(r#"{ "local": false, "machines": { "shop": { "host": "10.0.0.1", "user": "u", "groups": ["Tools"],
        "commands": { "df": { "run": "df -h", "group": "Shop" }, "top": { "run": "htop", "group": "Tools" } } } } }"#);
    let mut t = String::new();
    model::dump(&model::build(&c, &[MState::default()], &[], &[], false), 0, &mut t);
    assert!(t.find("Tools").unwrap() < t.find("Shop").unwrap(), "{t}");
}

#[test]
fn chosen_terminal_arguments() {
    use crate::platform::{terminal_line, terminal_name, Term};
    assert_eq!(terminal_name("C:\\Users\\me\\AppData\\Local\\Microsoft\\WindowsApps\\wt.exe"), "wt");
    assert_eq!(terminal_name("/Applications/WezTerm.app/"), "wezterm");
    assert_eq!(terminal_name("/usr/bin/gnome-terminal"), "gnome-terminal");
    let cmd: Vec<String> = vec!["sh".into(), "-c".into(), "ssh x; exec sh".into()];
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let t = |path: &str, args: &[&str], tabs: &str| Term { path: path.into(), args: v(args), tabs: tabs.into() };
    let line = |path: &str, args: &[&str], tabs: &str| terminal_line(&t(path, args, tabs), "trc-dev htop", &cmd);
    // Windows Terminal: окно машины по имени, одно окно, новое окно
    assert_eq!(line("C:/x/wt.exe", &[], "machine")[..5], v(&["-w", "trc-dev", "new-tab", "--title", "trc-dev htop"])[..]);
    assert_eq!(line("wt", &[], "one")[..2], v(&["-w", "0"])[..]);
    assert_eq!(line("C:/x/WindowsTerminal.exe", &[], "off")[..2], v(&["-w", "new"])[..]);
    // ключ пользователя заменяет наш; общий ключ wt встаёт до new-tab, ключ вкладки - после
    assert_eq!(line("wt", &["-w", "new", "--profile", "Ubuntu"], "machine"), v(&["-w", "new", "new-tab", "--title", "trc-dev htop", "--profile", "Ubuntu", "sh", "-c", "ssh x; exec sh"]));
    // WezTerm: экземпляр на машину; без вкладок - новое окно
    assert_eq!(line("D:/WezTerm/wezterm.exe", &[], "machine"), v(&["start", "--new-tab", "--class", "trc-dev", "--", "sh", "-c", "ssh x; exec sh"]));
    assert_eq!(line("wezterm", &[], "off"), v(&["start", "--", "sh", "-c", "ssh x; exec sh"]));
    assert_eq!(line("ConEmu64.exe", &[], "off")[..3], v(&["-NoSingle", "-Title", "trc-dev htop"])[..]);
    assert_eq!(line("ConEmu64.exe", &["-NoSingle"], "machine")[..1], v(&["-Title"])[..], "свой -NoSingle выбрасывает наш -Single");
    assert_eq!(line("Cmder.exe", &[], "one")[..4], v(&["/SINGLE", "--", "-Title", "trc-dev htop"])[..]);
    // одной строкой: кавычки той системы, где идут тесты
    let one = if cfg!(windows) { "sh -c \"ssh x; exec sh\"" } else { "'sh' '-c' 'ssh x; exec sh'" };
    assert_eq!(line("MobaXterm.exe", &[], "one"), v(&["-newtab", one]), "одной строкой");
    assert_eq!(line("/usr/bin/tilix", &[], "one"), v(&["-t", "trc-dev htop", "-e", one]));
    assert_eq!(line("/usr/bin/gnome-terminal", &["--window"], "machine")[..1], v(&["-t"])[..], "свой --window выбрасывает наш --tab");
    assert_eq!(line("/usr/bin/alacritty", &["--title=Prod"], "machine"), v(&["--title=Prod", "-e", "sh", "-c", "ssh x; exec sh"]), "синоним -T/--title и форма с =");
    assert_eq!(line("/opt/odd-term", &[], "machine"), v(&["-e", "sh", "-c", "ssh x; exec sh"]), "незнакомый - как xterm");
    // {command} в своих аргументах - свой набор целиком, как раньше
    assert_eq!(line("/usr/bin/kitty", &["--name={title}", "run", "{command}"], "machine"), v(&["--name=trc-dev htop", "run", "sh", "-c", "ssh x; exec sh"]));
    // окно кластера отличается от окна машины с тем же именем
    assert_eq!(terminal_line(&t("wt", &[], "machine"), "dev web-1", &cmd)[1], "trc-k-dev");
}

#[test]
fn local_programs_in_the_menu() {
    let dir = std::env::temp_dir().join("trc-programs-menu");
    let _ = std::fs::create_dir_all(&dir);
    let exe = dir.join("heidisql");
    std::fs::write(&exe, b"").unwrap();
    // в JSON обратные косые черты пути Windows - экранирование, поэтому прямые
    let exe = exe.display().to_string().replace('\\', "/");
    let c = Config::from_text(&format!(
        r#"{{ "local": false, "machines": {{ "work": {{ "label": "Work", "host": "10.0.0.1", "user": "u", "tunnels": {{ "wiki": {{ "label": "Wiki", "type": "socks", "url": "https://wiki.example.com" }} }} }} }},
            "quick": [ {{ "path": "{exe}" }}, "work/wiki", {{ "label": "DB", "path": "{exe}" }} ] }}"#
    ));
    let states: Vec<MState> = c.machines.iter().map(|_| MState::default()).collect();
    let items = model::build(&c, &states, &[], &[], false);
    // сайты и программы - в порядке списка
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).filter(|i| i.starts_with("p:") || i.starts_with("q:")).collect();
    assert_eq!(ids, ["p:0", "q:m:0:tun:wiki", "p:2"], "{:?}", c.problems);
    assert_eq!((items[2].text.as_str(), items[4].text.as_str()), ("heidisql", "DB"));
    // группы - подменю после ссылок без группы, как у машин
    let c = Config::from_text(&format!(
        r#"{{ "local": false, "machines": {{ "work": {{ "label": "Work", "host": "10.0.0.1", "user": "u", "tunnels": {{ "wiki": {{ "label": "Wiki", "type": "socks", "url": "https://wiki.example.com" }} }} }} }},
            "quick": [ {{ "label": "A", "path": "{exe}", "group": "Tools" }}, {{ "site": "work/wiki", "group": "Docs" }}, {{ "label": "B", "path": "{exe}" }}, {{ "label": "C", "path": "{exe}", "group": "Tools" }} ] }}"#
    ));
    let mut t = String::new();
    model::dump(&model::build(&c, &states, &[], &[], false), 0, &mut t);
    let top = t.split("---").nth(1).unwrap_or_default();
    assert!(top.contains("B   <p:2>\n[Tools]\n   A   <p:0>\n   C   <p:3>\n[Docs]\n   Wiki · Work  [недоступно]   <q:m:0:tun:wiki>"), "{t}");
}

#[test]
fn program_icons_from_pictures() {
    let dir = std::env::temp_dir().join("trc-app-icon");
    let _ = std::fs::create_dir_all(&dir);
    let (svg, png_file, bad, out) = (dir.join("a.svg"), dir.join("a.png"), dir.join("bad.svg"), dir.join("out.rgba"));
    std::fs::write(&svg, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 16"><rect width="32" height="16" fill="#ff0000"/></svg>"##).unwrap();
    std::fs::write(&png_file, test_png(8, 8, png::ColorType::Rgba, &[0, 0, 255, 255].repeat(64))).unwrap();
    std::fs::write(&bad, "not svg").unwrap();
    let run = |src: &std::path::Path| {
        assert_eq!(crate::app_icon::run(&src.display().to_string(), &out.display().to_string()), 0);
        std::fs::read(&out).unwrap()
    };
    // широкая картинка - по центру: верх и низ прозрачные, середина красная
    let px = run(&svg);
    assert_eq!(px.len(), 1024);
    assert_eq!(&px[(8 * 16 + 8) * 4..][..4], &[255, 0, 0, 255]);
    assert_eq!(px[3], 0);
    assert_eq!(&run(&png_file)[..4], &[0, 0, 255, 255]);
    // не разобрать - пустой файл: значок не пытается снова до правки источника
    assert!(run(&bad).is_empty());
    assert!(run(&dir.join("missing.png")).is_empty());
}

#[test]
fn macos_path_gets_docker_and_homebrew() {
    use crate::platform::path_with_extra;
    // короткий PATH из Finder: папки дописываются в конец, порядок своих не меняется
    assert_eq!(path_with_extra("/usr/bin:/bin:/usr/sbin:/sbin", "/Users/me"),
        "/usr/bin:/bin:/usr/sbin:/sbin:/usr/local/bin:/opt/homebrew/bin:/Users/me/.docker/bin");
    // уже есть - не повторяются и остаются на своём месте
    assert_eq!(path_with_extra("/opt/homebrew/bin:/usr/bin", "/Users/me"),
        "/opt/homebrew/bin:/usr/bin:/usr/local/bin:/Users/me/.docker/bin");
    // пустой PATH и неизвестный HOME: без пустых элементов и без «/.docker/bin»
    assert_eq!(path_with_extra("", ""), "/usr/local/bin:/opt/homebrew/bin");
}

#[test]
fn picture_with_state_dot() {
    let px = vec![200u8; 16 * 16 * 4];
    let out = crate::icon::with_dot(&px, crate::icon::Color::GREEN);
    let at = |x: usize, y: usize| &out[(y * 16 + x) * 4..(y * 16 + x) * 4 + 4];
    assert_eq!(at(12, 12), &[crate::icon::Color::GREEN.0, crate::icon::Color::GREEN.1, crate::icon::Color::GREEN.2, 255][..], "точка в углу");
    assert_eq!(at(12, 8)[3], 0, "прозрачная кайма вокруг точки");
    assert_eq!(at(2, 2), &[200, 200, 200, 200][..], "остальная картинка не тронута");
}

#[test]
fn launch_parameters_split() {
    use crate::platform::split_args;
    assert_eq!(split_args(r#"--d="A\B" -x  "two words" """#), [r#"--d=A\B"#, "-x", "two words", ""]);
    assert!(split_args("  ").is_empty());
}

#[test]
fn kube_network_errors_are_retried() {
    use crate::kube::{explain, network_error};
    assert!(network_error(&explain("Unable to connect to the server: dial tcp 10.0.0.5:6443: i/o timeout")));
    assert!(network_error(&explain("proxyconnect tcp: socks connect tcp 127.0.0.1:10800->10.0.0.5:6443: unknown error")));
    assert!(!network_error(&explain("error: You must be logged in to the server (Unauthorized)")));
    assert!(!network_error(&explain("x509: certificate signed by unknown authority")));
}

#[test]
fn ssh_changed_host_key() {
    let err = "@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\nIT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\r\nThe fingerprint for the ED25519 key sent by the remote host is\r\nSHA256:abcDEF0123456789abcDEF0123456789abcDEF01234.\r\nPlease contact your system administrator.\r\nOffending ECDSA key in C:\\\\Users\\\\me/.ssh/known_hosts:56\r\nHost key for [10.0.0.5]:2222 has changed and you have requested strict checking.\r\nHost key verification failed.\r\n";
    assert_eq!(crate::ssh::changed_key(err), Some(("[10.0.0.5]:2222".into(), "SHA256:abcDEF0123456789abcDEF0123456789abcDEF01234".into())));
    assert_eq!(crate::ssh::changed_key("Host key verification failed."), None);
    let c = crate::config::Config::from_text(r#"{"machines":{"a":{"host":"10.0.0.5","port":2222,"user":"me"},"b":{"host":"10.0.0.6","user":"me"}}}"#);
    assert_eq!(crate::ssh::known_name(c.machines.iter().find(|m| m.id == "a").unwrap()), "[10.0.0.5]:2222");
    assert_eq!(crate::ssh::known_name(c.machines.iter().find(|m| m.id == "b").unwrap()), "10.0.0.6");
}

#[test]
fn paused_machine_is_not_counted() {
    let c = load(&GOOD.replace(r#""jump": "dev" }"#, r#""jump": "dev", "paused": true }"#));
    let web1 = c.machines.iter().position(|m| m.id == "web1").unwrap();
    assert!(c.machines[web1].paused);
    let states: Vec<MState> = c
        .machines
        .iter()
        .map(|m| if m.paused { MState::default() } else { MState { answered: true, status: if m.local { poll::parse_local_docker(0, "", "").into() } else { poll::parse(ANSWER, m, None) }, ..Default::default() } })
        .collect();
    // невыключенная машина без ответа держала бы значок серым «.»; выключенная не мешает
    assert_eq!(model::badge(&c, &states).1, "2");
    let mut text = String::new();
    model::dump(&model::build(&c, &states, &[], &[], false), 0, &mut text);
    assert!(text.contains("опрос выключен"), "{text}");
    assert!(text.contains(&format!("<m:{web1}:resume>")), "{text}");
    assert!(text.contains("<m:0:pause>"), "{text}");
}

#[test]
fn screen_hello_and_install() {
    use crate::screen::{hello, install, Hello};
    let ask = |s: &str| {
        let mut r = std::io::Cursor::new(s.as_bytes().to_vec());
        let h = hello(&mut r);
        (h, String::from_utf8_lossy(&r.get_ref()[r.position() as usize..]).into_owned())
    };
    // приветствие оболочки пропускается, поток после go не тронут ни на байт
    let (h, rest) = ask("Welcome!\nTRC pm apt-get\nTRC kind desktop\nTRC go\nRFB 003.008\n");
    assert_eq!((h.kind.as_str(), h.error.as_str(), h.pm.as_str(), rest.as_str()), ("desktop", "", "apt-get", "RFB 003.008\n"));
    assert_eq!(ask("TRC desk xfce Xfce Session\nTRC desk a;b Evil\nTRC who bob\nTRC error wayland\n").0, Hello { desks: vec![("xfce".into(), "Xfce Session".into())], who: "bob".into(), error: "wayland".into(), ..Default::default() });
    // оборвалось или ответила не та оболочка
    assert_eq!(ask("sh: not found\n").0.error, "closed");
    // бесконечная строка без перевода не съедает память и время
    assert_eq!(ask(&"x".repeat(200 << 10)).0.error, "closed");
    assert_eq!(install("apt-get", "tigervnc"), "sudo apt-get install tigervnc-standalone-server");
    assert_eq!(install("pacman", "x11vnc"), "sudo pacman -S x11vnc");
    assert_eq!(install("none", "x11vnc"), "");
    assert_eq!(install("apt-get", "start; reboot"), "", "слова машины в команду не попадают");
}

#[cfg(unix)]
#[test]
fn screen_scripts_are_valid_shell() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/screen.sh");
    assert!(std::process::Command::new("sh").arg("-n").arg(file).status().unwrap().success());
    let c = load(GOOD);
    let m = c.machines.iter().find(|m| !m.local).unwrap();
    assert!(crate::ssh::script_args(std::path::Path::new("/x"), m, crate::screen::PROBE).is_some(), "в проверке кавычки");
}

#[test]
fn screen_item_only_with_a_desktop() {
    let c = load(GOOD);
    let dump = |screen: bool| {
        let states: Vec<MState> = c.machines.iter().map(|m| MState { answered: true, screen: screen && !m.local, status: if m.local { None } else { poll::parse(ANSWER, m, None) }, ..Default::default() }).collect();
        let mut text = String::new();
        model::dump(&model::build(&c, &states, &[], &[], false), 0, &mut text);
        text
    };
    assert!(dump(true).contains(":screen>"));
    assert!(!dump(false).contains(":screen>"));
}

#[test]
fn silent_machine_behind_a_jump_is_tried_less_often() {
    let p = |refresh| (0..9).map(|f| crate::pause(refresh, f)).collect::<Vec<_>>();
    assert_eq!(p(30), [30, 30, 60, 120, 240, 300, 300, 300, 300]);
    assert_eq!(p(10)[8], 300);
    assert_eq!(p(600), [600; 9], "свой редкий опрос чаще не становится");
}
