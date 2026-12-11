// Файлы удалённой машины для окна-проводника.
//
// Всё делается обычным ssh с теми же настройками входа, что и опрос: на машине ничего не ставится.
// Сценарии для машины - постоянные строки; пути и имена в командную строку не попадают вовсе, они
// передаются сценарию через стандартный ввод, по одному в строке. Поэтому имя файла с пробелами,
// кавычками или знаком доллара - это просто имя.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Ход передачи для индикатора в окне: сколько байт уже прошло и сколько ожидается (0 - неизвестно).
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub started: Mutex<std::time::Instant>,
}

impl Progress {
    pub fn new() -> Self {
        Progress { done: AtomicU64::new(0), total: AtomicU64::new(0), started: Mutex::new(std::time::Instant::now()) }
    }
    /// Новое действие: счёт с нуля.
    pub fn reset(&self) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        if let Ok(mut s) = self.started.lock() {
            *s = std::time::Instant::now();
        }
    }
}

thread_local! {
    /// Куда считать байты в этом потоке; у фонового скачивания «заранее» счёта нет.
    static CURRENT: std::cell::RefCell<Option<Arc<Progress>>> = const { std::cell::RefCell::new(None) };
}

/// Задаёт счётчик для действий, которые выполняет этот поток.
pub fn track(p: Option<Arc<Progress>>) {
    CURRENT.with(|c| *c.borrow_mut() = p);
}

fn current() -> Option<Arc<Progress>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Добавляет к ожидаемому объёму.
pub fn expect(bytes: u64) {
    if let Some(p) = current() {
        p.total.fetch_add(bytes, Ordering::Relaxed);
    }
}

/// Запись, которая считает прошедшие через неё байты.
struct Counting<W> {
    inner: W,
    progress: Option<Arc<Progress>>,
}

