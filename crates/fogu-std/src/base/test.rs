//! `fogu:test`.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::output::{die, Stream};
use crate::runtime::text::{bytes, Str};
use std::collections::HashMap;
#[cfg(unix)]
use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
use std::sync::Mutex;

/// What `fogu test` asks of the tests of a file, the variables `FOGU_TEST_<name>`. They are read once and
/// taken out of the environment, so that the programs that a test starts do not take themselves for tests.
/// EVENTS says where the events go: `fd:3`, a file descriptor of their own, which the programs that the
/// tests start do not get, with the answers on 4 (Unix); or a mark for lines in the output (Windows). The tests are trusted
/// code: this keeps a test from writing an event by accident, not one that sets out to lie.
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
        #[cfg(unix)]
        if let Some(fd) = map.get("EVENTS").and_then(|w| w.strip_prefix("fd:")).and_then(|n| n.parse::<i32>().ok()) {
            EVENTS_FD.store(fd, SeqCst);
            unsafe {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                libc::fcntl(fd + 1, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
        map
    });
    f(map)
}

/// Does `fogu test` follow this program (its events)?
pub fn followed() -> bool {
    !setting("EVENTS").is_empty()
}

/// A setting of `fogu test`, or "".
pub fn setting(name: &str) -> String {
    settings(|s| s.get(name).cloned().unwrap_or_default())
}

/// An event for `fogu test`, if it runs the program, after what the tests wrote, which goes out first. On
/// Unix it waits for `fogu test` to answer that it has the event: what the program writes after it cannot
/// come before it (`follow`).
fn event(text: &[u8]) {
    send(text, true)
}

/// The last event of a program that is about to end: it does not wait for the answer, which nobody needs
/// (and a core that waits for its own may be reading the answers).
fn last_event(text: &[u8]) {
    send(text, false)
}

#[cfg_attr(not(unix), allow(unused_variables))]
fn send(text: &[u8], wait: bool) {
    let way = setting("EVENTS");
    if way.is_empty() {
        return;
    }
    Stream::Out.flush();
    Stream::Error.flush();
    #[cfg(unix)]
    if let Some(fd) = way.strip_prefix("fd:").and_then(|n| n.parse::<i32>().ok()) {
        // one event at a time, of all the cores
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut token = Token::new();
        write_all(fd, &[token.text(), b" ", text, b"\n"].concat());
        if wait {
            token.wait(fd + 1);
        }
        return;
    }
    // in the output, where it may come after the beginning of a line: it starts with the mark
    Stream::Out.write([b"\x01fogu-test ", way.as_bytes(), b" ", text, b"\n"].concat());
    Stream::Out.flush();
}

/// The file descriptor of the events (FOGU_TEST_EVENTS=fd:3), or -1: for the handlers of signals, which
/// cannot read the settings.
#[cfg(unix)]
static EVENTS_FD: AtomicI32 = AtomicI32::new(-1);

/// Which copy of the process of the tests this is (`serve`): 0 in one that is not a copy. A pid can be
/// used again, by a later copy; the number of the copy is not.
#[cfg(unix)]
static COPY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// What marks an event and its answer, `pid.copy.n`: an answer that is not for this event (one that a
/// process did not read, because it ended first) is left aside. Only `event` reads the answers, one core at
/// a time. Written without allocating, for the handlers of signals.
#[cfg(unix)]
struct Token {
    bytes: [u8; 256],
    len: usize,
}

#[cfg(unix)]
impl Token {
    fn new() -> Token {
        static SENT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut token = Token { bytes: [0; 256], len: 0 };
        token.number(unsafe { libc::getpid() } as u64);
        token.push(b".");
        token.number(COPY.load(SeqCst));
        token.push(b".");
        token.number(SENT.fetch_add(1, SeqCst));
        token
    }

