// Файлы удалённой машины для окна-проводника.
//
// Всё делается обычным ssh с теми же настройками входа, что и опрос: на машине ничего не ставится.
// Сценарии для машины - постоянные строки; пути и имена в командную строку не попадают вовсе, они
// передаются сценарию через стандартный ввод, по одному в строке. Поэтому имя файла с пробелами,
// кавычками или знаком доллара - это просто имя.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Что на машине: её запись в настройках ssh и файл этих настроек.
#[derive(Clone)]
pub struct Remote {
    pub ssh_cfg: PathBuf,
    pub alias: String,
}

pub struct Entry {
    pub name: String,
    /// d - папка, f - файл, остальное (сломанная ссылка, устройство) - «прочее».
    pub kind: char,
    pub size: u64,
    /// Время изменения, секунды с 1970 года; 0 - неизвестно.
    pub mtime: u64,
}

const LIST: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r d; cd -- "${d:-$HOME}" || exit 3; pwd; find . -maxdepth 1 -mindepth 1 -printf "%Y\t%s\t%T@\t%f\n" 2>/dev/null || ls -1Ap'"#;
const READ: &str = r#"sh -c 'IFS= read -r f; [ -d "$f" ] && { echo this is a folder >&2; exit 5; }; cat -- "$f"'"#;
const WRITE: &str = r#"sh -c 'IFS= read -r f; cat > "$f"'"#;
const MKDIR: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r d; mkdir -- "$d"'"#;
const RENAME: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r a; IFS= read -r b; if [ -e "$b" ] || [ -L "$b" ]; then echo File exists >&2; exit 4; fi; mv -- "$a" "$b"'"#;
// папки целиком: упаковка в tar на машине и распаковка там же; «./» перед именем - чтобы имя,
// начинающееся с минуса, не стало ключом
const PACK: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r d; IFS= read -r n; cd -- "$d" || exit 3; [ -d "$n" ] || { echo not a folder >&2; exit 5; }; command -v tar >/dev/null 2>&1 || { echo no tar on the machine >&2; exit 6; }; tar -c -f - "./$n"'"#;
const UNPACK: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r d; cd -- "$d" || exit 3; command -v tar >/dev/null 2>&1 || { echo no tar on the machine >&2; exit 6; }; tar -x -f -'"#;
const MEASURE: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r f; n=$(find "$f" 2>/dev/null | wc -l); k=$(du -sk -- "$f" 2>/dev/null | cut -f1); [ -n "$k" ] || k=0; echo "$n $k"'"#;
const DELETE_TREE: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r f; if [ -d "$f" ] && [ ! -L "$f" ]; then rm -rf -- "$f"; else rm -f -- "$f"; fi; if [ -e "$f" ] || [ -L "$f" ]; then echo could not remove everything: permission denied >&2; exit 7; fi'"#;
const DELETE: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r f; if [ -d "$f" ] && [ ! -L "$f" ]; then rmdir -- "$f"; else rm -f -- "$f"; fi'"#;

/// Путь на машине: полный, без перевода строки и управляющих знаков (иначе его не передать строкой).
pub fn path_ok(p: &str) -> bool {
    p.starts_with('/') && p.len() <= 4000 && !p.chars().any(|c| c.is_control())
}

/// Имя нового файла или папки: одно звено пути.
pub fn name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= 255 && n != "." && n != ".." && !n.chars().any(|c| c == '/' || c.is_control())
}

pub fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

fn command(r: &Remote, script: &str) -> Command {
    let mut c = Command::new(crate::ssh::exe());
    c.arg("-F").arg(&r.ssh_cfg).args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3"]).arg(&r.alias).arg(script);
    crate::ssh::quiet(&mut c);
    c
}