impl<W: Write> Write for Counting<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        if let Some(p) = &self.progress {
            p.done.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn counting<W: Write>(inner: W) -> Counting<W> {
    Counting { inner, progress: current() }
}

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

/// Сценарий для пода: «домашняя» папка - рабочая папка контейнера (там обычно приложение), если
/// это не корень; дальше тот же сценарий, что и для машины.
pub fn pod_script(script: &str) -> String {
    format!("[ \"$PWD\" = / ] || HOME=\"$PWD\"; export HOME; {script}")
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
// папки целиком: упаковка в tar на машине и распаковка там же. Упаковывается содержимое папки
// («.» изнутри неё): так и папка-ссылка передаётся своим содержимым, а имя, начинающееся с
// минуса, не становится ключом
/// Какие из стандартных мест боковой панели есть на машине: пути приходят построчно на вход.
const PLACES: &str = r#"sh -c 'while IFS= read -r p; do [ -d "$p" ] && printf "%s\n" "$p"; done'"#;
const PACK: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r d; IFS= read -r n; cd -- "$d" || exit 3; [ -d "$n" ] || { echo not a folder >&2; exit 5; }; command -v tar >/dev/null 2>&1 || { echo no tar on the machine >&2; exit 6; }; cd -- "./$n" || exit 3; tar -c -f - .'"#;
const UNPACK: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r d; cd -- "$d" || exit 3; command -v tar >/dev/null 2>&1 || { echo no tar on the machine >&2; exit 6; }; tar -x -f -'"#;
const MEASURE: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r f; n=$(find "$f" 2>/dev/null | wc -l); k=$(du -sk --apparent-size -- "$f" 2>/dev/null | cut -f1); [ -n "$k" ] || k=$(du -sk -- "$f" 2>/dev/null | cut -f1); [ -n "$k" ] || k=0; echo "$n $k"'"#;
// перед «rm -rf» путь проверяется с раскрытыми ссылками: папку в самом корне не удалить и через ссылку
const DELETE_TREE: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r f; if [ -d "$f" ] && [ ! -L "$f" ]; then p=$(cd -P -- "$f/.." 2>/dev/null && pwd -P); t=$(cd -P -- "$f" 2>/dev/null && pwd -P); if [ -z "$p" ] || [ "$p" = / ] || [ "$t" = / ]; then echo refusing a top-level folder >&2; exit 8; fi; rm -rf -- "$f"; else rm -f -- "$f"; fi; if [ -e "$f" ] || [ -L "$f" ]; then echo could not remove everything: permission denied >&2; exit 7; fi'"#;
const DELETE: &str = r#"sh -c 'export LC_ALL=C; IFS= read -r f; if [ -d "$f" ] && [ ! -L "$f" ]; then rmdir -- "$f"; else rm -f -- "$f"; fi'"#;

/// Путь на машине: полный, без перевода строки и управляющих знаков (иначе его не передать строкой).
pub fn path_ok(p: &str) -> bool {
    p.starts_with('/') && p.len() <= 4000 && !p.chars().any(|c| c.is_control())
}

/// Имя нового файла или папки: одно звено пути.
pub fn name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= 255 && n != "." && n != ".." && !n.chars().any(|c| c == '/' || c.is_control())
}

/// Имя с машины годится как имя файла или папки на этом компьютере: ровно одно звено пути и ни
/// одного знака, который в Windows означает путь, диск или запрещён в именах. Иначе имя вроде
/// «D:» или «..\..\x» увело бы запись или удаление за пределы выбранной папки. Правило одно для
/// всех систем: так оно проверяется тестами везде, а такие имена на машинах - редкость.
pub fn local_name_ok(n: &str) -> bool {
    use std::path::Component;
    if !name_ok(n) || n.contains(['\\', ':', '<', '>', '"', '|', '?', '*']) || n.ends_with(['.', ' ']) {
        return false;
    }
    let stem = n.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let chars: Vec<char> = stem.chars().collect();
    let numbered = (stem.starts_with("COM") || stem.starts_with("LPT")) && chars.len() == 4 && (chars[3].is_ascii_digit() || "¹²³".contains(chars[3]));
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered {
        return false;
    }
    let mut parts = Path::new(n).components();
    matches!((parts.next(), parts.next()), (Some(Component::Normal(x)), None) if x == std::ffi::OsStr::new(n))
}

pub fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

fn command(r: &Remote, script: &str) -> Result<Command, String> {
    if let Some(p) = &r.pod {
        let port = p.port(&r.ssh_cfg)?;
        if !crate::kube::kubectl().is_file() {
            return Err(tr!("kubectl не найден рядом с программой: {}", "kubectl was not found next to the program: {}", crate::kube::kubectl().display()));
        }
        // сценарий - та же строка, что ушла бы оболочке машины по ssh: её разбирает sh контейнера
        return Ok(crate::kube::command(&p.cluster, port, &p.exec_args(false, &["sh", "-c", &pod_script(script)])));
    }
    let mut c = Command::new(crate::ssh::exe());
    c.arg("-F").arg(&r.ssh_cfg).args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3"]).arg(&r.alias).arg(script);
    crate::ssh::quiet(&mut c);
    Ok(c)
}

/// Понятная причина отказа из того, что написали ssh и машина.
fn explain(stderr: &[u8], code: Option<i32>) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("Warning:")).last().unwrap_or("").to_string();
    let low = line.to_lowercase();
    let known = [
        ("permission denied (publickey", crate::lang::t("машина не приняла ключ", "the machine did not accept the key")),
        ("permission denied", crate::lang::t("нет прав: у пользователя на машине нет доступа к этому месту", "permission denied: the user on the machine has no access to this place")),
        ("executable file not found", crate::lang::t("в контейнере нет оболочки sh: в такой под не войти (образ без оболочки)", "there is no sh shell in the container: this pod cannot be entered (an image without a shell)")),
        ("unable to upgrade connection", crate::lang::t("кластер не дал войти в контейнер (нет прав на exec или контейнер не запущен)", "the cluster did not let us into the container (no exec permission, or the container is not running)")),
        ("container not found", crate::lang::t("контейнер не найден - под пересоздан? Откройте его заново из меню", "container not found - was the pod recreated? Open it again from the menu")),
        ("is forbidden", crate::lang::t("кластер запретил: нет прав на это действие (например, на вход в контейнер)", "the cluster refused: no permission for this action (for example, to enter the container)")),
        ("\" not found", crate::lang::t("пода больше нет - он пересоздан? Откройте его заново из меню", "the pod is gone - was it recreated? Open it again from the menu")),
        ("unable to connect to the server", crate::lang::t("сервер API кластера не отвечает", "the cluster API server is not answering")),
        ("can't cd to", crate::lang::t("такой папки нет или к ней нет доступа", "no such folder, or no access to it")),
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
        ("refusing a top-level folder", crate::lang::t("папки в самом корне машины целиком не удаляются", "folders in the root of a machine are never deleted whole")),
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

/// Сколько машина может вернуть в ответ на короткую команду (список папки и т.п.) и в сообщениях.
const MAX_ANSWER: usize = 16 << 20;
const MAX_ERRORS: usize = 64 << 10;

fn run_feed(r: &Remote, script: &str, lines: &[&str], feed: Option<Feed>) -> Result<Vec<u8>, String> {
    let mut child = command(r, script)?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| tr!("связь не запустилась: {e}", "the connection did not start: {e}"))?;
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
    let stdout = drain(child.stdout.take().ok_or(crate::lang::t("нет связи с ssh", "no connection to ssh"))?, MAX_ANSWER);
    let stderr = drain(child.stderr.take().ok_or(crate::lang::t("нет связи с ssh", "no connection to ssh"))?, MAX_ERRORS);
    let status = child.wait().map_err(|e| e.to_string())?;
    let (out, err) = (stdout.join().unwrap_or_default(), stderr.join().unwrap_or_default());
    let wrote = writer.join().unwrap_or_else(|_| Ok(()));
    // сбой чтения здесь важнее того, что машина ответила на оборванный поток
    if let Err(e) = &wrote {
        if !status.success() && e.kind() != std::io::ErrorKind::BrokenPipe {
            return Err(tr!("не удалось прочитать файл на этом компьютере: {e}", "could not read the file on this computer: {e}"));
        }
    }
    if !status.success() {
        return Err(explain(&err, status.code()));
    }
    wrote.map_err(|e| tr!("не удалось прочитать файл на этом компьютере: {e}", "could not read the file on this computer: {e}"))?;
    Ok(out)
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

/// Оставляет из путей только папки, которые есть на машине.
pub fn existing(r: &Remote, paths: &[&str]) -> Result<Vec<String>, String> {
    let paths: Vec<&str> = paths.iter().copied().filter(|p| path_ok(p)).take(32).collect();
    let out = run(r, PLACES, &paths, None)?;
    Ok(String::from_utf8_lossy(&out).lines().filter(|l| paths.contains(l)).map(String::from).collect())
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
    let mut target = std::fs::File::create(&part).map_err(|e| tr!("не удалось создать файл на этом компьютере: {e}", "could not create the file on this computer: {e}"))?;
    let mut child = command(r, READ).inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| tr!("связь не запустилась: {e}", "the connection did not start: {e}"))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(format!("{file}\n").as_bytes());
    }
    let stderr = drain(child.stderr.take().ok_or(crate::lang::t("нет связи с ssh", "no connection to ssh"))?, MAX_ERRORS);
    // не больше MAX_BYTES: «файл» может оказаться бесконечным (ссылка на /dev/zero и т.п.)
    let mut stdout = child.stdout.take().ok_or(crate::lang::t("нет связи с ssh", "no connection to ssh"))?;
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
            tr!("файл больше {} ГБ - скачивание остановлено", "the file is larger than {} GB - download stopped", MAX_BYTES >> 30)
        } else if let Err(e) = copied {
            tr!("не удалось записать файл на этом компьютере: {e}", "could not write the file on this computer: {e}")
        } else {
            explain(&err, status.code())
        });
    }
    mark_downloaded(&part);
    let _ = std::fs::remove_file(to);
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// Помечает файл как скачанный из сети (Windows): открывая программу или сценарий из него, система
/// предупредит, как предупреждает о файлах из браузера.
pub fn mark_downloaded(file: &Path) {
    if cfg!(windows) {
        let mut stream = file.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(PathBuf::from(stream), "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}

/// Отправляет файл с этого компьютера на машину (существующий файл перезаписывается на месте:
/// его права и владелец остаются прежними).
/// Записывает данные из памяти в файл на машине - без временного файла на этом компьютере.
pub fn upload_bytes(r: &Remote, data: Vec<u8>, file: &str) -> Result<(), String> {
    if !path_ok(file) {
        return Err(crate::lang::t("недопустимый путь", "invalid path").into());
    }
    run_feed(r, WRITE, &[file], Some(Box::new(move |w: &mut dyn Write| w.write_all(&data)))).map(|_| ())
}

/// Начало обычного файла на машине: его полный размер и первые `limit` байт. Устройства, каналы
/// и прочее, что можно читать бесконечно, не читаются вовсе.
pub fn read_head(r: &Remote, file: &str, limit: usize) -> Result<(u64, Vec<u8>), String> {
    if !path_ok(file) {
        return Err(crate::lang::t("недопустимый путь", "invalid path").into());
    }
    let script = format!(r#"sh -c 'IFS= read -r f; [ -f "$f" ] || {{ echo not a regular file >&2; exit 5; }}; wc -c < "$f"; head -c {limit} -- "$f"'"#);
    let out = run(r, &script, &[file], None)?;
    let at = out.iter().position(|b| *b == b'\n').ok_or_else(|| crate::lang::t("непонятный ответ машины", "unexpected answer from the machine").to_string())?;
    let size = String::from_utf8_lossy(&out[..at]).trim().parse::<u64>().map_err(|_| crate::lang::t("непонятный ответ машины", "unexpected answer from the machine").to_string())?;
    Ok((size, out[at + 1..].to_vec()))
}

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

/// Удаляет файл или пустую папку; с `all` - и папку со всем содержимым. Папки в самом корне
/// (/etc, /home...) целиком не удаляются ни при каких условиях.
pub fn delete(r: &Remote, dir: &str, name: &str, all: bool) -> Result<(), String> {
    if !path_ok(dir) || !name_ok(name) {
        return Err(crate::lang::t("недопустимое имя", "invalid name").into());
    }
    if all && (dir.trim_end_matches('/').is_empty() || dir.split('/').any(|p| p == ".." || p == ".")) {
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

/// Путь записи архива внутри скачиваемой папки: только обычные звенья пути, каждое - допустимое
/// здесь имя. Всё, что ведёт выше или в другое место (.., корень, диск), отвергается.
pub fn inside(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut rel = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Normal(x) if x.to_str().map(local_name_ok).unwrap_or(false) => rel.push(x),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(rel)
}

/// Создаёт новую пустую папку рядом: «name», «name (2)», «name (3)»... Создание и проверка - одно
/// действие, поэтому два скачивания одновременно не попадут в одну папку.
fn new_dir(parent: &Path, name: &str) -> Result<PathBuf, String> {
    for n in 1..1000 {
        let p = if n == 1 { parent.join(name) } else { parent.join(format!("{name} ({n})")) };
        match std::fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(tr!("не удалось создать папку на этом компьютере: {e}", "could not create the folder on this computer: {e}")),
        }
    }
    Err(crate::lang::t("на этом компьютере уже слишком много копий с таким именем", "there are already too many copies with this name on this computer").into())
}

/// Сколько папка с машины может принести самое большее: защита от бесконечного потока.
const MAX_ENTRIES: usize = 1_000_000;
const MAX_BYTES: u64 = 64 << 30;

/// Скачивает папку машины целиком в `parent` на этом компьютере. С `replace` прежняя копия с тем
/// же именем удаляется (так обновляется кэш перетаскивания), иначе берётся свободное имя.
/// Ссылки и особые файлы не создаются: в копию попадают только папки и обычные файлы.
pub fn download_tree(r: &Remote, dir: &str, name: &str, parent: &Path, replace: bool) -> Result<(PathBuf, Tree), String> {
    use std::io::Read;
    if !path_ok(dir) || !name_ok(name) {
        return Err(crate::lang::t("недопустимое имя", "invalid name").into());
    }
    if !local_name_ok(name) {
        return Err(crate::lang::t("такое имя недопустимо на этом компьютере", "this name is not allowed on this computer").into());
    }
    std::fs::create_dir_all(parent).map_err(|e| tr!("не удалось создать папку на этом компьютере: {e}", "could not create the folder on this computer: {e}"))?;
    let dest = if replace {
        let p = parent.join(name);
        if p.parent() != Some(parent) {
            return Err(crate::lang::t("недопустимое имя", "invalid name").into());
        }
        if p.exists() {
            std::fs::remove_dir_all(&p).or_else(|_| std::fs::remove_file(&p)).map_err(|e| tr!("не удалось убрать прежнюю копию: {e}", "could not remove the previous copy: {e}"))?;
        }
        std::fs::create_dir(&p).map_err(|e| tr!("не удалось создать папку на этом компьютере: {e}", "could not create the folder on this computer: {e}"))?;
        p
    } else {
        new_dir(parent, name)?
    };
    let mut child = command(r, PACK)?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| tr!("связь не запустилась: {e}", "the connection did not start: {e}"))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(format!("{dir}\n{name}\n").as_bytes());
    }
    let mut stderr = child.stderr.take().ok_or(crate::lang::t("нет связи с ssh", "no connection to ssh"))?;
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
    let stdout = child.stdout.take().ok_or(crate::lang::t("нет связи с ssh", "no connection to ssh"))?;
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
            return Err(if why.is_empty() { crate::lang::t("папку не удалось получить", "could not get the folder").into() } else { why });
        }
        tree.warning = if why.is_empty() { crate::lang::t("копия может быть неполной", "the copy may be incomplete").into() } else { tr!("копия неполная: {why}", "the copy is incomplete: {why}") };
    }
    if tree.warning.is_empty() && tree.skipped > 0 {
        let n = tree.skipped;
        tree.warning = tr!("пропущено элементов: {n} (ссылки, особые файлы или имена, недопустимые на этом компьютере)", "skipped {n} item(s): links, special files or names not allowed on this computer");
    }
    Ok((dest, tree))
}

/// Распаковывает поток tar с содержимым папки в `dest`: только папки, обычные файлы и вторые имена
/// файлов (копией). Всё, что ведёт за пределы `dest`, ссылки и особые файлы пропускаются.
/// Возвращает описание сбоя потока (пусто - поток прочитан до конца).
pub fn unpack<R: std::io::Read>(reader: R, dest: &Path, tree: &mut Tree) -> String {
    let mut broken = String::new();
    let mut archive = tar::Archive::new(TarGuard::new(reader));
    let mut seen = 0usize;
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
                seen += 1;
                if seen > MAX_ENTRIES || tree.bytes >= MAX_BYTES {
                    broken = tr!("остановлено: больше {} элементов или {} ГБ", "stopped: more than {} items or {} GB", MAX_ENTRIES, MAX_BYTES >> 30);
                    break;
                }
                let rel = match entry.path().ok().and_then(|p| inside(&p)) {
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
                        let written = target.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::File::create(&target)).and_then(|f| std::io::copy(&mut std::io::Read::take(&mut entry, MAX_BYTES - tree.bytes), &mut counting(f)));
                        match written {
                            Ok(n) => {
                                mark_downloaded(&target);
                                tree.files += 1;
                                tree.bytes += n;
                            }
                            Err(_) => {
                                let _ = std::fs::remove_file(&target);
                                tree.skipped += 1;
                            }
                        }
                    }
                    // второе имя того же файла (жёсткая ссылка): копия уже скачанного файла
                    tar::EntryType::Link if !rel.as_os_str().is_empty() => {
                        let from = entry.link_name().ok().flatten().and_then(|l| inside(&l)).map(|l| dest.join(l));
                        let copied = from.filter(|f| f.is_file()).map(|f| target.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::copy(f, &target)));
                        match copied {
                            Some(Ok(n)) => {
                                tree.files += 1;
                                tree.bytes += n;
                            }
                            _ => tree.skipped += 1,
                        }
                    }
                    _ => tree.skipped += 1,
                }
            }
        }
        Err(e) => broken = e.to_string(),
    }
    broken
}