    /// As much of `bytes` as there is room for.
    fn push(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if self.len < self.bytes.len() {
                self.bytes[self.len] = b;
                self.len += 1;
            }
        }
    }

    fn number(&mut self, n: u64) {
        let mut digits = [0u8; 20];
        let (mut n, mut count) = (n, 0);
        loop {
            digits[19 - count] = b'0' + (n % 10) as u8;
            count += 1;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        self.push(&digits[20 - count..]);
    }

    fn text(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// Until the answer to this event comes; if `fogu test` is gone, nobody follows the tests, nor ends them.
    fn wait(&mut self, answers: i32) {
        let mut line = [0u8; 256];
        let mut len = 0;
        loop {
            let mut byte = 0u8;
            match unsafe { libc::read(answers, (&raw mut byte).cast(), 1) } {
                0 => unsafe {
                    if libc::getpgrp() == libc::getpid() {
                        libc::kill(0, libc::SIGKILL);
                    }
                    libc::_exit(1)
                },
                n if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
                n if n < 0 => return,
                _ if byte == b'\n' => {
                    if &line[..len] == self.text() {
                        return;
                    }
                    len = 0;
                }
                _ => {
                    if len < line.len() {
                        line[len] = byte;
                    }
                    len += 1;
                }
            }
        }
    }
}

/// In a handler of a signal that ends the program, in a task: `fogu test` is told whose task it was, as
/// `dying` does, with the error if there is one, without locks or allocating, and without waiting for the
/// answer. True if it was told the error.
#[cfg(unix)]
pub unsafe fn dying_by_signal(owner: i64, message: &[u8]) -> bool {
    let fd = EVENTS_FD.load(SeqCst);
    if fd < 0 || owner == -1 {
        return false;
    }
    let mut line = Token::new();
    line.push(b" task ");
    if owner < 0 {
        line.push(b"-");
    }
    line.number(owner.unsigned_abs());
    if !message.is_empty() {
        line.push(b" ");
        line.push(message);
    }
    line.push(b"\n");
    // one write, shorter than PIPE_BUF: it does not mix with a line of another core
    write_all(fd, line.text());
    !message.is_empty()
}

/// The owner of the task that runs now on this core, in a handler of a signal (-1: the main one).
#[cfg(unix)]
pub unsafe fn owner_now() -> i64 {
    crate::runtime::task::spawned_owner().unwrap_or(-1)
}

#[cfg(unix)]
fn write_all(fd: i32, mut rest: &[u8]) {
    while !rest.is_empty() {
        let n = unsafe { libc::write(fd, rest.as_ptr().cast(), rest.len()) };
        if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if n <= 0 {
            return;
        }
        rest = &rest[n as usize..];
    }
}

/// What runs now, or -1: the tasks that it starts belong to it. A test is its number; the beforeAll of
/// group g is -2 - 2g, and its afterAll -3 - 2g.
pub static OWNER: AtomicI64 = AtomicI64::new(-1);

#[no_mangle]
pub extern "C" fn fogu_test_owner(test: i64) {
    OWNER.store(test, Relaxed);
}

/// The program ends with an error: if it is in a task that a test or a hook started, `fogu test` is told
/// which one, since it may have ended already.
/// The event carries the error, if there is one (it is not written then): what the program writes after
/// an event that is not answered could come before it.
pub fn dying(message: Option<&[u8]>) -> bool {
    let Some(owner) = crate::runtime::task::spawned_owner().filter(|&o| o != -1) else { return false };
    if !followed() {
        return false;
    }
    let mut text = format!("task {owner}").into_bytes();
    if let Some(message) = message {
        text.push(b' ');
        for &b in message {
            match b {
                b'\\' => text.extend_from_slice(b"\\\\"),
                b'\n' => text.extend_from_slice(b"\\n"),
                _ => text.push(b),
            }
        }
    }
    last_event(&text);
    message.is_some()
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
    // `exit` in a task: whose it was first
    dying(None);
    last_event(format!("exit {}", code & 255).as_bytes());
}

/// The program is compiled and starts: for `fogu test`, the time limit is for what comes after this.
pub fn begin() {
    event(b"begin");
}

/// `fogu test` compiles a test file once, in a process that does not run it: each time that it asks, with
/// a line in the input (FOGU_TEST_DONE, FOGU_TEST_CLEANUP and FOGU_TEST_GROUPS, apart with tabs), a copy
/// of the process runs the program, in a group of its own; the copy says `pid` when it starts, and this
/// process `status` with its status when it ends. Returns in the copy, which goes on to `main`; the end of
/// the input ends the process. Without FOGU_TEST_SERVER (`fogu test` with a new process each time), returns
/// at once.
#[cfg(unix)]
pub fn serve() {
    if setting("SERVER").is_empty() {
        // a process of its own: an overflow of the main stack is shown as in a copy
        if !setting("EVENTS").is_empty() {
            unsafe { crate::runtime::system::watch_main_stack() };
            watch_endings();
        }
        return;
    }
    watch_endings();
    let say = |text: String| event(text.as_bytes());
    let mut copies = 0;
    // only this process ends its copies, before it takes them away: then their numbers are still theirs
    unsafe {
        extern "C" fn end_copy(signal: libc::c_int) {
            let pid = CURRENT.load(SeqCst);
            unsafe {
                if pid > 0 {
                    libc::kill(-pid, libc::SIGKILL);
                }
                // the time limit (`fogu test` asks with SIGUSR1); the others end this process too
                if signal != libc::SIGUSR1 {
                    libc::signal(signal, libc::SIG_DFL);
                    libc::raise(signal);
                }
            }
        }
        libc::signal(libc::SIGUSR1, end_copy as *const () as libc::sighandler_t);
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
            if libc::signal(signal, end_copy as *const () as libc::sighandler_t) == libc::SIG_IGN {
                libc::signal(signal, libc::SIG_IGN);
            }
        }
    }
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
        copies += 1;
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            COPY.store(copies, SeqCst);
            unsafe {
                for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT, libc::SIGUSR1] {
                    libc::signal(signal, libc::SIG_DFL);
                }
            }
            let mut values = line.split('\t');
            settings(|s| {
                for name in ["DONE", "CLEANUP", "GROUPS"] {
                    s.insert(name.into(), values.next().unwrap_or("").into());
                }
            });
            // the input is for the process that copies; the programs that the tests start are in the group of
            // the copy, which `fogu test` ends with it
            unsafe {
                let nothing = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY);
                libc::dup2(nothing, 0);
                libc::close(nothing);
                libc::setpgid(0, 0);
                crate::runtime::system::watch_main_stack();
            }
            // the copy says it, before its own events
            say(format!("pid {}", std::process::id()));
            return;
        }
        if pid < 0 {
            say(format!("status {}", 1 << 8));
            continue;
        }
        unsafe { libc::setpgid(pid, pid) };
        CURRENT.store(pid, SeqCst);
        // the copy has ended, and is not yet taken away: its group is ended while its number is still its own
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            while libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT) < 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {}
            CURRENT.store(0, SeqCst);
            libc::kill(-pid, libc::SIGKILL);
        }
        let mut status = 0;
        while unsafe { libc::waitpid(pid, &mut status, 0) } < 0 {
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                break;
            }
        }
        say(format!("status {status}"));
    }
}

