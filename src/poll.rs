//! Опрос машины: одна команда читает систему, сеть, состояние служб и список контейнеров.
//! На машине для этого ничего ставить не нужно - хватает обычной оболочки `sh`.

pub use trc_core::poll::*;
use crate::config::Machine;

/// Чем опросить этот компьютер. В Linux и macOS - тот же сценарий, что и на удалённой машине, только
/// без ssh. В Windows сценарий оболочки выполнить нечем, поэтому спрашиваются только контейнеры.
pub fn local_command(m: &Machine) -> Option<(std::path::PathBuf, Vec<String>)> {
    if cfg!(windows) {
        // сведения о системе берутся у самой Windows; программа нужна только ради контейнеров
        m.docker.then(|| ("docker".into(), ["ps", "-a", "--format", "{{json .}}"].iter().map(|s| s.to_string()).collect()))
    } else if cfg!(target_os = "macos") {
        Some(("sh".into(), vec!["-c".into(), format!("export LC_ALL=C; {}", script_macos(m))]))
    } else {
        Some(("sh".into(), vec!["-c".into(), format!("export LC_ALL=C; {}", script(m))]))
    }
}

/// Сценарий опроса для macOS: там нет /proc, поэтому те же сведения собираются своими командами и
/// печатаются в том же виде, в каком их ждёт разбор. Службы systemd и интерфейсы не спрашиваются.
fn script_macos(m: &Machine) -> String {
    let mut s = String::from(
        r#"echo @@host; hostname -s; echo @@cpu; sysctl -n hw.ncpu; echo -; sysctl -n vm.loadavg | tr -d '{}'; \
echo $(( $(date +%s) - $(sysctl -n kern.boottime | sed 's/.*sec = \([0-9]*\).*/\1/') )); \
echo @@mem; echo "MemTotal: $(( $(sysctl -n hw.memsize) / 1024 )) kB"; \
vm_stat | awk '/page size of/ {ps=$8} /Pages free/ {f=$3} /Pages inactive/ {i=$3} /Pages speculative/ {s=$3} END {printf "MemAvailable: %d kB\n", (f+i+s)*ps/1024}'; \
echo @@disk; df -P -k /; echo @@os; echo "PRETTY_NAME=\"macOS $(sw_vers -productVersion)\"""#,
    );
    if m.docker {
        s += "; echo @@docker; docker ps -a --format='{{json .}}' 2>&1; echo @@rc $?";
    }
    s + "; echo @@end"
}

// ---------------------------------------------------------------- папки контейнеров этого компьютера

/// Отметка, после которой в ответе на опрос идут сведения о папках контейнеров.
pub const MOUNTS: &str = "\n@@local-folders\n";