/// Самое большее для служебной записи архива (длинное имя, расширенные заголовки): их библиотека
/// tar читает в память целиком, и машина могла бы объявить запись в гигабайты.
pub const MAX_META: u64 = 1 << 20;

/// Проверка потока tar до того, как его увидит библиотека: следит за границами записей и обрывает
/// поток, если служебная запись (L, K, x, g) объявлена больше MAX_META. Сами данные не трогает.
pub struct TarGuard<R> {
    inner: R,
    /// Сколько байт текущей записи (с выравниванием до 512) ещё пропустить до следующего заголовка.
    skip: u64,
    /// Сколько из них - сами данные записи (а не выравнивание).
    data: u64,
    head: Vec<u8>,
    /// Содержимое текущей записи PAX (x): в ней может быть size= для следующего файла.
    pax: Option<Vec<u8>>,
    /// Размер следующего файла из записи PAX: он заменяет размер из заголовка, как и в библиотеке.
    pax_size: Option<u64>,
}

impl<R> TarGuard<R> {
    pub fn new(inner: R) -> Self {
        TarGuard { inner, skip: 0, data: 0, head: Vec::with_capacity(512), pax: None, pax_size: None }
    }
}

fn bad(text: &'static str, en: &'static str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, crate::lang::t(text, en))
}

