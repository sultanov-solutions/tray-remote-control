//! Обновление программы из выпусков на GitHub: проверка, скачивание с проверкой SHA-256 и замена
//! файлов, пока значок закрыт.
//!
//! Сеть - через системный `curl` (он есть в Windows 10/11, macOS и Linux), распаковка - через
//! системный `tar` (Windows, Linux) или `ditto` (macOS): своих библиотек для этого не нужно.
//!
//! Порядок: значок узнаёт о выпуске (`check`), скачивает архив и сверяет его сумму (`download`),
//! копирует программу окна в служебную папку и запускает её с `--update`, а сам закрывается.
//! Процесс обновления (`apply`) ждёт, пока значок закроется, переносит прежние файлы программы в
//! папку `.trc-previous`, кладёт новые и запускает значок. Не вышло - прежние файлы возвращаются на
//! место и запускается прежняя версия. Заменяются только файлы самой программы: настройки, журналы
//! и чужие файлы в той же папке не трогаются.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Откуда брать выпуски.
pub const REPO: &str = "sultanov-solutions/tray-remote-control";

/// Выпуск новее этой версии.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub tag: String,
    /// Что нового: текст выпуска (раздел CHANGELOG).
    pub notes: String,
    pub archive_url: String,
    pub sum_url: String,
    pub archive_name: String,
}

/// Версия этой программы.
pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Коммит, из которого собрана программа (вшивает сборка на GitHub); пусто - собрана руками.
pub fn commit() -> &'static str {
    option_env!("TRC_COMMIT").unwrap_or("")
}

/// Версия для людей: у сборок с GitHub - с коротким коммитом, `0.4.2+a1b2c3d`.
pub fn current_full() -> String {
    match commit().get(..7) {
        Some(c) => format!("{}+{c}", current()),
        None => current().into(),
    }
}

/// Версия как три числа; что не разобрать - нули.
pub fn parse_version(v: &str) -> (u64, u64, u64) {
    let mut it = v.trim().trim_start_matches('v').split(['.', '-', '+']).map(|x| x.parse::<u64>().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}

/// Имя архива выпуска для этой системы.
pub fn archive_name(tag: &str) -> String {
    let platform = if cfg!(windows) {
        "windows-x86_64.zip"
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "macos-arm64.zip"
        } else {
            "macos-x86_64.zip"
        }
    } else {
        "linux-x86_64.tar.gz"
    };
    format!("tray-remote-control-{tag}-{platform}")
}

/// Папка для скачанного и для копии программы обновления.
pub fn work_dir() -> PathBuf {
    crate::ssh::config_path().with_file_name("update")
}

pub fn curl() -> PathBuf {
    if cfg!(windows) {
        let sys = std::env::var("WINDIR").map(|w| PathBuf::from(w).join("System32").join("curl.exe")).unwrap_or_default();
        if sys.is_file() {
            return sys;
        }
    }
    PathBuf::from("curl")
}

/// Проверочный адрес вместо GitHub (`TRC_UPDATE_URL`): только для проверки обновления на этом
/// компьютере; с ним разрешены и адреса file://.
fn test_source() -> Option<String> {
    std::env::var("TRC_UPDATE_URL").ok().filter(|s| !s.is_empty())
}

/// Адрес файла выпуска допустим: файлы выпусков этого репозитория на GitHub (или file:// при
/// проверке).
fn release_url_ok(url: &str) -> bool {
    url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) || (test_source().is_some() && url.starts_with("file://"))
}

