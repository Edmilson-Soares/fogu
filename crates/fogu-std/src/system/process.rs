//! `fogu:process`: other programs. `fogu_io_command`, what it needs, `fogu_io_command_start`; then
//! `fogu_io_child_wait`. While a program runs, the other tasks of this one go on.

use super::io::{problem, set_text, tell, At, Done, STDERR, TEXT};
use super::name;
use crate::global::Global;
use crate::runtime::output::fogu_flush;
use crate::runtime::text::{bytes, Str};
use crate::runtime::worker::{Effect, PROGRAMS};
use std::io::{Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex};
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
struct Output(Arc<(Mutex<(Vec<u8>, bool)>, Condvar)>);

impl Output {
    fn of(source: Option<impl Read + Send + 'static>) -> Output {
        let kept = Output::default();
        match source {
            None => kept.0 .0.lock().unwrap().1 = true,
            Some(mut source) => {
                let to = kept.clone();
                std::thread::spawn(move || {
                    let mut part = [0; 16 * 1024];
                    loop {
                        match source.read(&mut part) {
                            Ok(n) if n > 0 => to.0 .0.lock().unwrap().0.extend_from_slice(&part[..n]),
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                            _ => break,
                        }
                    }
                    to.0 .0.lock().unwrap().1 = true;
                    to.0 .1.notify_all();
                });
            }
        }
        kept
    }

    fn ended(&self) -> bool {
        self.0 .0.lock().unwrap().1
    }

    /// Until it ends, or until the limit.
    fn wait(&self, limit: Option<Instant>) {
        let (kept, ended) = &*self.0;
        let mut kept = kept.lock().unwrap();
        while !kept.1 {
            kept = match limit.map(|l| l.saturating_duration_since(Instant::now())) {
                None => ended.wait(kept).unwrap(),
                Some(Duration::ZERO) => return,
                Some(left) => ended.wait_timeout(kept, left).unwrap().0,
            };
        }
    }

    /// It may not be text: see `fogu_io_output_is_text`.
    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut self.0 .0.lock().unwrap().0)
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

/// Until the program with this number ends, or until the limit. Its code stays there for `Child`: until that one
/// takes it, the system gives the number to no other program, and another task can still end this one.
#[cfg(unix)]
fn wait_exit(number: usize, limit: Option<Instant>) {
    let mut pause = 1;
    loop {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let now = if limit.is_some() { libc::WNOHANG } else { 0 };
        let done = unsafe { libc::waitid(libc::P_PID, number as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT | now) };
        let interrupted = done != 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted;
        if !interrupted && (done != 0 || unsafe { info.si_pid() } != 0) {
            return;
        }
        // the system has no wait with a limit; this thread has nothing else to do
        if let Some(limit) = limit {
            let left = limit.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            std::thread::sleep(left.min(Duration::from_millis(pause)));
            pause = (pause * 2).min(16);
        }
    }
}
#[cfg(windows)]
fn wait_exit(handle: usize, limit: Option<Instant>) {
    extern "system" {
        fn WaitForSingleObject(handle: usize, ms: u32) -> u32;
    }
    const FOREVER: u32 = u32::MAX;
    let ms = |l: Instant| l.saturating_duration_since(Instant::now()).as_nanos().div_ceil(1_000_000).min(FOREVER as u128 - 1) as u32;
    unsafe { WaitForSingleObject(handle, limit.map_or(FOREVER, ms)) };
}

/// Until `fogu_io_child_done`.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_child_wait(id: i64) {
    while fogu_io_child_done(id) == 0 {
        fogu_flush();
        let s = started(id);
        let (running, limit) = (s.status.is_none(), s.limit);
        let (stdout, stderr) = (s.stdout.clone(), s.stderr.clone());
        #[cfg(unix)]
        let child = s.child.id() as usize;
        #[cfg(windows)]
        let child = std::os::windows::io::AsRawHandle::as_raw_handle(&s.child) as usize;
        PROGRAMS.call(Effect::Reads, move || {
            if running {
                wait_exit(child, limit);
            }
            stdout.wait(limit);
            stderr.wait(limit);
        });
    }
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
/// Can what the last program wrote be given as text? A text has no zero byte.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_output_is_text() -> i64 {
    let zero = TEXT.get().0.contains(&0) || STDERR.get().0.contains(&0);
    tell(if zero { Err(problem(b"the output of the program is not text", "it has a zero byte (runBytes takes any output)")) } else { Ok(()) })
}
/// What the last program wrote in its errors, as bytes; `fogu_io_data` gives the output.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_stderr_data() -> i64 {
    crate::runtime::bytes::new(&std::mem::take(&mut STDERR.get().0))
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