/// Under `fogu test`, how the program can end besides `die` and `exit`: a panic of the runtime, and the
/// signals of a crash. In a task, whose task it was is said first; then it ends as it would have.
#[cfg(unix)]
fn watch_endings() {
    let shown = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !dying(Some(info.to_string().as_bytes())) {
            shown(info)
        }
    }));
    #[cfg(unix)]
    unsafe {
        extern "C" fn crash(signal: libc::c_int) {
            unsafe {
                dying_by_signal(owner_now(), b"");
                libc::signal(signal, libc::SIG_DFL);
                libc::raise(signal);
            }
        }
        for signal in [libc::SIGILL, libc::SIGFPE, libc::SIGABRT] {
            libc::signal(signal, crash as *const () as libc::sighandler_t);
        }
    }
}

/// The copy that runs now (`serve`), not yet taken away, or 0.
#[cfg(unix)]
static CURRENT: AtomicI32 = AtomicI32::new(0);

/// The processes that copy (`serve`) of `fogu test`, which end their copies on a signal (0: a free place).
#[cfg(unix)]
static SERVERS: [AtomicI32; 1024] = [const { AtomicI32::new(0) }; 1024];

/// A process that copies has started: `end_groups_on_signals` tells it to end its copy, until
/// `forget_server`, before it is taken away.
#[cfg(unix)]
pub fn follow_server(pid: i32) {
    let _ = SERVERS.iter().any(|g| g.compare_exchange(0, pid, SeqCst, SeqCst).is_ok());
}