/// Скачивает адрес в память или в файл. curl не читает свои файлы настроек (-q), не разворачивает
/// шаблоны в адресе (--globoff), ходит только по https и не берёт больше 200 МБ.
fn fetch(url: &str, to: Option<&Path>, timeout: u64) -> Result<Vec<u8>, String> {
    let file_ok = test_source().is_some();
    if !(url.starts_with("https://") || (file_ok && url.starts_with("file://"))) {
        return Err(format!("not an https address: {url}"));
    }
    let mut cmd = Command::new(curl());
    cmd.args(["-q", "-sSfL", "--globoff", "--max-filesize", "209715200", "--proto", if file_ok { "=https,file" } else { "=https" }, "--proto-redir", "=https", "-m", &timeout.to_string(), "-H", "Accept: application/vnd.github+json", "-A", "tray-remote-control-updater"]);
    if let Some(f) = to {
        cmd.arg("-o").arg(f);
    }
    cmd.arg(url);
    crate::ssh::quiet(&mut cmd);
    let out = crate::ssh::run_limited(cmd, Duration::from_secs(timeout + 5), 4 << 20);
    if out.code != 0 {
        let err = crate::ssh::first_line(&out.err);
        return Err(if out.code == -1 && out.err.is_empty() {
            crate::lang::t("не удалось запустить curl", "could not start curl").into()
        } else if err.ends_with("error: 403") || err.ends_with("error: 429") {
            // без входа GitHub даёт 60 запросов в час на внешний адрес, общий для всей сети
            crate::lang::t("GitHub временно ограничил запросы с вашего адреса - попробуйте через час", "GitHub has temporarily limited requests from your address - try again in an hour").into()
        } else {
            tr!("сеть: {}", "network: {}", err)
        });
    }
    Ok(out.out.into_bytes())
}

/// Разбирает ответ GitHub о последнем выпуске; `None` - новее этой версии нет.
pub fn parse_latest(json: &str, current: &str) -> Result<Option<Release>, String> {
    let v: Value = serde_json::from_str(json).map_err(|_| crate::lang::t("непонятный ответ GitHub", "unexpected answer from GitHub").to_string())?;
    let tag = v["tag_name"].as_str().unwrap_or("").to_string();
    if tag.is_empty() || v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return Ok(None);
    }
    if parse_version(&tag) <= parse_version(current) {
        return Ok(None);
    }
    release_of(&v, tag.trim_start_matches('v').to_string(), tag)
}

/// Разбирает ответ GitHub о ночной сборке (выпуск `nightly`); `None` - она ещё собирается или это
/// она и есть (тот же коммит).
pub fn parse_nightly(json: &str, own_commit: &str) -> Result<Option<Release>, String> {
    let v: Value = serde_json::from_str(json).map_err(|_| crate::lang::t("непонятный ответ GitHub", "unexpected answer from GitHub").to_string())?;
    if v["tag_name"].as_str() != Some("nightly") {
        return Ok(None);
    }
    // строку «commit: …» выпуск получает, только когда выложены архивы всех систем
    let commit = v["body"].as_str().unwrap_or("").lines().find_map(|l| l.trim().strip_prefix("commit: ")).map(str::trim).unwrap_or("");
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) || commit == own_commit {
        return Ok(None);
    }
    release_of(&v, format!("nightly {}", &commit[..7]), "nightly".into())
}

/// Архив этой системы и его сумма из ответа о выпуске.
fn release_of(v: &Value, version: String, tag: String) -> Result<Option<Release>, String> {
    let name = archive_name(&tag);
    let url_of = |n: &str| v["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"].as_str() == Some(n))).and_then(|x| x["browser_download_url"].as_str()).map(String::from);
    let archive_url = url_of(&name).ok_or_else(|| tr!("в выпуске {tag} нет архива для этой системы", "release {tag} has no archive for this system"))?;
    let sum_url = url_of(&format!("{name}.sha256")).ok_or_else(|| tr!("в выпуске {tag} нет контрольной суммы архива", "release {tag} has no checksum for the archive"))?;
    let notes: String = v["body"].as_str().unwrap_or("").chars().filter(|c| !c.is_control() || *c == '\n').take(4000).collect();
    Ok(Some(Release { version, tag, notes, archive_url, sum_url, archive_name: name }))
}

/// Спрашивает GitHub о последнем выпуске, а с `nightly` - о ночной сборке.
pub fn check(nightly: bool) -> Result<Option<Release>, String> {
    let which = if nightly { "tags/nightly" } else { "latest" };
    let url = test_source().unwrap_or_else(|| format!("https://api.github.com/repos/{REPO}/releases/{which}"));
    let body = String::from_utf8_lossy(&fetch(&url, None, 20)?).into_owned();
    if nightly {
        parse_nightly(&body, commit())
    } else {
        parse_latest(&body, current())
    }
}

