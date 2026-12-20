//! `fogu:test`.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::output::{die, Stream};
use crate::runtime::text::{bytes, Str};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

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
        if std::env::var_os("FOGU_TEST_EVENTS").is_some() {
            let text = format!("task {owner}\0");
            unsafe { fogu_test_event(text.as_ptr().cast()) }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_test_fail(message: Str) {
    die(bytes(message))
}

/// What `fogu test` asks of the tests of a file: the variable `FOGU_TEST_<name>`, or "".
#[no_mangle]
pub unsafe extern "C" fn fogu_test_setting(name: Str) -> Str {
    per_thread! { static TEXT: Buffer = Buffer::new(); }
    let text = TEXT.get();
    let name = format!("FOGU_TEST_{}", String::from_utf8_lossy(bytes(name)));
    text.set(std::env::var(name).unwrap_or_default());
    text.pointer()
}

/// Where `fogu test` is in a file: a line of its own, after what the tests wrote, which goes out first.
/// It may come after the beginning of a line, so it starts with a mark that `fogu test` looks for.
#[no_mangle]
pub unsafe extern "C" fn fogu_test_event(text: Str) {
    Stream::Out.flush();
    Stream::Error.flush();
    Stream::Out.write([b"\x01fogu-test ", bytes(text), b"\n"].concat());
    Stream::Out.flush();
}

/// The program is compiled and starts: for `fogu test`, the time limit is for what comes after this.
pub fn begin() {
    if std::env::var_os("FOGU_TEST_EVENTS").is_some() {
        unsafe { fogu_test_event(c"begin".as_ptr().cast()) }
    }
}

/// `fogu test` compiles a test file once, in a process that does not run it: each time that it asks, with
/// a line in the input (FOGU_TEST_DONE, FOGU_TEST_CLEANUP and FOGU_TEST_GROUPS, apart with tabs), a copy
/// of the process runs the program; it says `pid` when the copy starts and `exit` with its status when it
/// ends. Returns in the copy, which goes on to `main`; the end of the input ends the process.
#[cfg(unix)]
pub fn serve() {
    if std::env::var_os("FOGU_TEST_SERVER").is_none() {
        return;
    }
    std::env::remove_var("FOGU_TEST_SERVER");
    let say = |text: String| {
        let line = format!("\x01fogu-test {text}\n");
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
            for name in ["DONE", "CLEANUP", "GROUPS"] {
                std::env::set_var(format!("FOGU_TEST_{name}"), values.next().unwrap_or(""));
            }
            // the input is for the process that copies
            unsafe {
                let nothing = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY);
                libc::dup2(nothing, 0);
                libc::close(nothing);
            }
            return;
        }
        if pid < 0 {
            say(format!("exit {}", 1 << 8));
            continue;
        }
        say(format!("pid {pid}"));
        let mut status = 0;
        while unsafe { libc::waitpid(pid, &mut status, 0) } < 0 {
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                break;
            }
        }
        say(format!("exit {status}"));
    }
}

/// Ends a copy of [`serve`] that takes too long.
#[cfg(unix)]
pub fn kill(pid: i32) {
    unsafe { libc::kill(pid, libc::SIGKILL) };
}
