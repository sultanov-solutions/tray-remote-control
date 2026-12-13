// Файлы удалённой машины для окна-проводника.
//
// Всё делается обычным ssh с теми же настройками входа, что и опрос: на машине ничего не ставится.
// Сценарии для машины - постоянные строки; пути и имена в командную строку не попадают вовсе, они
// передаются сценарию через стандартный ввод, по одному в строке. Поэтому имя файла с пробелами,
// кавычками или знаком доллара - это просто имя.

pub use trc_core::files::*;
use std::io::Write;

use std::sync::{Arc, Mutex};

/// Сколько байт в файлах папки (или в самом файле) на этом компьютере.
pub fn local_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::metadata(path) else { return 0 };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    std::fs::read_dir(path).map(|it| it.flatten().map(|e| local_size(&e.path())).sum()).unwrap_or(0)
}
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Что на машине: её запись в настройках ssh и файл этих настроек. У пода Kubernetes вместо ssh -
/// `kubectl exec` в его контейнер (`pod`); `alias` тогда - только имя для служебных папок.
#[derive(Clone)]
pub struct Remote {
    pub ssh_cfg: PathBuf,
    pub alias: String,
    pub pod: Option<PodTarget>,
}

/// Контейнер пода, в который входит окно файлов. Имена проверены по правилам Kubernetes.
#[derive(Clone)]
pub struct PodTarget {
    pub cluster: crate::config::Cluster,
    pub ns: String,
    pub pod: String,
    pub container: String,
    /// Прокси через машину (если вход в кластер через неё): ячейка и имя машины в настройках ssh.
    pub socks: Option<(Arc<Mutex<Option<crate::kube::Socks>>>, String)>,
}

impl PodTarget {
    /// Порт прокси, поднятого при первой надобности; `None` - вход напрямую.
    pub fn port(&self, ssh_cfg: &Path) -> Result<Option<u16>, String> {
        match &self.socks {
            Some((slot, alias)) => crate::kube::ensure(slot, ssh_cfg, alias).map(Some),
            None => Ok(None),
        }
    }

    /// Аргументы kubectl для команды в контейнере: `exec -i[t] -n NS POD -c C -- …`.
    pub fn exec_args(&self, tty: bool, argv: &[&str]) -> Vec<String> {
        let mut a: Vec<String> = vec!["exec".into(), if tty { "-it".into() } else { "-i".into() }, "-n".into(), self.ns.clone(), self.pod.clone(), "-c".into(), self.container.clone(), "--".into()];
        a.extend(argv.iter().map(|x| x.to_string()));
        a
    }
}

// папки целиком: упаковка в tar на машине и распаковка там же. Упаковывается содержимое папки
// («.» изнутри неё): так и папка-ссылка передаётся своим содержимым, а имя, начинающееся с
// минуса, не становится ключом
/// Какие из стандартных мест боковой панели есть на машине: пути приходят построчно на вход.
const PLACES: &str = r#"sh -c 'while IFS= read -r p; do [ -d "$p" ] && printf "%s\n" "$p"; done'"#;
fn command(r: &Remote, script: &str) -> Result<Command, String> {
    if let Some(p) = &r.pod {
        let port = p.port(&r.ssh_cfg)?;
        if !crate::kube::kubectl().is_file() {
            return Err(tr!("files.kubectl_was_not_found_next", v1 = crate::kube::kubectl().display()));
        }
        // сценарий - та же строка, что ушла бы оболочке машины по ssh: её разбирает sh контейнера
        return Ok(crate::kube::command(&p.cluster, port, &p.exec_args(false, &["sh", "-c", &pod_script(script)])));
    }
    let mut c = Command::new(crate::ssh::exe());
    c.arg("-F").arg(&r.ssh_cfg).args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3"]).arg(&r.alias).arg(script);
    crate::ssh::quiet(&mut c);
    Ok(c)
}

/// Что пишется сценарию после строк с путями: содержимое файла или поток tar с папкой.
type Feed = Box<dyn FnOnce(&mut dyn Write) -> std::io::Result<()> + Send>;

/// Запускает сценарий: `lines` уходят ему первыми строками ввода, затем `body` (содержимое файла).
/// Вывод сценария возвращается целиком.
fn run(r: &Remote, script: &str, lines: &[&str], body: Option<&Path>) -> Result<Vec<u8>, String> {
    let feed = body.map(|p| {
        let (p, progress) = (p.to_path_buf(), current());
        Box::new(move |w: &mut dyn Write| std::io::copy(&mut std::fs::File::open(p)?, &mut Counting { inner: w, progress }).map(|_| ())) as Feed
    });
    run_feed(r, script, lines, feed)
}