/// Служебная папка своя, а не общая: на Linux и macOS без HOME она оказалась бы в /tmp, где её мог
/// бы подготовить другой пользователь.
fn work_dir_safe() -> Result<PathBuf, String> {
    if !cfg!(windows) && std::env::var("HOME").map(|h| h.is_empty()).unwrap_or(true) {
        return Err("HOME is not set - updates are not done without a private folder".into());
    }
    let dir = work_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

/// Скачивает архив выпуска и сверяет его SHA-256 с файлом суммы из того же выпуска. Возвращает
/// путь к архиву и его сумму (она сверяется ещё раз перед распаковкой).
pub fn download(r: &Release) -> Result<(PathBuf, String), String> {
    let dir = work_dir_safe()?;
    if r.archive_name.contains(['/', '\\']) || r.archive_name.contains("..") || r.archive_name.is_empty() {
        return Err("bad archive name".into());
    }
    if !release_url_ok(&r.archive_url) || !release_url_ok(&r.sum_url) {
        return Err(crate::lang::t("адрес не из выпусков этой программы - обновление отменено", "the address is not one of this program's releases - the update was cancelled").into());
    }
    let file = dir.join(&r.archive_name);
    let _ = std::fs::remove_file(&file);
    fetch(&r.archive_url, Some(&file), 600)?;
    let sum_text = String::from_utf8_lossy(&fetch(&r.sum_url, None, 30)?).to_string();
    let want = sum_text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    let got = file_sum(&file)?;
    if want.len() != 64 || got != want {
        let _ = std::fs::remove_file(&file);
        return Err(crate::lang::t("контрольная сумма архива не совпала - обновление отменено", "the archive checksum did not match - the update was cancelled").into());
    }
    Ok((file, got))
}

fn file_sum(file: &Path) -> Result<String, String> {
    Ok(hex(&sha256(&std::fs::read(file).map_err(|e| e.to_string())?)))
}

// ---------------------------------------------------------------- замена файлов

/// Папка программы: где лежат её файлы; на macOS - папка, в которой лежит .app.
pub fn install_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    if cfg!(target_os = "macos") {
        // .../Tray Remote Control.app/Contents/MacOS/программа
        let app = dir.parent()?.parent()?;
        if app.extension().map(|e| e == "app").unwrap_or(false) {
            return app.parent().map(Path::to_path_buf);
        }
    }
    Some(dir)
}

/// Можно ли писать в папку программы: проверяется до того, как значок закроется.
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".trc-write-test-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"x").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// Файлы самой программы - их обновление заменяет в любой папке.
const OWNED: &[&str] = &[
    "tray-remote-control", "tray-remote-control.exe", "tray-remote-control-settings", "tray-remote-control-settings.exe",
    "kubectl", "kubectl.exe", "Tray Remote Control.app",
];

/// Папка своя (распакованный архив выпуска, имя начинается с tray-remote-control-): тогда вместе с
/// программой обновляются и описания, лицензии, скиллы. В общей папке (Программы, ~/bin) - только
/// сама программа, чужие README и kubectl не трогаются.
fn own_folder(dir: &Path) -> bool {
    dir.file_name().and_then(|n| n.to_str()).map(|n| n.starts_with("tray-remote-control-")).unwrap_or(false)
}

/// Распаковывает архив в пустую папку средствами системы.
fn extract(archive: &Path, into: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(into);
    std::fs::create_dir_all(into).map_err(|e| e.to_string())?;
    // zip на macOS распаковывает ditto; остальное (zip в Windows, tar.gz везде) - системный tar
    let zip = archive.extension().map(|e| e.eq_ignore_ascii_case("zip")).unwrap_or(false);
    let mut cmd = if cfg!(target_os = "macos") && zip {
        let mut c = Command::new("/usr/bin/ditto");
        c.arg("-x").arg("-k").arg(archive).arg(into);
        c
    } else {
        let tar = if cfg!(windows) { std::env::var("WINDIR").map(|w| PathBuf::from(w).join("System32").join("tar.exe")).unwrap_or_else(|_| PathBuf::from("tar")) } else { PathBuf::from("tar") };
        let mut c = Command::new(tar);
        c.arg("-xf").arg(archive).arg("-C").arg(into);
        c
    };
    crate::ssh::quiet(&mut cmd);
    let out = crate::ssh::run_limited(cmd, Duration::from_secs(300), 1 << 20);
    if out.code != 0 {
        return Err(tr!("архив не распаковался: {}", "the archive could not be unpacked: {}", crate::ssh::first_line(&out.err)));
    }
    Ok(())
}