/// Размер из заголовка tar: восьмеричные цифры или, если старший бит первого байта поднят, двоичное
/// число (так пишут размеры больше 8 ГБ). Значение больше 64 бит - не размер, а подлог.
pub fn header_size(field: &[u8]) -> Option<u64> {
    if field.first().map(|b| b & 0x80 != 0).unwrap_or(false) {
        let (high, low) = field.split_at(field.len().saturating_sub(8));
        if high.first().map(|b| b & 0x7f != 0).unwrap_or(false) || high.iter().skip(1).any(|b| *b != 0) {
            return None;
        }
        Some(low.iter().fold(0u64, |n, b| (n << 8) | *b as u64))
    } else {
        field.iter().skip_while(|b| **b == b' ').take_while(|b| (b'0'..=b'7').contains(b)).try_fold(0u64, |n, b| n.checked_mul(8)?.checked_add((b - b'0') as u64))
    }
}

/// size= из записи PAX («длина ключ=значение\n» подряд).
fn pax_size(record: &[u8]) -> Option<u64> {
    let text = String::from_utf8_lossy(record);
    text.lines().filter_map(|l| l.split_once(' ').map(|(_, kv)| kv)).find_map(|kv| kv.strip_prefix("size=")).and_then(|v| v.trim().parse().ok())
}