/// Читает поток до конца (иначе пишущий встанет), но хранит не больше `limit` байт.
fn drain(mut pipe: impl std::io::Read + Send + 'static, limit: usize) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let (mut buf, mut chunk) = (Vec::new(), [0u8; 8192]);
        while let Ok(n) = pipe.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if buf.len() < limit {
                buf.extend_from_slice(&chunk[..n.min(limit - buf.len())]);
            }
        }
        buf
    })
}

fn run_feed(r: &Remote, script: &str, lines: &[&str], feed: Option<Feed>) -> Result<Vec<u8>, String> {
    let mut child = command(r, script)?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| tr!("files.the_connection_did_not_start", e = e))?;
    let mut input = child.stdin.take().ok_or(crate::lang::t("files.no_connection_to_ssh"))?;
    let head: String = lines.iter().map(|l| format!("{l}\n")).collect();
    // ввод пишется отдельным потоком: иначе большой файл упрётся в непрочитанный вывод
    let writer = std::thread::spawn(move || -> std::io::Result<()> {
        input.write_all(head.as_bytes())?;
        if let Some(f) = feed {
            f(&mut input)?;
        }
        Ok(())
    });
    let stdout = drain(child.stdout.take().ok_or(crate::lang::t("files.no_connection_to_ssh"))?, MAX_ANSWER);
    let stderr = drain(child.stderr.take().ok_or(crate::lang::t("files.no_connection_to_ssh"))?, MAX_ERRORS);
    let status = child.wait().map_err(|e| e.to_string())?;
    let (out, err) = (stdout.join().unwrap_or_default(), stderr.join().unwrap_or_default());
    let wrote = writer.join().unwrap_or_else(|_| Ok(()));
    // сбой чтения здесь важнее того, что машина ответила на оборванный поток
    if let Err(e) = &wrote {
        if !status.success() && e.kind() != std::io::ErrorKind::BrokenPipe {
            return Err(tr!("files.could_not_read_the_file", e = e));
        }
    }
    if !status.success() {
        return Err(explain(&err, status.code()));
    }
    wrote.map_err(|e| tr!("files.could_not_read_the_file", e = e))?;
    Ok(out)
}

/// Содержимое папки: её настоящий путь (после перехода по ссылкам) и записи, папки первыми.
pub fn list(r: &Remote, dir: &str) -> Result<(String, Vec<Entry>), String> {
    // «~» - домашняя папка пользователя: сценарий получает пустую строку и берёт $HOME
    let home = dir == "~";
    if !home && !path_ok(dir) {
        return Err(crate::lang::t("files.invalid_path").into());
    }
    let out = run(r, LIST, &[if home { "" } else { dir }], None)?;
    Ok(parse_list(&String::from_utf8_lossy(&out), dir))
}

/// Оставляет из путей только папки, которые есть на машине.
pub fn existing(r: &Remote, paths: &[&str]) -> Result<Vec<String>, String> {
    let paths: Vec<&str> = paths.iter().copied().filter(|p| path_ok(p)).take(32).collect();
    let out = run(r, PLACES, &paths, None)?;
    Ok(String::from_utf8_lossy(&out).lines().filter(|l| paths.contains(l)).map(String::from).collect())
}