/// Папка с файлами выпуска внутри распакованного архива: единственная настоящая папка верхнего
/// уровня (ссылки не в счёт).
fn release_root(unpacked: &Path) -> Result<PathBuf, String> {
    let dirs: Vec<PathBuf> = std::fs::read_dir(unpacked).map_err(|e| e.to_string())?.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.path()).collect();
    match dirs.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(crate::lang::t("в архиве не одна папка выпуска", "the archive does not hold exactly one release folder").into()),
    }
}

fn is_running(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if h.is_null() {
                return false;
            }
            let alive = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
            CloseHandle(h);
            alive
        }
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as i32, 0) == 0
    }
}

fn remove(p: &Path) -> std::io::Result<()> {
    if p.is_dir() && !p.is_symlink() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    }
}

/// Значок, который запустить после замены.
pub fn tray_path(dir: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        dir.join("Tray Remote Control.app").join("Contents").join("MacOS").join("tray-remote-control")
    } else {
        dir.join(if cfg!(windows) { "tray-remote-control.exe" } else { "tray-remote-control" })
    }
}

/// Замена файлов программы в `dir` файлами из архива; запускается, когда значок `tray_pid`
/// закрылся. Распаковка (`.trc-new`) и прежняя версия (`.trc-previous`) лежат в папке программы:
/// все переносы - переименования на одном диске, они проходят и для файлов, открытых сейчас
/// другими окнами программы. Возвращает текст для журнала.
pub fn apply(archive: &Path, sum: &str, dir: &Path, tray_pid: u32) -> Result<String, String> {
    // значок закрывается сам; ждём не больше минуты
    let deadline = Instant::now() + Duration::from_secs(60);
    while tray_pid != 0 && is_running(tray_pid) {
        if Instant::now() > deadline {
            return Err(crate::lang::t("значок не закрылся за минуту - обновление отменено", "the tray did not close within a minute - the update was cancelled").into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    // архив сверяется ещё раз: между проверкой и распаковкой прошло время
    if file_sum(archive)? != sum {
        return Err(crate::lang::t("архив изменился после проверки - обновление отменено", "the archive changed after the check - the update was cancelled").into());
    }
    let unpacked = dir.join(".trc-new");
    let previous = dir.join(".trc-previous");
    extract(archive, &unpacked).map_err(|e| {
        let _ = std::fs::remove_dir_all(&unpacked);
        e
    })?;
    let root = release_root(&unpacked)?;
    let all = own_folder(dir);
    let names: Vec<std::ffi::OsString> = std::fs::read_dir(&root)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.file_name())
        .filter(|n| all || OWNED.iter().any(|o| std::ffi::OsStr::new(o) == n.as_os_str()))
        .collect();
    if names.is_empty() {
        let _ = std::fs::remove_dir_all(&unpacked);
        return Err(crate::lang::t("в архиве нет файлов программы", "the archive holds no program files").into());
    }
    let _ = std::fs::remove_dir_all(&previous);
    std::fs::create_dir_all(&previous).map_err(|e| tr!("нет прав на запись в {}: {e}", "no write access to {}: {e}", dir.display()))?;
    // шаги записываются до того, как сделаны: откат знает и о половинчатых
    let mut moved: Vec<std::ffi::OsString> = Vec::new();
    let mut placed: Vec<std::ffi::OsString> = Vec::new();
    let result = (|| -> std::io::Result<()> {
        for n in &names {
            let old = dir.join(n);
            if old.exists() || old.is_symlink() {
                moved.push(n.clone());
                std::fs::rename(&old, previous.join(n))?;
            }
        }
        for n in &names {
            placed.push(n.clone());
            std::fs::rename(root.join(n), dir.join(n))?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        // откат: убрать то, что успело встать, вернуть прежнее; что не вернулось - назвать
        let mut stuck = Vec::new();
        for n in &placed {
            let p = dir.join(n);
            if (p.exists() || p.is_symlink()) && moved.contains(n) && remove(&p).is_err() {
                stuck.push(n.to_string_lossy().to_string());
            } else if !moved.contains(n) {
                let _ = remove(&p);
            }
        }
        for n in &moved {
            if std::fs::rename(previous.join(n), dir.join(n)).is_err() {
                stuck.push(n.to_string_lossy().to_string());
            }
        }
        let _ = std::fs::remove_dir_all(&unpacked);
        return Err(if stuck.is_empty() {
            tr!("файлы не заменились ({e}) - возвращена прежняя версия", "the files were not replaced ({e}) - the previous version was restored")
        } else {
            tr!("файлы не заменились ({e}), и не всё вернулось: {} - прежние файлы лежат в {}", "the files were not replaced ({e}) and not everything was restored: {} - the previous files are in {}", stuck.join(", "), previous.display())
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(tray_path(dir), std::fs::Permissions::from_mode(0o755));
    }
    let _ = std::fs::remove_dir_all(&unpacked);
    let _ = std::fs::remove_file(archive);
    Command::new(tray_path(dir)).spawn().map_err(|e| tr!("новая версия не запустилась: {e}", "the new version did not start: {e}"))?;
    Ok(tr!("обновлено, прежняя версия - в {}", "updated, the previous version is in {}", previous.display()))
}

// ---------------------------------------------------------------- процесс обновления

/// Файл, через который процесс обновления говорит значку, что архив готов («ready») или что не
/// вышло («error: причина»). Ошибку замены перезапущенный значок покажет при старте.
pub fn state_file() -> PathBuf {
    work_dir().join("state")
}

/// Журнал обновлений.
pub fn log_file() -> PathBuf {
    work_dir().join("update.log")
}

fn note(text: &str) {
    use std::io::Write;
    let _ = std::fs::create_dir_all(work_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_file()) {
        let _ = writeln!(f, "{}\t{}", crate::platform::stamp(), text.replace('\n', " "));
    }
}

/// Копирует программу окна (в ней живёт процесс обновления) в служебную папку: заменять файлы
/// программы, запущенной из них же, нельзя. Возвращает путь к копии.
pub fn stage_updater() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let name = if cfg!(windows) { "tray-remote-control-settings.exe" } else { "tray-remote-control-settings" };
    let src = exe.with_file_name(name);
    let dir = work_dir_safe()?.join("run");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dst = dir.join(name);
    std::fs::copy(&src, &dst).map_err(|e| tr!("не удалось подготовить обновление: {e}", "could not prepare the update: {e}"))?;
    // сборка mingw берёт загрузчик WebView2 из соседнего файла
    let loader = exe.with_file_name("WebView2Loader.dll");
    if loader.is_file() {
        let _ = std::fs::copy(&loader, dir.join("WebView2Loader.dll"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dst)
}

/// Процесс обновления: `--update <pid значка> <папка программы> <адрес архива> <адрес суммы> <имя архива>`.
pub fn run(pid: &str, dir: &str, archive_url: &str, sum_url: &str, name: &str) -> i32 {
    let r = Release { version: String::new(), tag: String::new(), notes: String::new(), archive_url: archive_url.into(), sum_url: sum_url.into(), archive_name: name.into() };
    let say = |s: &str| {
        let _ = std::fs::write(state_file(), s);
    };
    note(&format!("download {name}"));
    let (archive, sum) = match download(&r) {
        Ok(x) => x,
        Err(e) => {
            note(&format!("error: {e}"));
            say(&format!("error: {e}"));
            return 2;
        }
    };
    // архив проверен: значок может закрываться
    say("ready");
    let pid = pid.parse::<u32>().unwrap_or(0);
    match apply(&archive, &sum, Path::new(dir), pid) {
        Ok(t) => {
            note(&t);
            0
        }
        Err(e) => {
            note(&format!("error: {e}"));
            // значок уже закрылся: он запустится той версией, что сейчас на месте, и покажет причину
            say(&format!("error: {e}"));
            let _ = Command::new(tray_path(Path::new(dir))).spawn();
            2
        }
    }
}

// ---------------------------------------------------------------- SHA-256

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256 по FIPS 180-4.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 32];
    for (i, x) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