/// Имена контейнеров из ответа `docker ps` - чтобы спросить у docker их папки.
pub fn container_names(out: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in out.lines() {
        if let Some(rest) = line.split("\"Names\":\"").nth(1) {
            let name = rest.split('"').next().unwrap_or("");
            if crate::config::safe_container(name) && names.len() < 200 {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// Аргументы docker: какие папки компьютера подключены к контейнерам.
pub fn mounts_args(names: &[String]) -> Vec<String> {
    let mut a = vec!["inspect".to_string(), "--format".into(), "{{.Name}}{{range .Mounts}}{{println}}{{.Type}}::{{.Source}}::{{.Destination}}{{end}}".into()];
    a.extend(names.iter().cloned());
    a
}

/// Путь, который назвал docker, в виде пути этого компьютера. Docker Desktop держит контейнеры в
/// виртуальной машине и называет папки компьютера по-своему: «/run/desktop/mnt/host/c/Users/...».
pub fn host_path(source: &str, windows: bool) -> Option<String> {
    if source.is_empty() || source.chars().any(|c| c == '"' || c == '%' || c.is_control()) {
        return None;
    }
    let inner = ["/run/desktop/mnt/host/", "/host_mnt/"].iter().find_map(|p| source.strip_prefix(p));
    if !windows {
        return Some(match inner {
            Some(rest) => format!("/{rest}"),
            None => source.to_string(),
        });
    }
    let drive_path = |rest: &str| {
        let (drive, tail) = rest.split_once('/').unwrap_or((rest, ""));
        (drive.len() == 1 && drive.chars().all(|c| c.is_ascii_alphabetic())).then(|| format!("{}:\\{}", drive.to_ascii_uppercase(), tail.replace('/', "\\")))
    };
    match inner {
        Some(rest) => drive_path(rest), // «wsl/...» и прочее внутри виртуальной машины отсюда не открыть
        None if source.as_bytes().get(1) == Some(&b':') => Some(source.replace('/', "\\")),
        None => None,
    }
}

/// Разбирает ответ `docker inspect` и записывает контейнерам папки, которые на этом компьютере
/// действительно есть (том под root или папка внутри виртуальной машины Docker сюда не попадут).
pub fn apply_mounts(list: &mut [Container], out: &str) {
    for (i, _, source, inside) in mount_lines(list, &out.lines().collect::<Vec<_>>()) {
        let Some(path) = host_path(&source, cfg!(windows)) else { continue };
        let mut p = std::path::PathBuf::from(&path);
        if p.is_file() {
            // подключён отдельный файл: открывается папка, в которой он лежит
            p = p.parent().map(|x| x.to_path_buf()).unwrap_or(p);
        }
        if !p.is_dir() {
            continue;
        }
        let here = p.display().to_string();
        let dirs = &mut list[i].dirs;
        if dirs.len() < 12 && !dirs.iter().any(|(h, _)| *h == here) {
            dirs.push((here, clean(&inside, 120)));
        }
    }
}

/// Состояние этого компьютера под Windows: контейнеры из ответа docker (если их спрашивали) и
/// сведения о системе от самой Windows.
pub fn local_windows(m: &Machine, code: i32, out: &str, err: &str, prev: Option<&Status>) -> Status {
    let mut st = if m.docker { parse_local_docker(code, out, err) } else { Status::default() };
    st.name = std::env::var("COMPUTERNAME").unwrap_or_default();
    st.cpus = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1);
    #[cfg(windows)]
    {
        let f = crate::platform::facts();
        let gb = |bytes: u64| (bytes as f64 / 1_073_741_824.0 * 10.0).round() / 10.0;
        st.os = crate::platform::os_name();
        st.mem_gb = gb(f.mem_total);
        st.mem_free_gb = gb(f.mem_free);
        st.disk_gb = gb(f.disk_total);
        st.disk_free_gb = gb(f.disk_free);
        if f.disk_total > 0 {
            st.root_used_pct = Some((100.0 * (f.disk_total - f.disk_free) as f64 / f.disk_total as f64).round() as u32);
        }
        st.disk_label = f.drive;
        st.uptime_s = Some(f.uptime_s);
        st.cpu_total = f.cpu_total;
        st.cpu_idle = f.cpu_idle;
        if let Some(p) = prev {
            if p.cpu_total > 0 && st.cpu_total > p.cpu_total {
                let busy = 1.0 - st.cpu_idle.saturating_sub(p.cpu_idle) as f64 / (st.cpu_total - p.cpu_total) as f64;
                st.cpu_pct = Some((busy.clamp(0.0, 1.0) * 100.0).round() as u32);
            }
        }
    }
    let _ = prev;
    st
}

/// Ответ `docker ps` на этом компьютере (Windows): в состоянии только контейнеры.
pub fn parse_local_docker(code: i32, out: &str, err: &str) -> Status {
    let mut st = Status::default();
    if code == 0 {
        st.containers = Some(containers(&out.lines().collect::<Vec<_>>()));
    } else {
        st.containers = Some(Vec::new());
        let said = if err.is_empty() { out } else { err };
        st.docker_missing = code < 0 || docker_absent(said);
        st.docker_error = if code < 0 { crate::lang::t("poll.docker_is_not_found_on_2").into() } else { docker_problem(said) };
    }
    st
}