/// Скачивает файл с машины в файл на этом компьютере.
pub fn download(r: &Remote, file: &str, to: &Path) -> Result<(), String> {
    if !path_ok(file) {
        return Err(crate::lang::t("files.invalid_path").into());
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // у каждого скачивания свой временный файл: два одновременных не мешают друг другу
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut part = to.as_os_str().to_owned();
    part.push(format!(".{}-{}.trc-part", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let part = PathBuf::from(part);
    let mut target = std::fs::File::create(&part).map_err(|e| tr!("files.could_not_create_the_file", e = e))?;
    let mut child = command(r, READ).inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| tr!("files.the_connection_did_not_start", e = e))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(format!("{file}\n").as_bytes());
    }
    let stderr = drain(child.stderr.take().ok_or(crate::lang::t("files.no_connection_to_ssh"))?, MAX_ERRORS);
    // не больше MAX_BYTES: «файл» может оказаться бесконечным (ссылка на /dev/zero и т.п.)
    let mut stdout = child.stdout.take().ok_or(crate::lang::t("files.no_connection_to_ssh"))?;
    let copied = std::io::copy(&mut std::io::Read::take(&mut stdout, MAX_BYTES + 1), &mut counting(&mut target));
    let too_big = matches!(copied, Ok(n) if n > MAX_BYTES);
    if too_big {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let err = stderr.join().unwrap_or_default();
    drop(target);
    if too_big || copied.is_err() || !status.success() {
        let _ = std::fs::remove_file(&part);
        return Err(if too_big {
            tr!("files.the_file_is_larger_than", v1 = MAX_BYTES >> 30)
        } else if let Err(e) = copied {
            tr!("files.could_not_write_the_file", e = e)
        } else {
            explain(&err, status.code())
        });
    }
    mark_downloaded(&part);
    let _ = std::fs::remove_file(to);
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// Отправляет файл с этого компьютера на машину (существующий файл перезаписывается на месте:
/// его права и владелец остаются прежними).
/// Записывает данные из памяти в файл на машине - без временного файла на этом компьютере.
pub fn upload_bytes(r: &Remote, data: Vec<u8>, file: &str) -> Result<(), String> {
    if !path_ok(file) {
        return Err(crate::lang::t("files.invalid_path").into());
    }
    run_feed(r, WRITE, &[file], Some(Box::new(move |w: &mut dyn Write| w.write_all(&data)))).map(|_| ())
}

/// Начало обычного файла на машине: его полный размер и первые `limit` байт. Устройства, каналы
/// и прочее, что можно читать бесконечно, не читаются вовсе.
pub fn read_head(r: &Remote, file: &str, limit: usize) -> Result<(u64, Vec<u8>), String> {
    if !path_ok(file) {
        return Err(crate::lang::t("files.invalid_path").into());
    }
    let script = format!(r#"sh -c 'IFS= read -r f; [ -f "$f" ] || {{ echo not a regular file >&2; exit 5; }}; wc -c < "$f"; head -c {limit} -- "$f"'"#);
    let out = run(r, &script, &[file], None)?;
    let at = out.iter().position(|b| *b == b'\n').ok_or_else(|| crate::lang::t("files.unexpected_answer_from_the_machine").to_string())?;
    let size = String::from_utf8_lossy(&out[..at]).trim().parse::<u64>().map_err(|_| crate::lang::t("files.unexpected_answer_from_the_machine").to_string())?;
    Ok((size, out[at + 1..].to_vec()))
}

pub fn upload(r: &Remote, from: &Path, file: &str) -> Result<(), String> {
    if !path_ok(file) {
        return Err(crate::lang::t("files.invalid_path").into());
    }
    if !from.is_file() {
        return Err(crate::lang::t("files.there_is_no_such_file").into());
    }
    run(r, WRITE, &[file], Some(from)).map(|_| ())
}

pub fn mkdir(r: &Remote, dir: &str, name: &str) -> Result<(), String> {
    if !path_ok(dir) || !name_ok(name) {
        return Err(crate::lang::t("files.invalid_name").into());
    }
    run(r, MKDIR, &[&join(dir, name)], None).map(|_| ())
}

pub fn rename(r: &Remote, dir: &str, old: &str, new: &str) -> Result<(), String> {
    if !path_ok(dir) || !name_ok(old) || !name_ok(new) {
        return Err(crate::lang::t("files.invalid_name").into());
    }
    run(r, RENAME, &[&join(dir, old), &join(dir, new)], None).map(|_| ())
}

/// Удаляет файл или пустую папку; с `all` - и папку со всем содержимым. Папки в самом корне
/// (/etc, /home...) целиком не удаляются ни при каких условиях.
pub fn delete(r: &Remote, dir: &str, name: &str, all: bool) -> Result<(), String> {
    if !path_ok(dir) || !name_ok(name) {
        return Err(crate::lang::t("files.invalid_name").into());
    }
    if all && (dir.trim_end_matches('/').is_empty() || dir.split('/').any(|p| p == ".." || p == ".")) {
        return Err(crate::lang::t("files.folders_at_the_very_root").into());
    }
    run(r, if all { DELETE_TREE } else { DELETE }, &[&join(dir, name)], None).map(|_| ())
}

/// Сколько в папке всего элементов (с ней самой) и сколько она занимает, КБ.
pub fn measure(r: &Remote, dir: &str, name: &str) -> Result<(u64, u64), String> {
    if !path_ok(dir) || !name_ok(name) {
        return Err(crate::lang::t("files.invalid_name").into());
    }
    let out = run(r, MEASURE, &[&join(dir, name)], None)?;
    let text = String::from_utf8_lossy(&out);
    let mut it = text.split_whitespace().map(|x| x.parse::<u64>().unwrap_or(0));
    Ok((it.next().unwrap_or(0), it.next().unwrap_or(0)))
}

/// Скачивает папку машины целиком в `parent` на этом компьютере. С `replace` прежняя копия с тем
/// же именем удаляется (так обновляется кэш перетаскивания), иначе берётся свободное имя.
/// Ссылки и особые файлы не создаются: в копию попадают только папки и обычные файлы.
pub fn download_tree(r: &Remote, dir: &str, name: &str, parent: &Path, replace: bool) -> Result<(PathBuf, Tree), String> {
    use std::io::Read;
    if !path_ok(dir) || !name_ok(name) {
        return Err(crate::lang::t("files.invalid_name").into());
    }
    if !local_name_ok(name) {
        return Err(crate::lang::t("files.this_name_is_not_allowed").into());
    }
    std::fs::create_dir_all(parent).map_err(|e| tr!("files.could_not_create_the_folder", e = e))?;
    let dest = if replace {
        let p = parent.join(name);
        if p.parent() != Some(parent) {
            return Err(crate::lang::t("files.invalid_name").into());
        }
        if p.exists() {
            std::fs::remove_dir_all(&p).or_else(|_| std::fs::remove_file(&p)).map_err(|e| tr!("files.could_not_remove_the_previous", e = e))?;
        }
        std::fs::create_dir(&p).map_err(|e| tr!("files.could_not_create_the_folder", e = e))?;
        p
    } else {
        new_dir(parent, name)?
    };
    let mut child = command(r, PACK)?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| tr!("files.the_connection_did_not_start", e = e))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(format!("{dir}\n{name}\n").as_bytes());
    }
    let mut stderr = child.stderr.take().ok_or(crate::lang::t("files.no_connection_to_ssh"))?;
    // сообщения машины читаются до конца (иначе она встанет), но хранятся только первые 64 КБ
    let errors = std::thread::spawn(move || {
        let (mut buf, mut chunk) = (Vec::new(), [0u8; 8192]);
        while let Ok(n) = stderr.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if buf.len() < 64 * 1024 {
                buf.extend_from_slice(&chunk[..n]);
            }
        }
        buf
    });
    let stdout = child.stdout.take().ok_or(crate::lang::t("files.no_connection_to_ssh"))?;
    let mut tree = Tree::default();
    let broken = unpack(stdout, &dest, &mut tree);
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
            return Err(if why.is_empty() { crate::lang::t("files.could_not_get_the_folder").into() } else { why });
        }
        tree.warning = if why.is_empty() { crate::lang::t("files.the_copy_may_be_incomplete").into() } else { tr!("files.the_copy_is_incomplete_why", why = why) };
    }
    if tree.warning.is_empty() && tree.skipped > 0 {
        let n = tree.skipped;
        tree.warning = tr!("files.skipped_n_item_s_links", n = n);
    }
    Ok((dest, tree))
}

