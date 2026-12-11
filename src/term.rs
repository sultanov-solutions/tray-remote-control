// Консоль окна с файлами: одна постоянная сессия оболочки пользователя на машине.
//
// Системный ssh запускается внутри псевдотерминала этого компьютера (в Windows - ConPTY, в Linux и
// macOS - pty) и поэтому ведёт себя как в настоящем терминале: на машине работает обычная
// интерактивная оболочка со всеми её файлами начального чтения (.bashrc, .zshrc...), полноэкранные
// программы, пароль sudo, Ctrl+C, смена размера окна. Рисует терминал xterm.js на странице.
//
// Чтобы окно знало, в какой папке оболочка и занята ли она, к приглашению добавляются стандартные
// служебные метки терминала: OSC 7 (текущая папка) и OSC 133 (команда началась / закончилась с
// таким-то кодом). Файлы пользователя для этого не меняются: оболочка запускается со своим
// временным файлом начального чтения, который сначала читает файлы пользователя, а потом
// добавляет метки, и сразу удаляется.

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Запуск оболочки на машине. $1 - папка, в которой начать. Читаются те же файлы, что и при
/// обычном входе по ssh (для bash - как у входной оболочки: /etc/profile и первый из
/// ~/.bash_profile, ~/.bash_login, ~/.profile), затем добавляются метки.
const LAUNCHER: &str = r#"cd -- "$1" 2>/dev/null || cd
s="${SHELL:-/bin/sh}"; [ -x "$s" ] || s=/bin/sh
umask 077
case "${s##*/}" in
bash)
  f=$(mktemp 2>/dev/null) || exec "$s" -l
  cat > "$f" <<'TRC'
[ -r /etc/profile ] && . /etc/profile
if [ -r ~/.bash_profile ]; then . ~/.bash_profile; elif [ -r ~/.bash_login ]; then . ~/.bash_login; elif [ -r ~/.profile ]; then . ~/.profile; fi
__trc_t="$__trc_tk"; unset __trc_tk
__trc_done() { local s=$?; printf '\033]133;D;%s;%s\007\033]7;file://localhost%s\007' "$s" "$__trc_t" "$PWD"; return $s; }
PROMPT_COMMAND="__trc_done${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
PS0="${PS0}"$'\033]133;C\007'
rm -f -- "$__trc_rc"; unset __trc_rc
TRC
  __trc_rc="$f" __trc_tk="$2" exec bash --rcfile "$f" -i
  ;;
zsh)
  z=$(mktemp -d 2>/dev/null) || exec "$s" -l
  cat > "$z/.zshenv" <<'TRC'
ZDOTDIR="$__trc_o"; [ -r "$ZDOTDIR/.zshenv" ] && . "$ZDOTDIR/.zshenv"; ZDOTDIR="$__trc_z"
TRC
  cat > "$z/.zprofile" <<'TRC'
ZDOTDIR="$__trc_o"; [ -r "$ZDOTDIR/.zprofile" ] && . "$ZDOTDIR/.zprofile"; ZDOTDIR="$__trc_z"
TRC
  cat > "$z/.zshrc" <<'TRC'
ZDOTDIR="$__trc_o"; [ -r "$ZDOTDIR/.zshrc" ] && . "$ZDOTDIR/.zshrc"
__trc_t="$__trc_tk"; unset __trc_tk
__trc_done() { local s=$?; printf '\033]133;D;%s;%s\007\033]7;file://localhost%s\007' "$s" "$__trc_t" "$PWD" }
__trc_start() { printf '\033]133;C\007' }
autoload -Uz add-zsh-hook && add-zsh-hook precmd __trc_done && add-zsh-hook preexec __trc_start
rm -rf -- "$__trc_z"; unset __trc_z __trc_o
TRC
  __trc_o="${ZDOTDIR:-$HOME}" __trc_z="$z" __trc_tk="$2" ZDOTDIR="$z" exec zsh -l
  ;;
fish)
  __trc_tk="$2" exec fish -l -C 'set -g __trc_t $__trc_tk; set -e __trc_tk; function __trc_done --on-event fish_prompt; printf "\e]133;D;%s;%s\a\e]7;file://localhost%s\a" $status $__trc_t $PWD; end; function __trc_start --on-event fish_preexec; printf "\e]133;C\a"; end'
  ;;
*)
  exec "$s" -l
  ;;
esac"#;

/// Строка в одинарных кавычках для оболочки. sh, bash и zsh понимают её одинаково; fish - тоже,
/// пока в строке нет обратной черты (в его одинарных кавычках она экранирует), поэтому строки с
/// обратной чертой сюда не попадают (см. remote_command).
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Команда для ssh: оболочка входа пользователя выполняет её и уступает место нашему запуску.
/// Папка с обратной чертой в имени не передаётся (оболочка начнёт в домашней): её нельзя надёжно
/// записать в кавычках для fish. `token` - случайный ключ сессии: окно верит только меткам с ним.
pub fn remote_command(dir: &str, token: &str) -> String {
    let dir = if dir.contains('\\') { "" } else { dir };
    let token: String = token.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    format!("exec sh -c {} trc {} {}", sh_quote(LAUNCHER), sh_quote(dir), sh_quote(&token))
}

