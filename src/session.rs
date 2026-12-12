//! Постоянное соединение ssh с машиной для опросов: один вход на запуск программы (и после обрыва),
//! а не вход на каждый опрос. На машине работает `sh`, каждый опрос приходит ему на ввод, конец
//! ответа отмечен строкой с кодом завершения. Действия (терминал, файлы, службы) идут, как раньше,
//! отдельными соединениями.

use crate::config::Machine;
use crate::ssh::{self, Output};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Метка конца ответа; дальше через пробел код завершения опроса.
const END: &str = "@@trc-end";
/// Больше этого ответ опроса не бывает; соединение с таким ответом закрывается.
const LIMIT: usize = 8 << 20;

/// Ячейка соединения машины: поток опроса держит её, пока ждёт ответа.
pub type Slot = Arc<Mutex<Option<Session>>>;

/// Ключ ячейки: соединение годно, пока не поменялись параметры входа.
pub fn key(m: &Machine) -> String {
    format!("{}|{}|{}|{}|{}|{}", m.id, m.user, m.host, m.port, m.identity, m.jump)
}

pub struct Session {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    err: Arc<Mutex<String>>,
    err_reader: Option<JoinHandle<()>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Читает канал построчно в отдельном потоке (байты не в UTF-8 заменяются).
fn read_lines(pipe: impl Read + Send + 'static, mut each: impl FnMut(String) -> bool + Send + 'static) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let (mut r, mut buf) = (BufReader::new(pipe), Vec::new());
        loop {
            buf.clear();
            match r.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) if !each(String::from_utf8_lossy(&buf).into_owned()) => break,
                Ok(_) => {}
            }
        }
    })
}

impl Session {
    fn open(program: &Path, args: &[String]) -> Result<Session, String> {
        let mut cmd = Command::new(program);
        cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        ssh::quiet(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| tr!("ssh.failed_to_start_v1_e", e = e, v1 = program.display()))?;
        let stdin = child.stdin.take().ok_or("stdin")?;
        let (tx, lines) = mpsc::channel();
        read_lines(child.stdout.take().ok_or("stdout")?, move |l| tx.send(l).is_ok());
        let err = Arc::new(Mutex::new(String::new()));
        let e2 = err.clone();
        // ошибки вычитываются всегда, иначе ssh встанет на полном канале
        let err_reader = read_lines(child.stderr.take().ok_or("stderr")?, move |l| {
            if let Ok(mut e) = e2.lock() {
                if e.len() < 64 << 10 {
                    e.push_str(&l);
                }
            }
            true
        });
        Ok(Session { child, stdin, lines, err, err_reader: Some(err_reader) })
    }

    /// `Err` - соединение больше не годится (оборвалось, не ответило вовремя, слишком большой ответ).
    fn run(&mut self, script: &str, timeout: Duration) -> Result<Output, Output> {
        if let Ok(mut e) = self.err.lock() {
            e.clear();
        }
        // в скобках: `exit` в сценарии не закроет сеанс; ввод закрыт, чтобы команды не съели следующий опрос
        let cmd = format!("( export LC_ALL=C; {script}\n) </dev/null; printf '\\n{END} %s\\n' $?\n");
        if self.stdin.write_all(cmd.as_bytes()).and_then(|_| self.stdin.flush()).is_err() {
            return Err(self.dead());
        }
        let deadline = Instant::now() + timeout;
        let mut out = String::new();
        loop {
            match self.lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(l) => {
                    if let Some(code) = l.strip_prefix(END) {
                        out.pop(); // перевод строки, добавленный перед меткой
                        let err = self.err.lock().map(|e| e.trim().to_string()).unwrap_or_default();
                        return Ok(Output { code: code.trim().parse().unwrap_or(-1), out, err });
                    }
                    out.push_str(&l);
                    if out.len() > LIMIT {
                        return Err(Output { code: -1, out: String::new(), err: tr!("ssh.no_response_within_v1_s", v1 = timeout.as_secs()) });
                    }
                }
                Err(RecvTimeoutError::Timeout) => return Err(Output { code: -1, out: String::new(), err: tr!("ssh.no_response_within_v1_s", v1 = timeout.as_secs()) }),
                Err(RecvTimeoutError::Disconnected) => return Err(self.dead()),
            }
        }
    }

    /// ssh закончил работу: его код и сообщения - как у обычного вызова.
    fn dead(&mut self) -> Output {
        let until = Instant::now() + Duration::from_secs(3);
        let code = loop {
            match self.child.try_wait() {
                Ok(Some(s)) => break s.code().unwrap_or(-1),
                Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(40)),
                _ => {
                    let _ = self.child.kill();
                    break self.child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
                }
            }
        };
        if let Some(h) = self.err_reader.take() {
            let _ = h.join();
        }
        let err = self.err.lock().map(|e| e.trim().to_string()).unwrap_or_default();
        // -1 значит «не дождались»; оборвавшееся соединение - всегда ошибка связи
        Output { code: if code == 0 || code == -1 { 255 } else { code }, out: String::new(), err }
    }
}

/// Опрос через соединение ячейки; соединения нет или оно умерло - открывается новое. Старое
/// соединение, оборвавшееся без нашего ведома (сон компьютера, смена сети), пробуется заново один
/// раз сразу, чтобы машина не мелькнула «нет связи».
pub fn poll(slot: &Slot, program: &Path, args: &[String], script: &str, timeout: Duration) -> Output {
    let mut g = slot.lock().unwrap_or_else(|e| e.into_inner());
    for attempt in 0..2 {
        let fresh = g.is_none();
        if fresh {
            match Session::open(program, args) {
                Ok(s) => *g = Some(s),
                Err(e) => return Output { code: -1, out: String::new(), err: e },
            }
        }
        match g.as_mut().map(|s| s.run(script, timeout)) {
            Some(Ok(o)) => return o,
            Some(Err(o)) => {
                *g = None;
                // не дождались ответа - второй раз ждать столько же не стоит
                if fresh || o.code == -1 || attempt == 1 {
                    return o;
                }
            }
            None => break,
        }
    }
    Output { code: -1, out: String::new(), err: crate::lang::t("ssh.unknown_error").into() }
}
