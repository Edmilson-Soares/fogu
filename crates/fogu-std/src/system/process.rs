//! `fogu:process`: other programs. `fogu_io_command`, what it needs, `fogu_io_command_start`; then
//! `fogu_io_child_done` until it says so. Nothing here waits: the other tasks of the program go on.

use super::io::{problem, set_text, tell, At, Done, STDERR};
use super::name;
use crate::global::Global;
use crate::runtime::output::fogu_flush;
use crate::runtime::text::{bytes, Str};
use std::io::{Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Wanted {
    /// The program and its arguments.
    words: Vec<Vec<u8>>,
    env: Vec<(Vec<u8>, Vec<u8>)>,
    cwd: Vec<u8>,
    input: Option<Vec<u8>>,
    /// In milliseconds; 0, no limit.
    timeout: u64,
}

/// What a program writes, kept by a thread that only reads it.
#[derive(Clone, Default)]
struct Output(Arc<Mutex<(Vec<u8>, bool)>>);

impl Output {
    fn of(source: Option<impl Read + Send + 'static>) -> Output {
        let kept = Output::default();
        match source {
            None => kept.0.lock().unwrap().1 = true,
            Some(mut source) => {
                let to = kept.clone();
                std::thread::spawn(move || {
                    let mut part = [0; 16 * 1024];
                    loop {
                        match source.read(&mut part) {
                            Ok(n) if n > 0 => to.0.lock().unwrap().0.extend_from_slice(&part[..n]),
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                            _ => break,
                        }
                    }
                    to.0.lock().unwrap().1 = true;
                });
            }
        }
        kept
    }

    fn ended(&self) -> bool {
        self.0.lock().unwrap().1
    }

    /// It may not be text: the zero bytes are left out.
    fn take(&self) -> Vec<u8> {
        let mut text = std::mem::take(&mut self.0.lock().unwrap().0);
        text.retain(|c| *c != 0);
        text
    }
}

struct Started {
    child: Child,
    stdout: Output,
    stderr: Output,
    limit: Option<Instant>,
    timed_out: bool,
    status: Option<ExitStatus>,
}

static WANTED: Global<Option<Wanted>> = Global::new(None);
static STARTED: Global<Vec<Started>> = Global::new(Vec::new());

unsafe fn wanted() -> &'static mut Wanted {
    unsafe { WANTED.get().get_or_insert_with(Wanted::default) }
}
unsafe fn started(id: i64) -> &'static mut Started {
    unsafe { &mut STARTED.get()[id as usize - 1] }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_io_command(program: Str) {
    *WANTED.get() = None;
    fogu_io_command_argument(program);
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_command_argument(text: Str) {
    wanted().words.push(bytes(text).to_vec());
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_command_env(key: Str, value: Str) {
    wanted().env.push((bytes(key).to_vec(), bytes(value).to_vec()));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_command_cwd(path: Str) {
    wanted().cwd = bytes(path).to_vec();
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_command_input(text: Str) {
    wanted().input = Some(bytes(text).to_vec());
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_command_timeout(ms: i64) {
    wanted().timeout = ms.max(0) as u64;
}

fn start(w: Wanted, capture: bool) -> Done<Started> {
    let program = &w.words[0];
    let end = program.len().saturating_sub(4);
    if cfg!(windows) && [&b".bat"[..], b".cmd"].iter().any(|e| program[end..].eq_ignore_ascii_case(e)) {
        return Err(problem(program, "a batch file cannot receive arguments safely: run cmd with /c"));
    }
    let mut command = Command::new(name(program));
    command.args(w.words[1..].iter().map(|a| name(a)));
    for (key, value) in &w.env {
        if key.is_empty() || key.contains(&b'=') {
            return Err(problem(key, "not a name for the environment"));
        }
        command.env(name(key), name(value));
    }
    if !w.cwd.is_empty() {
        // the system would give the error of the program
        if !std::path::Path::new(&name(&w.cwd)).is_dir() {
            return Err(problem(&w.cwd, "no such folder"));
        }
        command.current_dir(name(&w.cwd));
    }
    if w.input.is_some() {
        command.stdin(Stdio::piped());
    }
    if capture {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let mut child = command.spawn().at(program)?;
    if let (Some(mut stdin), Some(input)) = (child.stdin.take(), w.input) {
        // it may read only a part, or nothing
        std::thread::spawn(move || drop(stdin.write_all(&input)));
    }
    let limit = (w.timeout > 0).then(|| Instant::now().checked_add(Duration::from_millis(w.timeout))).flatten();
    let (stdout, stderr) = (Output::of(child.stdout.take()), Output::of(child.stderr.take()));
    Ok(Started { child, stdout, stderr, limit, timed_out: false, status: None })
}

/// Its number, or 0.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_command_start(capture: i64) -> i64 {
    fogu_flush();
    let all = STARTED.get();
    match start(WANTED.get().take().unwrap_or_default(), capture != 0) {
        Ok(s) => {
            all.push(s);
            all.len() as i64
        }
        Err(e) => tell(Err(e)),
    }
}

/// Did it end? What it wrote is all here then.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_child_done(id: i64) -> i64 {
    let s = started(id);
    if s.status.is_none() {
        s.status = s.child.try_wait().ok().flatten();
        if s.status.is_none() && s.limit.is_some_and(|l| Instant::now() >= l) {
            s.timed_out = true;
            let _ = s.child.kill();
            s.status = s.child.wait().ok();
        }
    }
    // a program that it left behind may keep the output open: after the limit nobody waits for it
    let late = s.limit.is_some_and(|l| Instant::now() >= l);
    (s.status.is_some() && (late || (s.stdout.ended() && s.stderr.ended()))).into()
}

/// After the end: the code, with the output in `fogu_io_text` and `fogu_io_stderr`.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_child_result(id: i64) -> i64 {
    let s = started(id);
    STDERR.get().set(s.stderr.take());
    set_text(s.stdout.take());
    let Some(status) = s.status else { return -1 };
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal = None;
    // as the shells do for a program that a signal ended
    status.code().unwrap_or(128 + signal.unwrap_or(0)).into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_child_timed_out(id: i64) -> i64 {
    started(id).timed_out.into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_child_pid(id: i64) -> i64 {
    started(id).child.id().into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_child_kill(id: i64) {
    let s = started(id);
    // after the end, the number of the process may belong to another one
    if s.status.is_none() {
        let _ = s.child.kill();
    }
}