/// Понятная причина отказа из того, что написали ssh и машина.
fn explain(stderr: &[u8], code: Option<i32>) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("Warning:")).last().unwrap_or("").to_string();
    let low = line.to_lowercase();
    let known = [
        ("permission denied (publickey", crate::lang::t("машина не приняла ключ", "the machine did not accept the key")),
        ("permission denied", crate::lang::t("нет прав: у пользователя на машине нет доступа к этому месту", "permission denied: the user on the machine has no access to this place")),
        ("no such file or directory", crate::lang::t("такого файла или папки нет", "no such file or folder")),
        ("directory not empty", crate::lang::t("папка не пуста - удаляются только пустые папки", "the folder is not empty - only empty folders can be deleted")),
        ("file exists", crate::lang::t("такое имя уже занято", "this name is already taken")),
        ("not a directory", crate::lang::t("это не папка", "this is not a folder")),
        ("is a directory", crate::lang::t("это папка", "this is a folder")),
        ("this is a folder", crate::lang::t("это папка", "this is a folder")),
        ("read-only file system", crate::lang::t("папка доступна только для чтения", "the folder is read-only")),
        ("no space left", crate::lang::t("на машине кончилось место", "the machine is out of space")),
        ("timed out", crate::lang::t("машина не ответила вовремя", "the machine did not answer in time")),
        ("no tar on the machine", crate::lang::t("на машине нет программы tar - папки целиком не передать", "there is no tar on the machine - whole folders cannot be transferred")),
        ("not a folder", crate::lang::t("это не папка", "this is not a folder")),
        ("could not resolve", crate::lang::t("адрес машины не найден", "machine address not found")),
        ("connection refused", crate::lang::t("машина отклонила соединение", "the machine refused the connection")),
        ("connection closed", crate::lang::t("соединение закрылось", "the connection was closed")),
    ];
    if let Some((_, text)) = known.iter().find(|(en, _)| low.contains(en)) {
        return text.to_string();
    }
    if line.is_empty() {
        tr!("не получилось (код {})", "failed (code {})", code.map(|c| c.to_string()).unwrap_or_else(|| "?".into()))
    } else {
        line.chars().take(200).collect()
    }
}

/// Что пишется сценарию после строк с путями: содержимое файла или поток tar с папкой.
type Feed = Box<dyn FnOnce(&mut dyn Write) -> std::io::Result<()> + Send>;

/// Запускает сценарий: `lines` уходят ему первыми строками ввода, затем `body` (содержимое файла).
/// Вывод сценария возвращается целиком.
fn run(r: &Remote, script: &str, lines: &[&str], body: Option<&Path>) -> Result<Vec<u8>, String> {
    let feed = body.map(|p| {
        let p = p.to_path_buf();
        Box::new(move |w: &mut dyn Write| std::io::copy(&mut std::fs::File::open(p)?, w).map(|_| ())) as Feed
    });
    run_feed(r, script, lines, feed)
}