/// Сколько займёт папка в потоке tar: заголовок на каждую запись, данные с выравниванием и конец
/// архива. По этому числу считается ход отправки папки.
pub fn local_tar_size(path: &Path) -> u64 {
    fn walk(p: &Path, depth: u32) -> u64 {
        let Ok(meta) = std::fs::symlink_metadata(p) else { return 0 };
        if meta.is_file() {
            512 + meta.len().div_ceil(512) * 512
        } else if meta.is_dir() && depth < 64 {
            512 + std::fs::read_dir(p).map(|it| it.flatten().map(|e| walk(&e.path(), depth + 1)).sum()).unwrap_or(0)
        } else {
            512
        }
    }
    walk(path, 0) + 1024
}

/// Отправляет папку с этого компьютера в папку `dir` машины целиком. Файлы с теми же именами
/// на машине перезаписываются, остальное в её папке остаётся.
pub fn upload_tree(r: &Remote, from: &Path, dir: &str) -> Result<Tree, String> {
    let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !path_ok(dir) || !name_ok(&name) {
        return Err(crate::lang::t("files.invalid_name").into());
    }
    if !from.is_dir() {
        return Err(crate::lang::t("files.there_is_no_such_folder").into());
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
    let (src, root, progress) = (from.to_path_buf(), name.clone(), current());
    let feed: Feed = Box::new(move |w: &mut dyn Write| {
        let mut b = tar::Builder::new(Counting { inner: w, progress });
        b.follow_symlinks(false);
        b.append_dir_all(&root, &src)?;
        b.finish()
    });
    run_feed(r, UNPACK, &[dir], Some(feed))?;
    Ok(tree)
}
