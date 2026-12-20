//! `fogu:test`.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::output::{die, Stream};
use crate::runtime::text::{bytes, Str};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
use std::sync::Mutex;

/// What `fogu test` asks of the tests of a file, the variables `FOGU_TEST_<name>`. They are read once and
/// taken out of the environment: the programs that a test starts do not see them, and a test cannot write
/// an event, whose mark (EVENTS) only `fogu test` and this process know.
static SETTINGS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn settings<R>(f: impl FnOnce(&mut HashMap<String, String>) -> R) -> R {
    let mut settings = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    let map = settings.get_or_insert_with(|| {
        let map: HashMap<String, String> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.to_str()?.strip_prefix("FOGU_TEST_")?.to_string(), v.to_string_lossy().into_owned())))
            .collect();
        for name in map.keys() {
            std::env::remove_var(format!("FOGU_TEST_{name}"));
        }
        map
    });
    f(map)
}

/// A setting of `fogu test`, or "".
pub fn setting(name: &str) -> String {
    settings(|s| s.get(name).cloned().unwrap_or_default())
}

/// An event for `fogu test`, if it runs the program: a line of its own, after what the tests wrote, which
/// goes out first. It may come after the beginning of a line, so it starts with the mark.
fn event(text: &[u8]) {
    let mark = setting("EVENTS");
    if mark.is_empty() {
        return;
    }
    Stream::Out.flush();
    Stream::Error.flush();
    Stream::Out.write([b"\x01fogu-test ", mark.as_bytes(), b" ", text, b"\n"].concat());
    Stream::Out.flush();
}

/// The test that runs now, or -1: the tasks that it starts belong to it.
pub static OWNER: AtomicI64 = AtomicI64::new(-1);

#[no_mangle]
pub extern "C" fn fogu_test_owner(test: i64) {
    OWNER.store(test, Relaxed);
}

/// The program ends with an error: if it is in a task that a test started, `fogu test` is told which one,
/// since that test may have ended already.
pub fn dying() {
    if let Some(owner) = crate::runtime::task::spawned_owner().filter(|&o| o >= 0) {
        event(format!("task {owner}").as_bytes());
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_test_fail(message: Str) {
    die(bytes(message))
}

/// What `fogu test` asks of the tests of a file (`FOGU_TEST_<name>`), or "".
#[no_mangle]
pub unsafe extern "C" fn fogu_test_setting(name: Str) -> Str {
    per_thread! { static TEXT: Buffer = Buffer::new(); }
    let text = TEXT.get();
    text.set(setting(&String::from_utf8_lossy(bytes(name))));
    text.pointer()
}

/// Text in quotes, as Fogu 0.8 shows it in a message (as Rust does): `"a\tb\u{1}"`.
#[no_mangle]
pub unsafe extern "C" fn fogu_test_quote(text: Str) -> Str {
    per_thread! { static TEXT: Buffer = Buffer::new(); }
    let buffer = TEXT.get();
    buffer.set(format!("{:?}", String::from_utf8_lossy(bytes(text))));
    buffer.pointer()
}

/// Where `fogu test` is in a file.
#[no_mangle]
pub unsafe extern "C" fn fogu_test_event(text: Str) {
    event(bytes(text));
}

/// The program ends itself, with `exit(code)`: under `fogu test`, a test or a hook that does it fails, and
/// it says so.
pub fn exiting(code: i64) {
    event(format!("exit {}", code & 255).as_bytes());
}

/// The program is compiled and starts: for `fogu test`, the time limit is for what comes after this.
pub fn begin() {
    event(b"begin");
}

/// `fogu test` compiles a test file once, in a process that does not run it: each time that it asks, with
/// a line in the input (FOGU_TEST_DONE, FOGU_TEST_CLEANUP and FOGU_TEST_GROUPS, apart with tabs), a copy
/// of the process runs the program; it says `pid` when the copy starts and `status` with its status when it
/// ends. Returns in the copy, which goes on to `main`; the end of the input ends the process.
#[cfg(unix)]
pub fn serve() {
    if setting("SERVER").is_empty() {
        return;
    }
    let mark = setting("EVENTS");
    let say = |text: String| {
        let line = format!("\x01fogu-test {mark} {text}\n");
        let mut rest = line.as_bytes();
        while !rest.is_empty() {
            let n = unsafe { libc::write(1, rest.as_ptr().cast(), rest.len()) };
            if n <= 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                unsafe { libc::_exit(1) }
            }
            rest = &rest[n.max(0) as usize..];
        }
    };
    say("ready".into());
    let mut input = Vec::new();
    loop {
        // a line of the input, read without a buffer that a copy would have too
        let line = loop {
            if let Some(end) = input.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = input.drain(..=end).collect();
                break String::from_utf8_lossy(&line[..end]).into_owned();
            }
            let mut buffer = [0u8; 4096];
            let n = unsafe { libc::read(0, buffer.as_mut_ptr().cast(), buffer.len()) };
            match n {
                0 => unsafe { libc::_exit(0) },
                n if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
                n if n < 0 => unsafe { libc::_exit(1) },
                n => input.extend_from_slice(&buffer[..n as usize]),
            }
        };
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            let mut values = line.split('\t');
            settings(|s| {
                for name in ["DONE", "CLEANUP", "GROUPS"] {
                    s.insert(name.into(), values.next().unwrap_or("").into());
                }
            });
            // the input is for the process that copies
            unsafe {
                let nothing = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY);
                libc::dup2(nothing, 0);
                libc::close(nothing);
            }
            return;
        }
        if pid < 0 {
            say(format!("status {}", 1 << 8));
            continue;
        }
        say(format!("pid {pid}"));
        let mut status = 0;
        while unsafe { libc::waitpid(pid, &mut status, 0) } < 0 {
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                break;
            }
        }
        say(format!("status {status}"));
    }
}

/// Ends a copy of [`serve`] that takes too long.
#[cfg(unix)]
pub fn kill(pid: i32) {
    unsafe { libc::kill(pid, libc::SIGKILL) };
}