/// Запуск оболочки в контейнере пода. В контейнере обычно не задан SHELL: тогда берётся bash, если
/// он есть, иначе sh; «домашняя» папка - рабочая папка контейнера, как и в окне файлов.
pub fn pod_launcher() -> String {
    format!("case ${{TERM:-dumb}} in dumb) export TERM=xterm-256color;; esac\nif [ -z \"$SHELL\" ] && command -v bash >/dev/null 2>&1; then SHELL=$(command -v bash); export SHELL; fi\n[ \"$PWD\" = / ] || HOME=\"$PWD\"; export HOME\n{LAUNCHER}")
}

/// Случайный ключ сессии.
pub fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.write_u32(std::process::id());
    let mut g = std::collections::hash_map::RandomState::new().build_hasher();
    g.write_u64(h.finish());
    format!("{:016x}{:016x}", h.finish(), g.finish())
}

/// Работающая сессия.
pub struct Term {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    /// Вывод, ещё не отданный странице, и признак конца сессии.
    out: Arc<Mutex<(Vec<u8>, bool)>>,
    /// Окну уже сказано, что есть вывод (чтобы не слать по событию на каждый кусок).
    told: Arc<AtomicBool>,
}

/// Больше этого вывод не копится: поток чтения ждёт, пока страница разберёт (как терминал,
/// который не успевает рисовать). Иначе `yes` или враждебная машина съели бы всю память.
const MAX_PENDING: usize = 4 << 20;
/// Столько вывода уходит на страницу за раз.
pub const CHUNK: usize = 256 << 10;

impl Term {
    /// Запускает ssh в псевдотерминале. Вывод читает отдельный поток и отдаёт его `out`; когда
    /// сессия закончится, `out` получит пустой кусок.
    pub fn start(remote: &crate::files::Remote, dir: &str, token: &str, cols: u16, rows: u16, notify: impl Fn() + Send + 'static) -> Result<Term, String> {
        if !crate::files::path_ok(dir) && dir != "~" {
            return Err(crate::lang::t("недопустимый путь", "invalid path").into());
        }
        let cmd = match &remote.pod {
            Some(p) => {
                // под: kubectl exec -it, внутри - тот же запуск оболочки, аргументы без кавычек
                let port = p.port(&remote.ssh_cfg)?;
                if !crate::kube::kubectl().is_file() {
                    return Err(tr!("kubectl не найден рядом с программой: {}", "kubectl was not found next to the program: {}", crate::kube::kubectl().display()));
                }
                let dir = if dir == "~" || dir.contains('\\') { "" } else { dir };
                let token: String = token.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
                let script = pod_launcher();
                let mut cmd = CommandBuilder::new(crate::kube::kubectl());
                cmd.args(crate::kube::base_args(&p.cluster));
                cmd.args(p.exec_args(true, &["sh", "-c", &script, "trc", dir, &token]));
                let (set, unset) = crate::kube::proxy_env(port);
                for k in unset {
                    cmd.env_remove(k);
                }
                for (k, v) in set {
                    cmd.env(k, v);
                }
                cmd
            }
            None => {
                let mut cmd = CommandBuilder::new(crate::ssh::exe());
                cmd.arg("-F");
                cmd.arg(&remote.ssh_cfg);
                // -t: на машине тоже нужен терминал; без вопросов (как и везде в программе), с проверкой связи
                cmd.args(["-t", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=4", &remote.alias]);
                cmd.arg(remote_command(if dir == "~" { "" } else { dir }, token));
                cmd
            }
        };
        let pair = native_pty_system().openpty(size(cols, rows)).map_err(|e| e.to_string())?;
        let child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let out: Arc<Mutex<(Vec<u8>, bool)>> = Arc::new(Mutex::new((Vec::new(), false)));
        let told = Arc::new(AtomicBool::new(false));
        let (sink, flag) = (out.clone(), told.clone());
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = match reader.read(&mut buf) {
                    Ok(0) | Err(_) => 0,
                    Ok(n) => n,
                };
                loop {
                    let Ok(mut g) = sink.lock() else { return };
                    if n == 0 {
                        g.1 = true;
                        break;
                    }
                    if g.0.len() < MAX_PENDING {
                        g.0.extend_from_slice(&buf[..n]);
                        break;
                    }
                    drop(g);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                if !flag.swap(true, Ordering::SeqCst) {
                    notify();
                }
                if n == 0 {
                    return;
                }
            }
        });
        Ok(Term { master: pair.master, writer, child, out, told })
    }

    /// Нажатия и вставленный текст - в терминал.
    pub fn input(&mut self, data: &[u8]) {
        let _ = self.writer.write_all(data);
        let _ = self.writer.flush();
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.resize(size(cols, rows));
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Следующий кусок вывода для страницы и признак, что сессия закончилась (и вывода больше нет).
    pub fn take(&self) -> (Vec<u8>, bool) {
        self.told.store(false, Ordering::SeqCst);
        let Ok(mut g) = self.out.lock() else { return (Vec::new(), true) };
        let n = g.0.len().min(CHUNK);
        let chunk: Vec<u8> = g.0.drain(..n).collect();
        let ended = g.1 && g.0.is_empty();
        (chunk, ended)
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        self.stop();
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows: rows.clamp(2, 500), cols: cols.clamp(10, 1000), pixel_width: 0, pixel_height: 0 }
}

/// Base64 для передачи вывода терминала на страницу (байты, а не текст: куски режут UTF-8 где угодно).
pub fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(A[(n >> 18) as usize & 63] as char);
        s.push(A[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    s
}