impl<R: std::io::Read> std::io::Read for TarGuard<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        let mut rest = &buf[..n];
        while !rest.is_empty() {
            if self.skip > 0 {
                let k = (self.skip.min(rest.len() as u64)) as usize;
                let body = (self.data.min(k as u64)) as usize;
                if let Some(pax) = self.pax.as_mut() {
                    pax.extend_from_slice(&rest[..body]);
                }
                self.data -= body as u64;
                self.skip -= k as u64;
                rest = &rest[k..];
                if self.skip == 0 {
                    if let Some(pax) = self.pax.take() {
                        self.pax_size = pax_size(&pax);
                    }
                }
                continue;
            }
            let k = (512 - self.head.len()).min(rest.len());
            self.head.extend_from_slice(&rest[..k]);
            rest = &rest[k..];
            if self.head.len() < 512 {
                break;
            }
            let kind = self.head[156];
            let size = header_size(&self.head[124..136]);
            let empty = self.head.iter().all(|b| *b == 0);
            self.head.clear();
            if empty {
                continue;
            }
            let Some(mut size) = size else { return Err(bad("неверный размер в заголовке архива - поток остановлен", "invalid size in an archive header - stream stopped")) };
            let meta = matches!(kind, b'L' | b'K' | b'x' | b'g');
            if meta && size > MAX_META {
                return Err(bad("служебная запись архива слишком велика - поток остановлен", "an archive metadata record is too large - stream stopped"));
            }
            if kind == b'x' {
                self.pax = Some(Vec::with_capacity(size as usize));
            } else if !meta {
                if let Some(s) = self.pax_size.take() {
                    size = s;
                }
            }
            self.data = size;
            self.skip = size.div_ceil(512).checked_mul(512).ok_or_else(|| bad("неверный размер в заголовке архива - поток остановлен", "invalid size in an archive header - stream stopped"))?;
            if self.skip == 0 {
                if let Some(pax) = self.pax.take() {
                    self.pax_size = pax_size(&pax);
                }
            }
        }
        Ok(n)
    }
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
