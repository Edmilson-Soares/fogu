//! `fogu:net`: TCP and UDP sockets that never block the thread. What has to wait gives the turn to the
//! other tasks (`task::wait_system`).

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::task::{self, Poll};
use crate::runtime::bytes::{self as data, view};
use crate::runtime::output::fogu_flush;
use crate::runtime::text::{bytes, Str};
use crate::runtime::worker::{Effect, NAMES};
use crate::system::{code, reason};
use socket2::{Domain, Protocol, Socket, Type};
use std::any::Any;
use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read};
use std::mem::MaybeUninit;
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::{Duration, Instant};

// what the module copies right after the call, before any other task runs
per_thread! { static TEXT: Buffer = Buffer::new(); }
per_thread! { static SENDER: Buffer = Buffer::new(); }
per_thread! { static PROBLEM: Buffer = Buffer::new(); }
per_thread! { static CODE: Buffer = Buffer::new(); }

#[no_mangle]
pub unsafe extern "C" fn fogu_net_text() -> Str {
    TEXT.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_net_sender() -> Str {
    SENDER.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_net_problem() -> Str {
    PROBLEM.get().pointer()
}

#[no_mangle]
pub unsafe extern "C" fn fogu_net_code() -> Str {
    CODE.get().pointer()
}

/// What to tell the program, with the code of the error if it has one.
pub struct Problem {
    pub text: String,
    code: &'static str,
}
impl From<String> for Problem {
    fn from(text: String) -> Problem {
        Problem { text, code: "" }
    }
}
impl From<&str> for Problem {
    fn from(text: &str) -> Problem {
        Problem { text: text.into(), code: match text { CLOSED => "CLOSED", TIMED_OUT => "TIMED_OUT", _ => "" } }
    }
}

type Done<T = ()> = Result<T, Problem>;

const TIMED_OUT: &str = "timed out";

const CLOSED: &str = "the connection is closed";

fn problem(what: &str, e: &io::Error) -> Problem {
    Problem { text: format!("{what}: {}", reason(e)), code: code(e) }
}

/// The result, or 0 and the problem.
fn tell(done: Done<i64>) -> i64 {
    done.unwrap_or_else(|p| {
        unsafe { PROBLEM.get() }.set(p.text);
        unsafe { CODE.get() }.set(p.code);
        0
    })
}

fn set_text(text: impl AsRef<[u8]>) {
    unsafe { TEXT.get() }.set(text);
}

/// Addresses are only for messages when they are not valid: there any text will do.
unsafe fn text(s: Str) -> String {
    String::from_utf8_lossy(bytes(s)).into_owned()
}

// ---- asking the system which sockets are ready ----

#[cfg(unix)]
mod system {
    pub use libc::{poll, pollfd, POLLIN, POLLOUT};
    pub type Count = libc::nfds_t;
    pub type Handle = std::os::fd::RawFd;
    pub fn handle(s: &impl std::os::fd::AsRawFd) -> i64 {
        s.as_raw_fd().into()
    }
}
#[cfg(windows)]
#[allow(non_camel_case_types)]
mod system {
    #[repr(C)]
    pub struct pollfd {
        pub fd: Handle,
        pub events: i16,
        pub revents: i16,
    }
    pub const POLLIN: i16 = 0x0300;
    pub const POLLOUT: i16 = 0x0010;
    pub type Count = u32;
    pub type Handle = usize;
    extern "system" {
        #[link_name = "WSAPoll"]
        pub fn poll(items: *mut pollfd, count: Count, ms: i32) -> i32;
    }
    pub fn handle(s: &impl std::os::windows::io::AsRawSocket) -> i64 {
        s.as_raw_socket() as i64
    }
}
pub(super) use system::handle;
use system::pollfd;

pub(super) fn poll(items: &mut [Poll], time: Option<Duration>) {
    per_thread! { static ASKED: Vec<pollfd> = Vec::new(); }
    let asked = unsafe { ASKED.get() };
    asked.clear();
    asked.extend(items.iter().map(|i| pollfd {
        fd: i.handle as system::Handle,
        events: if i.writing { system::POLLOUT } else { system::POLLIN },
        revents: 0,
    }));
    let ms = time.map_or(-1, |t| t.as_nanos().div_ceil(1_000_000).min(1_000_000_000) as i32);
    let n = unsafe { system::poll(asked.as_mut_ptr(), asked.len() as system::Count, ms) };
    if n < 0 && io::Error::last_os_error().kind() == ErrorKind::Interrupted {
        return;
    }
    // errors count as ready: the operation says what they are
    for (item, asked) in items.iter_mut().zip(asked) {
        item.ready = n < 0 || asked.revents != 0;
    }
}

/// Tasks can wait for the handles of the system.
pub fn use_poller() {
    task::set_poller(poll);
}

/// What turns the bytes of a connection into others on the way: TLS. Only `fogu:tls` puts one there, so a
/// program that does not use it does not have its code. Nothing here waits (`WouldBlock` says that it has to),
/// except `close` after a failed handshake, which gives the alert up to about 100 ms to arrive.
pub(super) trait Layer: Send + Sync {
    /// What has to happen before the first byte. `Some(writing)`: what it waits for; `None`: it is done.
    fn start(&self, socket: &Socket) -> io::Result<Option<bool>>;
    /// Adds what arrived to `into`; false at the end.
    fn read(&self, socket: &Socket, into: &mut Vec<u8>) -> io::Result<bool>;
    /// How many bytes it took. `flush` says when they are on their way.
    fn write(&self, socket: &Socket, data: &[u8]) -> io::Result<usize>;
    fn flush(&self, socket: &Socket) -> io::Result<()>;
    /// Tells the other side that nothing more will be written.
    fn finish(&self, socket: &Socket) -> io::Result<()>;
    /// The last thing that happens, if nobody has to wait for it.
    fn close(&self, socket: &Socket);
    /// As `is_quiet`.
    fn is_quiet(&self, socket: &Socket) -> bool;
}

// ---- the sockets of the program: an id never means another socket, even after it is closed ----

/// Two tasks can use the same one, also on different cores: one reads while the other writes.
pub(super) struct Open {
    id: i64,
    socket: Socket,
    layer: OnceLock<Arc<dyn Layer>>,
    /// Of the protocol that is spoken over it, if that keeps something: HTTP/2.
    upper: OnceLock<Arc<dyn Any + Send + Sync>>,
    state: Mutex<State>,
    /// How many tasks wait for it.
    waiting: AtomicUsize,
    closed: AtomicBool,
}
struct State {
    /// In milliseconds; -1 is without limit.
    timeout: i64,
    /// The other side will not write more.
    ended: bool,
    buffer: Vec<u8>,
}

impl Open {
    /// Never kept during a wait.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Default)]
struct Entry {
    generation: i64,
    open: Option<Arc<Open>>,
}
static ENTRIES: RwLock<Vec<Entry>> = RwLock::new(Vec::new());

fn place(id: i64) -> usize {
    ((id & 0xFFFF_FFFF) - 1) as usize
}
/// The socket exists while someone has this, even after it is closed: its number is not of another one.
fn find(id: i64) -> Option<Arc<Open>> {
    let entries = ENTRIES.read().unwrap_or_else(|e| e.into_inner());
    entries.get(place(id)).filter(|e| e.generation == id >> 32)?.open.clone()
}
fn open(id: i64) -> Done<Arc<Open>> {
    find(id).ok_or_else(|| CLOSED.into())
}

fn keep(socket: Socket) -> i64 {
    let mut entries = ENTRIES.write().unwrap_or_else(|e| e.into_inner());
    let i = FREE_PLACES.lock().unwrap_or_else(|e| e.into_inner()).pop().unwrap_or_else(|| {
        entries.push(Entry::default());
        entries.len() - 1
    });
    let entry = &mut entries[i];
    entry.generation += 1;
    let id = entry.generation << 32 | (i as i64 + 1);
    let state = Mutex::new(State { timeout: -1, ended: false, buffer: Vec::new() });
    entry.open = Some(Arc::new(Open { id, socket, layer: OnceLock::new(), upper: OnceLock::new(), state, waiting: AtomicUsize::new(0), closed: AtomicBool::new(false) }));
    id
}
/// Those of closed sockets. The lock of `ENTRIES` comes first.
static FREE_PLACES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

#[no_mangle]
pub unsafe extern "C" fn fogu_net_close(id: i64) {
    let taken = {
        let mut entries = ENTRIES.write().unwrap_or_else(|e| e.into_inner());
        let entry = entries.get_mut(place(id)).filter(|e| e.generation == id >> 32);
        let taken = entry.and_then(|e| e.open.take());
        if taken.is_some() {
            FREE_PLACES.lock().unwrap_or_else(|e| e.into_inner()).push(place(id));
        }
        taken
    };
    let Some(o) = taken else { return };
    // who starts to wait adds itself and then looks at `closed`; this is the other way round
    o.closed.store(true, SeqCst);
    if let Some(layer) = o.layer.get() {
        layer.close(&o.socket);
    }
    if o.waiting.load(SeqCst) > 0 {
        task::wake_system(id);
    }
}
#[no_mangle]
pub extern "C" fn fogu_net_is_open(id: i64) -> i64 {
    find(id).is_some().into()
}
#[no_mangle]
pub extern "C" fn fogu_net_set_timeout(id: i64, ms: i64) {
    if let Some(o) = find(id) {
        o.state().timeout = if ms > 0 { ms } else { -1 };
    }
}

/// Until the socket is ready; it can also be closed meanwhile.
fn wait_for(o: &Open, writing: bool) -> Done {
    let timeout = o.state().timeout;
    wait_within(o, writing, timeout)
}
fn wait_within(o: &Open, writing: bool, timeout: i64) -> Done {
    o.waiting.fetch_add(1, SeqCst);
    let ready = if o.closed.load(SeqCst) { -1 } else { unsafe { task::wait_system(handle(&o.socket), o.id, writing, timeout) } };
    o.waiting.fetch_sub(1, SeqCst);
    if ready < 0 || o.closed.load(SeqCst) {
        return Err(CLOSED.into());
    }
    if ready == 0 { Err(TIMED_OUT.into()) } else { Ok(()) }
}

/// Does `f` with the socket, as many times as it takes until it does not have to wait.
fn until_done<T>(id: i64, writing: bool, what: &str, mut f: impl FnMut(&Open) -> io::Result<T>) -> Done<T> {
    let o = open(id)?;
    loop {
        match f(&o) {
            Ok(v) => return Ok(v),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => wait_for(&o, writing)?,
            Err(e) => return Err(problem(what, &e)),
        }
    }
}

/// From here on, everything goes through `layer`. `ms` is for all of its start; 0, no limit.
pub(super) fn put_layer(id: i64, layer: Arc<dyn Layer>, ms: i64) -> Done {
    let o = open(id)?;
    // someone in the middle can have written it, to pass for the other side
    if !o.state().buffer.is_empty() {
        return Err("there is data before TLS that nobody read".into());
    }
    o.layer.set(layer.clone()).map_err(|_| "the connection already has TLS")?;
    let deadline = (ms > 0).then(|| Instant::now() + Duration::from_millis(ms as u64));
    loop {
        match layer.start(&o.socket) {
            Ok(None) => return Ok(()),
            Ok(Some(writing)) => {
                let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
                if left.is_some_and(|left| left.is_zero()) {
                    return Err(TIMED_OUT.into());
                }
                wait_within(&o, writing, left.map_or(-1, |left| left.as_millis() as i64 + 1))?;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(Problem { text: reason(&e), code: code(&e) }),
        }
    }
}

/// What never has to wait also gives the turn, now and then.
pub(super) fn count_operation() {
    per_thread! { static COUNT: u32 = 0; }
    let count = unsafe { COUNT.get() };
    *count = count.wrapping_add(1);
    if *count % 32 == 0 {
        unsafe { task::give_turn() };
    }
}

// ---- addresses ----

/// Asking for the addresses of a name stops the thread, so it is another one that does it.
fn look_up(host: &str, port: u16, what: &str) -> Done<Vec<SocketAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    fogu_flush();
    let name = host.to_string();
    let found = NAMES.call(Effect::Reads, move || (name.as_str(), port).to_socket_addrs().map(|all| all.collect::<Vec<_>>()));
    found.map_err(|e| {
        let why = reason(&e);
        let text = format!("{what}: {}", why.strip_prefix("failed to lookup address information: ").unwrap_or(&why));
        Problem { text, code: "NAME_NOT_RESOLVED" }
    })
}

/// "host:port" or "[::1]:port"; without a host, every address of the machine.
fn parse(address: &str, passive: bool) -> Done<Vec<SocketAddr>> {
    let invalid = || format!("{}: is not an address: use host:port", if address.is_empty() { "\"\"" } else { address });
    let (host, port) = address.rsplit_once(':').ok_or_else(invalid)?;
    let port: u16 = Some(port).filter(|p| p.bytes().all(|c| c.is_ascii_digit())).and_then(|p| p.parse().ok()).ok_or_else(invalid)?;
    let inside = host.strip_prefix('[').and_then(|h| h.strip_suffix(']'));
    let host = match inside {
        Some(h) => h,
        None if host.contains(':') => return Err(invalid().into()),
        None => host,
    };
    if host.is_empty() {
        return if passive { Ok(vec![(Ipv4Addr::UNSPECIFIED, port).into()]) } else { Err(invalid().into()) };
    }
    look_up(host, port, address)
}

/// Does `f` with each address until one is good.
fn first_good(address: &str, all: &[SocketAddr], f: impl Fn(&SocketAddr) -> Done<Socket>) -> Done<i64> {
    use_poller();
    let mut last = format!("{address}: it has no addresses").into();
    for a in all {
        match f(a) {
            Ok(socket) => return Ok(keep(socket)),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn new_socket(a: &SocketAddr, kind: Type) -> io::Result<Socket> {
    Socket::new(Domain::for_address(*a), kind, Some(if kind == Type::STREAM { Protocol::TCP } else { Protocol::UDP }))
}

fn bind(address: &str, kind: Type) -> Done<i64> {
    let bound = |a: &SocketAddr| {
        let s = new_socket(a, kind)?;
        #[cfg(windows)]
        exclusive(&s);
        #[cfg(unix)]
        if kind == Type::STREAM {
            let _ = s.set_reuse_address(true);
        }
        s.bind(&(*a).into())?;
        if kind == Type::STREAM {
            s.listen(1024)?;
        }
        s.set_nonblocking(true)?;
        Ok(s)
    };
    first_good(address, &parse(address, true)?, |a| bound(a).map_err(|e| problem(address, &e)))
}
/// No other program can take the same address.
#[cfg(windows)]
fn exclusive(s: &Socket) {
    const SOL_SOCKET: i32 = 0xFFFF;
    const SO_EXCLUSIVEADDRUSE: i32 = !4;
    extern "system" {
        fn setsockopt(s: usize, level: i32, name: i32, value: *const i32, length: i32) -> i32;
    }
    unsafe { setsockopt(handle(s) as usize, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, &1, 4) };
}
#[no_mangle]
pub unsafe extern "C" fn fogu_net_listen(address: Str) -> i64 {
    tell(bind(&text(address), Type::STREAM))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_net_bind(address: Str) -> i64 {
    tell(bind(&text(address), Type::DGRAM))
}

#[no_mangle]
pub extern "C" fn fogu_net_accept(id: i64) -> i64 {
    count_operation();
    let accepted = until_done(id, false, "accept", |o| loop {
        match o.socket.accept() {
            // the other side gave up before
            Err(e) if matches!(e.kind(), ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset) => {}
            other => break other,
        }
    });
    tell(accepted.and_then(|(s, _)| {
        s.set_nonblocking(true).map_err(|e| problem("accept", &e))?;
        let _ = s.set_tcp_nodelay(true);
        Ok(keep(s))
    }))
}

fn connect(address: &str, ms: i64) -> Done<i64> {
    let connected = |a: &SocketAddr| {
        let fail = |e: io::Error| problem(address, &e);
        let s = new_socket(a, Type::STREAM).map_err(fail)?;
        s.set_nonblocking(true).map_err(fail)?;
        let _ = s.set_tcp_nodelay(true);
        if let Err(e) = s.connect(&(*a).into()) {
            #[cfg(unix)]
            let waits = e.raw_os_error() == Some(libc::EINPROGRESS);
            #[cfg(not(unix))]
            let waits = e.kind() == ErrorKind::WouldBlock;
            if !waits {
                return Err(fail(e));
            }
            if unsafe { task::wait_system(handle(&s), 0, true, if ms > 0 { ms } else { -1 }) } == 0 {
                return Err(Problem { text: format!("{address}: timed out"), code: "TIMED_OUT" });
            }
            if let Some(e) = s.take_error().unwrap_or_else(Some) {
                return Err(fail(e));
            }
        }
        Ok(s)
    };
    first_good(address, &parse(address, false)?, connected)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_net_connect(address: Str, ms: i64) -> i64 {
    tell(connect(&text(address), ms))
}

/// 0 the own address, 1 the one of the other side
#[no_mangle]
pub extern "C" fn fogu_net_address(id: i64, peer: i64) {
    let address = find(id).and_then(|o| if peer != 0 { o.socket.peer_addr() } else { o.socket.local_addr() }.ok()?.as_socket());
    set_text(address.map_or(String::new(), |a| a.to_string()));
}

// ---- writing and reading ----

/// A closed connection is an error for the program, not a signal that ends it.
#[cfg(any(target_os = "linux", target_os = "android"))]
const NO_SIGNAL: i32 = libc::MSG_NOSIGNAL;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const NO_SIGNAL: i32 = 0; // socket2 says it to each socket

pub(super) fn send_some(socket: &Socket, data: &[u8]) -> io::Result<usize> {
    socket.send_with_flags(data, NO_SIGNAL)
}

pub(super) fn write(id: i64, mut data: &[u8]) -> Done<i64> {
    while !data.is_empty() {
        let part = &data[..data.len().min(1 << 20)];
        let n = until_done(id, true, "write", |o| match o.layer.get() {
            Some(layer) => layer.write(&o.socket, part),
            None => send_some(&o.socket, part),
        })?;
        data = &data[n..];
    }
    until_done(id, true, "write", |o| o.layer.get().map_or(Ok(()), |layer| layer.flush(&o.socket)))?;
    Ok(1)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_net_write(id: i64, data: i64) -> i64 {
    count_operation();
    tell(write(id, view(data)))
}

/// Nothing more will be written: the other side sees the end.
#[no_mangle]
pub extern "C" fn fogu_net_finish(id: i64) {
    if let Some(o) = find(id) {
        let _ = until_done(id, true, "finish", |o| o.layer.get().map_or(Ok(()), |layer| layer.finish(&o.socket)));
        let _ = o.socket.shutdown(Shutdown::Write);
    }
}

/// More bytes to the buffer, or the end.
fn receive_more(id: i64) -> Done {
    until_done(id, false, "read", receive_once)
}
fn receive_once(o: &Open) -> io::Result<()> {
    per_thread! { static BYTES: Vec<u8> = Vec::new(); }
    if let Some(layer) = o.layer.get() {
        let mut new = Vec::new();
        let more = layer.read(&o.socket, &mut new)?;
        let mut state = o.state();
        state.buffer.append(&mut new);
        state.ended = !more;
        return Ok(());
    }
    let room = unsafe { BYTES.get() };
    room.resize(65536, 0);
    let n = (&o.socket).read(room)?;
    let mut state = o.state();
    state.buffer.extend(&room[..n]);
    state.ended = n == 0;
    Ok(())
}

/// For `fogu:http`: does `f` with what was received and nobody took.
pub(super) fn with_held<T>(id: i64, f: impl FnOnce(&mut Vec<u8>) -> T) -> Done<T> {
    open(id).map(|o| f(&mut o.state().buffer))
}

/// What `put_upper` left there, if it is a `T`.
pub(super) fn upper<T: Send + Sync + 'static>(id: i64) -> Option<Arc<T>> {
    find(id)?.upper.get()?.clone().downcast().ok()
}
pub(super) fn put_upper<T: Send + Sync + 'static>(id: i64, what: Arc<T>) {
    if let Some(o) = find(id) {
        let _ = o.upper.set(what);
    }
}

/// More to `with_held` without waiting: `None` if nothing arrived, and false at the end.
pub(super) fn receive_now(id: i64) -> Done<Option<bool>> {
    let o = open(id)?;
    if o.state().ended {
        return Ok(Some(false));
    }
    loop {
        match receive_once(&o) {
            Ok(()) => return Ok(Some(!o.state().ended)),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(problem("read", &e)),
        }
    }
}

/// Can it be used for another message? Not if the other side has closed it, or wrote what nobody asked for.
pub(super) fn is_quiet(id: i64) -> bool {
    let Some(o) = find(id) else { return false };
    let state = o.state();
    if state.ended || !state.buffer.is_empty() {
        return false;
    }
    if let Some(layer) = o.layer.get() {
        return layer.is_quiet(&o.socket);
    }
    matches!(o.socket.peek(&mut [MaybeUninit::uninit()]), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
}

/// More to `with_held`, with a limit that is only of this time; false at the end.
pub(super) fn receive_within(id: i64, limit: Option<Duration>) -> Done<bool> {
    let o = open(id)?;
    let before = {
        let mut state = o.state();
        if state.ended {
            return Ok(false);
        }
        let before = state.timeout;
        if let Some(limit) = limit {
            state.timeout = limit.as_millis().clamp(1, 1 << 40) as i64;
        }
        before
    };
    let done = receive_more(id);
    let mut state = o.state();
    state.timeout = before;
    done.map(|()| !state.ended)
}

/// The first `n` bytes of the buffer are the text, and `skip` more are left out.
fn take(o: &mut State, n: usize, skip: usize) -> Done<i64> {
    if o.buffer[..n].contains(&0) {
        return Err("read: it is not text: it has a zero byte (readBytes and receive take any bytes)".into());
    }
    take_bytes(o, n, skip)
}

/// What `fogu_net_data` gives.
fn take_bytes(o: &mut State, n: usize, skip: usize) -> Done<i64> {
    set_text(&o.buffer[..n]);
    o.buffer.drain(..n + skip);
    Ok(1)
}

/// How many bytes do not end in the middle of a character.
fn whole_characters(b: &[u8]) -> usize {
    let back = b.iter().rev().take(3).take_while(|c| **c & 0xC0 == 0x80).count();
    let Some(first) = b.len().checked_sub(back + 1) else { return b.len() };
    let needs = match b[first] {
        0xF0.. => 4,
        0xE0.. => 3,
        0xC0.. => 2,
        _ => 1,
    };
    if needs > back + 1 { first } else { b.len() }
}

/// 1 text, 2 the end
fn read(id: i64) -> Done<i64> {
    loop {
        let open = open(id)?;
        let mut o = open.state();
        let n = if o.ended { o.buffer.len() } else { whole_characters(&o.buffer) };
        if n > 0 {
            return take(&mut o, n, 0);
        }
        if o.ended {
            return Ok(2);
        }
        drop(o);
        receive_more(id)?;
    }
}
#[no_mangle]
pub extern "C" fn fogu_net_read(id: i64) -> i64 {
    count_operation();
    tell(read(id))
}

fn read_line(id: i64) -> Done<i64> {
    const LONGEST: usize = 16 * 1024 * 1024;
    let mut seen = 0;
    loop {
        let open = open(id)?;
        let mut o = open.state();
        // another task can have read from it meanwhile
        let from = if seen > o.buffer.len() { 0 } else { seen };
        if let Some(end) = o.buffer[from..].iter().position(|c| *c == b'\n').map(|n| from + n) {
            let cr = usize::from(end > 0 && o.buffer[end - 1] == b'\r');
            return take(&mut o, end - cr, 1 + cr);
        }
        if o.ended {
            let n = o.buffer.len();
            return if n > 0 { take(&mut o, n, 0) } else { Ok(2) };
        }
        if o.buffer.len() > LONGEST {
            return Err("read: the line is too long".into());
        }
        seen = o.buffer.len();
        drop(o);
        receive_more(id)?;
    }
}
#[no_mangle]
pub extern "C" fn fogu_net_read_line(id: i64) -> i64 {
    count_operation();
    tell(read_line(id))
}

fn read_bytes(id: i64, n: i64) -> Done<i64> {
    let n = usize::try_from(n).map_err(|_| "read: a negative number of bytes")?;
    loop {
        let open = open(id)?;
        let mut o = open.state();
        if o.buffer.len() >= n {
            return take_bytes(&mut o, n, 0);
        }
        if o.ended {
            return Err("read: the connection ended before".into());
        }
        drop(o);
        receive_more(id)?;
    }
}
#[no_mangle]
pub extern "C" fn fogu_net_read_bytes(id: i64, n: i64) -> i64 {
    count_operation();
    tell(read_bytes(id, n))
}

/// What arrived, which may be any bytes: 1, or 2 at the end
fn read_some(id: i64) -> Done<i64> {
    loop {
        let open = open(id)?;
        let mut o = open.state();
        let n = o.buffer.len();
        if n > 0 {
            return take_bytes(&mut o, n, 0);
        }
        if o.ended {
            return Ok(2);
        }
        drop(o);
        receive_more(id)?;
    }
}
#[no_mangle]
pub extern "C" fn fogu_net_read_some(id: i64) -> i64 {
    count_operation();
    tell(read_some(id))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_net_data() -> i64 {
    data::new(&TEXT.get().0)
}

fn read_all(id: i64, binary: bool) -> Done<i64> {
    loop {
        let open = open(id)?;
        let mut o = open.state();
        if o.ended {
            let n = o.buffer.len();
            return if binary { take_bytes(&mut o, n, 0) } else { take(&mut o, n, 0) };
        }
        drop(o);
        receive_more(id)?;
    }
}
#[no_mangle]
pub extern "C" fn fogu_net_read_all(id: i64, binary: i64) -> i64 {
    tell(read_all(id, binary != 0))
}

// ---- UDP ----

fn send(id: i64, address: &str, data: &[u8]) -> Done<i64> {
    let to = *parse(address, false)?.first().ok_or_else(|| format!("{address}: it has no addresses"))?;
    until_done(id, true, address, |o| o.socket.send_to_with_flags(data, &to.into(), NO_SIGNAL)).map(|_| 1)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_net_send(id: i64, address: Str, data: i64) -> i64 {
    count_operation();
    tell(send(id, &text(address), view(data)))
}

/// A socket that only talks with one address.
#[no_mangle]
pub unsafe extern "C" fn fogu_net_udp_connect(address: Str) -> i64 {
    let address = text(address);
    let connected = |a: &SocketAddr| {
        let s = new_socket(a, Type::DGRAM)?;
        s.connect(&(*a).into())?;
        s.set_nonblocking(true)?;
        Ok(s)
    };
    tell(parse(&address, false).and_then(|all| first_good(&address, &all, |a| connected(a).map_err(|e| problem(&address, &e)))))
}

#[no_mangle]
pub extern "C" fn fogu_net_receive(id: i64) -> i64 {
    count_operation();
    tell(until_done(id, false, "receive", receive_from).and_then(|(packet, from)| {
        set_text(packet);
        unsafe { SENDER.get() }.set(from);
        Ok(1)
    }))
}
fn receive_from(o: &Open) -> io::Result<(Vec<u8>, String)> {
    loop {
        let mut data = Vec::with_capacity(65536);
        match o.socket.recv_from(data.spare_capacity_mut()) {
            // on Windows: an earlier `send` found nobody
            Err(e) if cfg!(windows) && e.kind() == ErrorKind::ConnectionReset => {}
            Err(e) => return Err(e),
            Ok((n, from)) => {
                unsafe { data.set_len(n) };
                return Ok((data, from.as_socket().map_or(String::new(), |a| a.to_string())));
            }
        }
    }
}

// ---- the addresses of a name ----

per_thread! { static FOUND: VecDeque<SocketAddr> = VecDeque::new(); }

#[no_mangle]
pub unsafe extern "C" fn fogu_net_resolve(host: Str) -> i64 {
    let host = text(host);
    let found = if host.is_empty() { Err("resolve: there is no name".into()) } else { look_up(&host, 0, &host) };
    tell(found.map(|all| {
        *FOUND.get() = all.into();
        1
    }))
}
/// The next address: 0 when there are no more.
#[no_mangle]
pub unsafe extern "C" fn fogu_net_next_line() -> i64 {
    let next = FOUND.get().pop_front();
    if let Some(a) = next {
        set_text(a.ip().to_string());
    }
    next.is_some().into()
}