#[cfg(unix)]
pub fn forget_server(pid: i32) {
    let _ = SERVERS.iter().any(|g| g.compare_exchange(pid, 0, SeqCst, SeqCst).is_ok());
}

/// The time limit of a copy: its process ends it, and its group.
#[cfg(unix)]
pub fn end_copy_of(server: i32) {
    if server > 0 {
        unsafe { libc::kill(server, libc::SIGUSR1) };
    }
}

/// The groups of the runs of the tests that `fogu test` follows now (0: a free place). Only processes
/// that it has not yet taken away (`waitpid`).
#[cfg(unix)]
static GROUPS: [AtomicI32; 1024] = [const { AtomicI32::new(0) }; 1024];

/// A run of the tests has begun, in the group `pid`: `end_groups_on_signals` ends it, until `kill_group`.
#[cfg(unix)]
pub fn follow_group(pid: i32) {
    let _ = GROUPS.iter().any(|g| g.compare_exchange(0, pid, SeqCst, SeqCst).is_ok());
}

/// Ends the process `pid` and the programs of its group: a run of the tests that takes too long, or what
/// is left of one that ended. Only while `pid`, the leader, is not yet taken away (`waitpid`): until then
/// the number is still its own.
#[cfg(unix)]
pub fn kill_group(pid: i32) {
    if pid > 0 {
        unsafe { libc::kill(-pid, libc::SIGKILL) };
        forget_group(pid);
    }
}

/// A group that `fogu test` no longer follows (`follow_group`).
#[cfg(unix)]
pub fn forget_group(pid: i32) {
    let _ = GROUPS.iter().any(|g| g.compare_exchange(pid, 0, SeqCst, SeqCst).is_ok());
}

/// Has the child `pid` ended? It is not taken away (`WNOWAIT`), so that its group can still be ended.
/// Waits for it if `wait`.
#[cfg(unix)]
pub fn ended(pid: i32, wait: bool) -> bool {
    let options = libc::WEXITED | libc::WNOWAIT | if wait { 0 } else { libc::WNOHANG };
    loop {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        if unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, options) } == 0 {
            return unsafe { info.si_pid() } == pid;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            // not a child that can be waited for: as if it had ended
            return true;
        }
    }
}

/// For `fogu test`: the tests are in groups of their own, so Ctrl-C and the end of the terminal only reach
/// `fogu test`, which ends them first and then itself, by the same signal.
#[cfg(unix)]
pub fn end_groups_on_signals() {
    extern "C" fn end(signal: libc::c_int) {
        for server in &SERVERS {
            let pid = server.load(SeqCst);
            if pid > 0 {
                unsafe { libc::kill(pid, libc::SIGTERM) };
            }
        }
        for group in &GROUPS {
            let pid = group.load(SeqCst);
            if pid > 0 {
                unsafe { libc::kill(-pid, libc::SIGKILL) };
            }
        }
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
        unsafe {
            // one that was ignored (nohup) stays so
            if libc::signal(signal, end as *const () as libc::sighandler_t) == libc::SIG_IGN {
                libc::signal(signal, libc::SIG_IGN);
            }
        }
    }
}