fn run_feed(r: &Remote, script: &str, lines: &[&str], feed: Option<Feed>) -> Result<Vec<u8>, String> {
    let mut child = command(r, script).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| tr!("ssh не запустился: {e}", "ssh did not start: {e}"))?;
    let mut input = child.stdin.take().ok_or(crate::lang::t("нет связи с ssh", "no connection to ssh"))?;
    let head: String = lines.iter().map(|l| format!("{l}\n")).collect();
    // ввод пишется отдельным потоком: иначе большой файл упрётся в непрочитанный вывод
    let writer = std::thread::spawn(move || -> std::io::Result<()> {
        input.write_all(head.as_bytes())?;
        if let Some(f) = feed {
            f(&mut input)?;
        }
        Ok(())
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let wrote = writer.join().unwrap_or_else(|_| Ok(()));
    if !out.status.success() {
        return Err(explain(&out.stderr, out.status.code()));
    }
    wrote.map_err(|e| tr!("не удалось прочитать файл на этом компьютере: {e}", "could not read the file on this computer: {e}"))?;
    Ok(out.stdout)
}

/// Содержимое папки: её настоящий путь (после перехода по ссылкам) и записи, папки первыми.
pub fn list(r: &Remote, dir: &str) -> Result<(String, Vec<Entry>), String> {
    // «~» - домашняя папка пользователя: сценарий получает пустую строку и берёт $HOME
    let home = dir == "~";
    if !home && !path_ok(dir) {
        return Err(crate::lang::t("недопустимый путь", "invalid path").into());
    }
    let out = run(r, LIST, &[if home { "" } else { dir }], None)?;
    Ok(parse_list(&String::from_utf8_lossy(&out), dir))
}

pub fn parse_list(text: &str, asked: &str) -> (String, Vec<Entry>) {
    let mut lines = text.lines();
    let real = lines.next().map(str::trim).filter(|p| path_ok(p)).unwrap_or(asked).to_string();
    let mut entries = Vec::new();
    for line in lines {
        let parts: Vec<&str> = line.splitn(4, '\t').collect();
        let e = if let [kind, size, time, name] = parts.as_slice() {
            // ответ find: вид, размер, время, имя
            Entry { name: name.to_string(), kind: kind.chars().next().unwrap_or('?'), size: size.parse().unwrap_or(0), mtime: time.split('.').next().and_then(|t| t.parse().ok()).unwrap_or(0) }
        } else {
            // запасной ответ ls: только имена, у папок косая черта в конце
            let dir = line.ends_with('/');
            Entry { name: line.trim_end_matches('/').to_string(), kind: if dir { 'd' } else { 'f' }, size: 0, mtime: 0 }
        };
        if name_ok(&e.name) && entries.len() < 5000 {
            entries.push(e);
        }
    }
    entries.sort_by(|a, b| (a.kind != 'd').cmp(&(b.kind != 'd')).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    (real, entries)
}

/// Скачивает файл с машины в файл на этом компьютере.
pub fn download(r: &Remote, file: &str, to: &Path) -> Result<(), String> {
    if !path_ok(file) {
        return Err(crate::lang::t("недопустимый путь", "invalid path").into());
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // у каждого скачивания свой временный файл: два одновременных не мешают друг другу
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut part = to.as_os_str().to_owned();
    part.push(format!(".{}-{}.trc-part", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let part = PathBuf::from(part);
    let target = std::fs::File::create(&part).map_err(|e| tr!("не удалось создать файл на этом компьютере: {e}", "could not create the file on this computer: {e}"))?;
    let mut child = command(r, READ).stdin(Stdio::piped()).stdout(Stdio::from(target)).stderr(Stdio::piped()).spawn().map_err(|e| tr!("ssh не запустился: {e}", "ssh did not start: {e}"))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(format!("{file}\n").as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&part);
        return Err(explain(&out.stderr, out.status.code()));
    }
    let _ = std::fs::remove_file(to);
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// Отправляет файл с этого компьютера на машину (существующий файл перезаписывается на месте:
/// его права и владелец остаются прежними).
pub fn upload(r: &Remote, from: &Path, file: &str) -> Result<(), String> {
    if !path_ok(file) {
        return Err(crate::lang::t("недопустимый путь", "invalid path").into());
    }
    if !from.is_file() {
        return Err(crate::lang::t("на этом компьютере такого файла нет", "there is no such file on this computer").into());
    }
    run(r, WRITE, &[file], Some(from)).map(|_| ())
}

pub fn mkdir(r: &Remote, dir: &str, name: &str) -> Result<(), String> {
    if !path_ok(dir) || !name_ok(name) {
        return Err(crate::lang::t("недопустимое имя", "invalid name").into());
    }
    run(r, MKDIR, &[&join(dir, name)], None).map(|_| ())
}

pub fn rename(r: &Remote, dir: &str, old: &str, new: &str) -> Result<(), String> {
    if !path_ok(dir) || !name_ok(old) || !name_ok(new) {
        return Err(crate::lang::t("недопустимое имя", "invalid name").into());
    }
    run(r, RENAME, &[&join(dir, old), &join(dir, new)], None).map(|_| ())
}

/// Удаляет файл или пустую папку; с \`all\` - и папку со всем содержимым. Папки в самом корне
/// (/etc, /home...) целиком не удаляются ни при каких условиях.
pub fn delete(r: &Remote, dir: &str, name: &str, all: bool) -> Result<(), String> {
    if !path_ok(dir) || !name_ok(name) {
        return Err(crate::lang::t("недопустимое имя", "invalid name").into());
    }
    if all && dir.trim_end_matches('/').is_empty() {
        return Err(crate::lang::t("папки в самом корне машины целиком не удаляются", "folders at the very root of the machine are not deleted whole").into());
    }
    run(r, if all { DELETE_TREE } else { DELETE }, &[&join(dir, name)], None).map(|_| ())
}

/// Сколько в папке всего элементов (с ней самой) и сколько она занимает, КБ.
pub fn measure(r: &Remote, dir: &str, name: &str) -> Result<(u64, u64), String> {
    if !path_ok(dir) || !name_ok(name) {
        return Err(crate::lang::t("недопустимое имя", "invalid name").into());
    }
    let out = run(r, MEASURE, &[&join(dir, name)], None)?;
    let text = String::from_utf8_lossy(&out);
    let mut it = text.split_whitespace().map(|x| x.parse::<u64>().unwrap_or(0));
    Ok((it.next().unwrap_or(0), it.next().unwrap_or(0)))
}

/// Итог передачи папки.
#[derive(Default, Debug)]
pub struct Tree {
    pub files: usize,
    pub bytes: u64,
    /// Что пропущено: ссылки, особые файлы, имена, недопустимые на этом компьютере.
    pub skipped: usize,
    /// Машина сообщила о сбое посередине (например, часть файлов не прочитать) - копия неполная.
    pub warning: String,
}

/// Путь записи архива внутри папки \`root\`: только обычные звенья пути, первое - сама папка.
/// Всё, что ведёт выше или в другое место (.., корень, диск), отвергается.
pub fn inside(path: &Path, root: &str) -> Option<PathBuf> {
    use std::path::Component;
    let mut parts = path.components().filter(|c| !matches!(c, Component::CurDir));
    match parts.next() {
        Some(Component::Normal(first)) if first == std::ffi::OsStr::new(root) => {}
        _ => return None,
    }
    let mut rel = PathBuf::new();
    for c in parts {
        match c {
            Component::Normal(x) => rel.push(x),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(rel)
}

/// Свободное имя рядом: «name», «name (2)», «name (3)»...
fn free_name(parent: &Path, name: &str) -> PathBuf {
    let first = parent.join(name);
    if !first.exists() {
        return first;
    }
    (2..1000).map(|n| parent.join(format!("{name} ({n})"))).find(|p| !p.exists()).unwrap_or(first)
}

/// Скачивает папку машины целиком в \`parent\` на этом компьютере. С \`replace\` прежняя копия с тем
/// же именем удаляется (так обновляется кэш перетаскивания), иначе берётся свободное имя.
/// Ссылки и особые файлы не создаются: в копию попадают только папки и обычные файлы.
pub fn download_tree(r: &Remote, dir: &str, name: &str, parent: &Path, replace: bool) -> Result<(PathBuf, Tree), String> {
    use std::io::Read;
    if !path_ok(dir) || !name_ok(name) {
        return Err(crate::lang::t("недопустимое имя", "invalid name").into());
    }
    std::fs::create_dir_all(parent).map_err(|e| tr!("не удалось создать папку на этом компьютере: {e}", "could not create the folder on this computer: {e}"))?;
    let dest = if replace {
        let p = parent.join(name);
        if p.exists() {
            std::fs::remove_dir_all(&p).or_else(|_| std::fs::remove_file(&p)).map_err(|e| tr!("не удалось убрать прежнюю копию: {e}", "could not remove the previous copy: {e}"))?;
        }
        p
    } else {
        free_name(parent, name)
    };
    let mut child = command(r, PACK).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| tr!("ssh не запустился: {e}", "ssh did not start: {e}"))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(format!("{dir}\n{name}\n").as_bytes());
    }
    let mut stderr = child.stderr.take().ok_or(crate::lang::t("нет связи с ssh", "no connection to ssh"))?;
    let errors = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });
    let stdout = child.stdout.take().ok_or(crate::lang::t("нет связи с ssh", "no connection to ssh"))?;
    let mut tree = Tree::default();
    let mut broken = String::new();
    std::fs::create_dir_all(&dest).map_err(|e| tr!("не удалось создать папку на этом компьютере: {e}", "could not create the folder on this computer: {e}"))?;
    let mut archive = tar::Archive::new(stdout);
    match archive.entries() {
        Ok(entries) => {
            for entry in entries {
                let mut entry = match entry {
                    Ok(e) => e,
                    Err(e) => {
                        broken = e.to_string();
                        break;
                    }
                };
                let rel = match entry.path().ok().and_then(|p| inside(&p, name)) {
                    Some(rel) => rel,
                    None => {
                        tree.skipped += 1;
                        continue;
                    }
                };
                let target = dest.join(&rel);
                match entry.header().entry_type() {
                    tar::EntryType::Directory => {
                        if std::fs::create_dir_all(&target).is_err() {
                            tree.skipped += 1;
                        }
                    }
                    tar::EntryType::Regular | tar::EntryType::Continuous if !rel.as_os_str().is_empty() => {
                        let written = target.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::File::create(&target)).and_then(|mut f| std::io::copy(&mut entry, &mut f));
                        match written {
                            Ok(n) => {
                                tree.files += 1;
                                tree.bytes += n;
                            }
                            Err(_) => {
                                let _ = std::fs::remove_file(&target);
                                tree.skipped += 1;
                            }
                        }
                    }
                    _ => tree.skipped += 1,
                }
            }
        }
        Err(e) => broken = e.to_string(),
    }
    // всё, что не дочитано, машине уже не нужно
    let status = if broken.is_empty() {
        child.wait()
    } else {
        let _ = child.kill();
        child.wait()
    };
    let err = errors.join().unwrap_or_default();
    let ok = status.map(|s| s.success()).unwrap_or(false);
    if !ok || !broken.is_empty() {
        let why = if err.iter().any(|b| !b.is_ascii_whitespace()) { explain(&err, None) } else { broken.clone() };
        if tree.files == 0 && tree.skipped == 0 {
            let _ = std::fs::remove_dir_all(&dest);
            return Err(if why.is_empty() { crate::lang::t("папку не удалось получить", "could not get the folder").into() } else { why });
        }
        tree.warning = if why.is_empty() { crate::lang::t("копия может быть неполной", "the copy may be incomplete").into() } else { tr!("копия неполная: {why}", "the copy is incomplete: {why}") };
    }
    Ok((dest, tree))
}

/// Отправляет папку с этого компьютера в папку \`dir\` машины целиком. Файлы с теми же именами
/// на машине перезаписываются, остальное в её папке остаётся.
pub fn upload_tree(r: &Remote, from: &Path, dir: &str) -> Result<Tree, String> {
    let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !path_ok(dir) || !name_ok(&name) {
        return Err(crate::lang::t("недопустимое имя", "invalid name").into());
    }
    if !from.is_dir() {
        return Err(crate::lang::t("на этом компьютере такой папки нет", "there is no such folder on this computer").into());
    }
    let mut tree = Tree::default();
    let mut stack = vec![from.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| e.to_string())?.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => {
                    tree.files += 1;
                    tree.bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
                }
                _ => tree.skipped += 1,
            }
        }
    }
    let (src, root) = (from.to_path_buf(), name.clone());
    let feed: Feed = Box::new(move |w: &mut dyn Write| {
        let mut b = tar::Builder::new(w);
        b.follow_symlinks(false);
        b.append_dir_all(&root, &src)?;
        b.finish()
    });
    run_feed(r, UNPACK, &[dir], Some(feed))?;
    Ok(tree)
}
