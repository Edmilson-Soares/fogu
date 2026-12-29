//! `fogu:ssh`: the `ssh` of a tunnel, which has to be read while it runs and to end with this program, however this one
//! ends. The rest is in
//! `std/ssh.fg`, over `fogu:process`.

use super::io::{fogu_io_code, fogu_io_problem, fogu_io_text, problem, set_text, tell, At, Done};
use super::name;
use crate::global::Global;
use crate::runtime::text::{bytes, Str};
use std::io::Read;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

/// The end of what it wrote, and whether there will be more.
type Log = Arc<Mutex<(Vec<u8>, bool)>>;
/// How much of it stays: a tunnel may live for months.
const KEPT: usize = 32 * 1024;

struct Tunnel {
    child: Child,
    /// On Unix, what `WATCHER` reads: it ends when nobody has it.
    held: Option<ChildStdin>,
    log: Log,
    ended: bool,
}

static TUNNELS: Global<Vec<Tunnel>> = Global::new(Vec::new());
/// The program of the next one, and its arguments.
static WORDS: Global<Vec<Vec<u8>>> = Global::new(Vec::new());

unsafe fn tunnel(id: i64) -> &'static mut Tunnel {
    unsafe { &mut TUNNELS.get()[id as usize - 1] }
}

/// Runs `ssh`, and waits for a line that nobody writes: the system closes that pipe when this program ends, also by
/// force, and then `ssh` is stopped.
#[cfg(unix)]
const WATCHER: &str = "exec 3<&0; \"$@\" </dev/null 3<&- & p=$!; trap 'kill $p 2>/dev/null' TERM INT HUP; \
    { read _ <&3; kill $p 2>/dev/null; } & w=$!; exec 3<&-; wait $p; c=$?; kill $w 2>/dev/null; exit $c";

#[cfg(unix)]
fn owned(words: &[Vec<u8>]) -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", WATCHER, "fogu-ssh"]).args(words.iter().map(|w| name(w)));
    // Ctrl+C is for this program, which may still need the tunnel to end well
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.stdin(Stdio::piped());
    command
}
#[cfg(not(unix))]
fn owned(words: &[Vec<u8>]) -> Command {
    let mut command = Command::new(name(&words[0]));
    command.args(words[1..].iter().map(|w| name(w))).stdin(Stdio::null());
    command
}

fn start(words: Vec<Vec<u8>>) -> Done<Tunnel> {
    if words.is_empty() {
        return Err(problem(b"ssh", "no program"));
    }
    // its output is never that of this program: who reads that one would wait for the tunnel
    let mut child = owned(&words).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().at(&words[0])?;
    #[cfg(windows)]
    if let Err(e) = job::adopt(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e).at(&words[0]);
    }
    let log = Log::default();
    if let Some(mut from) = child.stderr.take() {
        let to = log.clone();
        std::thread::spawn(move || {
            let mut part = [0; 4096];
            loop {
                match from.read(&mut part) {
                    Ok(n) if n > 0 => {
                        let kept = &mut to.lock().unwrap().0;
                        kept.extend_from_slice(&part[..n]);
                        if kept.len() > 2 * KEPT {
                            kept.drain(..kept.len() - KEPT);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    _ => break,
                }
            }
            to.lock().unwrap().1 = true;
        });
    }
    let held = child.stdin.take();
    Ok(Tunnel { child, held, log, ended: false })
}

#[no_mangle]
pub unsafe extern "C" fn fogu_ssh_word(text: Str) {
    WORDS.get().push(bytes(text).to_vec());
}

/// The number of the tunnel, or 0.
#[no_mangle]
pub unsafe extern "C" fn fogu_ssh_start() -> i64 {
    match start(std::mem::take(WORDS.get())) {
        Ok(t) => {
            let all = TUNNELS.get();
            all.push(t);
            all.len() as i64
        }
        Err(e) => tell(Err(e)),
    }
}

/// Did it end, by itself or not? 2 when all that it wrote is here too.
#[no_mangle]
pub unsafe extern "C" fn fogu_ssh_ended(id: i64) -> i64 {
    let t = tunnel(id);
    t.ended = t.ended || !matches!(t.child.try_wait(), Ok(None));
    i64::from(t.ended) + i64::from(t.ended && t.log.lock().unwrap().1)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_ssh_problem() -> Str {
    fogu_io_problem()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_ssh_code() -> Str {
    fogu_io_code()
}

/// What it wrote.
#[no_mangle]
pub unsafe extern "C" fn fogu_ssh_log(id: i64) -> Str {
    let text = String::from_utf8_lossy(&tunnel(id).log.lock().unwrap().0).replace('\0', "");
    set_text(text);
    fogu_io_text()
}

/// Asks it to end; with `force`, now.
#[no_mangle]
pub unsafe extern "C" fn fogu_ssh_stop(id: i64, force: i64) {
    let t = tunnel(id);
    drop(t.held.take());
    // after the end, the number of the process may belong to another one
    if fogu_ssh_ended(id) == 0 && (force != 0 || cfg!(windows)) {
        let _ = t.child.kill();
    }
}

/// Windows ends every process of this job when the last program that has it ends: this one.
#[cfg(windows)]
mod job {
    use std::ffi::c_void;
    use std::io::Error;
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;

    /// `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`
    #[repr(C)]
    #[derive(Default)]
    struct Limits {
        times: [i64; 2],
        flags: u32,
        sizes: [usize; 2],
        processes: u32,
        affinity: usize,
        classes: [u32; 2],
        io: [u64; 6],
        memory: [usize; 4],
    }

    extern "system" {
        fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    }

    const EXTENDED_LIMITS: i32 = 9;
    const KILL_ON_CLOSE: u32 = 0x2000;

    static JOB: OnceLock<usize> = OnceLock::new();

    pub fn adopt(child: &std::process::Child) -> Result<(), Error> {
        let job = *JOB.get_or_init(|| unsafe {
            let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            let limits = Limits { flags: KILL_ON_CLOSE, ..Limits::default() };
            let set = !job.is_null() && SetInformationJobObject(job, EXTENDED_LIMITS, (&raw const limits).cast(), size_of::<Limits>() as u32) != 0;
            if set { job as usize } else { 0 }
        });
        if job == 0 || unsafe { AssignProcessToJobObject(job as *mut c_void, child.as_raw_handle().cast()) } == 0 {
            return Err(Error::last_os_error());
        }
        Ok(())
    }
}