/// For `fogu test`, in a process that it starts (before `exec`): the events go to file descriptor 3, and
/// the answers come from 4.
#[cfg(unix)]
pub fn events_to_3(events: i32, answers: i32) -> std::io::Result<()> {
    // out of the way of 3 and 4 first
    let events = unsafe { libc::fcntl(events, libc::F_DUPFD, 10) };
    let answers = unsafe { libc::fcntl(answers, libc::F_DUPFD, 10) };
    if events < 0 || answers < 0 || unsafe { libc::dup2(events, 3) } < 0 || unsafe { libc::dup2(answers, 4) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    unsafe {
        libc::close(events);
        libc::close(answers);
    }
    Ok(())
}

/// For `fogu test`: what a process writes (`out`) and its events, a line each, given in their order: when
/// an event comes, all that the process wrote before it is already in its pipe, and goes first; then the
/// process is told (`answers`) and goes on. Gives `(false, text)` and `(true, event)` until both pipes
/// end, or `give` says to stop.
#[cfg(unix)]
pub fn follow(out: std::os::fd::OwnedFd, events: std::os::fd::OwnedFd, answers: std::os::fd::OwnedFd, mut give: impl FnMut(bool, String) -> bool) {
    use std::os::fd::AsRawFd;
    let fds = [out.as_raw_fd(), events.as_raw_fd()];
    for fd in fds {
        unsafe { libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK) };
    }
    let mut open = [true, true];
    let mut kept = [Vec::new(), Vec::new()];
    // reads what is there; false at the end of the pipe
    let read = |i: usize, kept: &mut [Vec<u8>; 2]| -> bool {
        let mut buffer = [0u8; 8192];
        loop {
            let n = unsafe { libc::read(fds[i], buffer.as_mut_ptr().cast(), buffer.len()) };
            if n > 0 {
                kept[i].extend_from_slice(&buffer[..n as usize]);
                continue;
            }
            if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return n < 0;
        }
    };
    let take_lines = |kept: &mut Vec<u8>, all: bool| -> Option<String> {
        let end = if all { kept.len() } else { kept.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1) };
        (end > 0).then(|| String::from_utf8_lossy(&kept.drain(..end).collect::<Vec<_>>()).into_owned())
    };
    while open[0] || open[1] {
        let mut polled: Vec<libc::pollfd> = (0..2).filter(|&i| open[i]).map(|i| libc::pollfd { fd: fds[i], events: libc::POLLIN, revents: 0 }).collect();
        if unsafe { libc::poll(polled.as_mut_ptr(), polled.len() as libc::nfds_t, -1) } < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        let ready = |i: usize| polled.iter().any(|p| p.fd == fds[i] && p.revents != 0);
        if ready(1) {
            // what was written before the event first
            if open[0] {
                open[0] = read(0, &mut kept);
            }
            if let Some(text) = take_lines(&mut kept[0], true) {
                if !give(false, text) {
                    return;
                }
            }
            open[1] = read(1, &mut kept);
            while let Some(end) = kept[1].iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = kept[1].drain(..=end).collect();
                // `token event`: the event, and the token is the answer
                let line = &line[..end];
                let (token, event) = match line.iter().position(|&b| b == b' ') {
                    Some(at) => (&line[..at], &line[at + 1..]),
                    None => (&line[..0], line),
                };
                if !give(true, String::from_utf8_lossy(event).into_owned()) {
                    return;
                }
                write_all(answers.as_raw_fd(), &[token, b"\n"].concat());
            }
        } else if ready(0) {
            open[0] = read(0, &mut kept);
            if let Some(text) = take_lines(&mut kept[0], !open[0]) {
                if !give(false, text) {
                    return;
                }
            }
        }
    }
}
