//! `fogu:webrtc`: channels of data straight between two programs, or a program and a browser. `str0m` has the protocols
//! and never touches the network; one thread for all the peers brings it the packets and the time. The tasks change a peer
//! with its lock, and wait until that thread, or another task, has something new for them.

use super::net::{handle, poll};
use super::webrtc_crypto::provider;
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::bytes::{self as data, view};
use crate::runtime::task::{self, Poll, Waker};
use crate::runtime::text::{bytes, Str};
use crate::runtime::worker::{Effect, NAMES};
use crate::system::reason;
use std::collections::{BTreeMap, VecDeque};
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

/// Bytes of one message, as the browsers have it.
const LARGEST: usize = 256 * 1024;
/// What was sent and the other side does not have yet: `send` waits from here on.
const SENDING: usize = 1024 * 1024;
/// What arrived and no task took. A peer with more than this ends: nobody reads it.
const UNREAD: usize = 64 * 1024 * 1024;
const CHANNELS: usize = 1024;
/// `close` waits until the other side has what was sent, but not more than this.
const GOODBYE: Duration = Duration::from_secs(2);

type Done<T = i64> = Result<T, String>;

per_thread! {
    static TEXT: Buffer = Buffer::new();
    static PROBLEM: Buffer = Buffer::new();
    static CODE: Buffer = Buffer::new();
}

unsafe fn text(s: Str) -> String {
    String::from_utf8_lossy(bytes(s)).into_owned()
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

const CLOSED: &str = "webrtc: the peer is closed";
const LATE: &str = "webrtc: timed out";

/// The result, or -1 and the problem.
fn tell(done: Done) -> i64 {
    done.unwrap_or_else(|why| {
        let code = if why.starts_with(CLOSED) { "CLOSED" } else if why == LATE { "TIMED_OUT" } else { "" };
        unsafe {
            CODE.get().set(code);
            PROBLEM.get().set(why);
        }
        -1
    })
}

fn say(text: impl AsRef<[u8]>) -> i64 {
    unsafe { TEXT.get() }.set(text);
    0
}

// ---- a peer ----

struct Channel {
    id: Option<ChannelId>,
    label: String,
    config: ChannelConfig,
    open: bool,
    /// By this side, when what is in `out` has gone.
    ending: bool,
    closed: bool,
    received: VecDeque<(bool, Vec<u8>)>,
    out: VecDeque<(bool, Vec<u8>)>,
}

struct State {
    rtc: Rtc,
    sockets: Vec<(SocketAddr, UdpSocket)>,
    pending: Option<SdpPendingOffer>,
    /// The two sides agreed: a channel opens without another offer.
    agreed: bool,
    name: &'static str,
    closed: bool,
    channels: BTreeMap<i64, Channel>,
    last: i64,
    /// Those that the other side opened, until `accept` takes them.
    incoming: VecDeque<i64>,
    local: Vec<String>,
    problem: String,
    unread: usize,
    /// When `rtc` wants to know the time.
    next: Instant,
    /// The connection was lost, and the peer ends then if it does not come back.
    lost_at: Option<Instant>,
    patience: Duration,
    waiting: Vec<(Waker, Option<Instant>)>,
}

pub struct Peer {
    state: Mutex<State>,
    /// For a program with nothing else to run.
    changed: Condvar,
}

fn open_channel(label: String, config: ChannelConfig) -> Channel {
    Channel { id: None, label, config, open: false, ending: false, closed: false, received: VecDeque::new(), out: VecDeque::new() }
}

impl State {
    fn number(&self, id: ChannelId) -> Option<i64> {
        self.channels.iter().find(|(_, c)| c.id == Some(id)).map(|(n, _)| *n)
    }
    fn become_(&mut self, name: &'static str) {
        if self.name != name && self.name != "closed" {
            self.name = name;
            self.lost_at = (name == "disconnected").then(|| Instant::now() + self.patience);
        }
    }
    fn end(&mut self, why: &str) {
        if !self.closed {
            self.become_("closed");
            self.closed = true;
            self.problem = why.into();
            for c in self.channels.values_mut() {
                c.closed = true;
                c.open = false;
                c.out.clear();
            }
        }
    }
    fn event(&mut self, e: Event) {
        match e {
            Event::Connected => self.become_("connected"),
            Event::IceConnectionStateChange(s) => match s {
                IceConnectionState::Disconnected if self.name == "connected" => self.become_("disconnected"),
                IceConnectionState::Connected | IceConnectionState::Completed if self.name == "disconnected" => self.become_("connected"),
                _ => {}
            },
            Event::ChannelOpen(id, label) => {
                let n = self.number(id).unwrap_or_else(|| {
                    self.last += 1;
                    let mut c = open_channel(label, ChannelConfig::default());
                    c.id = Some(id);
                    self.channels.insert(self.last, c);
                    self.incoming.push_back(self.last);
                    self.last
                });
                if let Some(c) = self.channels.get_mut(&n) {
                    c.open = !c.closed;
                }
                if self.channels.len() > CHANNELS {
                    self.end(&format!("the other side opened more than {CHANNELS} channels"));
                }
            }
            Event::ChannelData(d) => {
                let Some(c) = self.number(d.id).and_then(|n| self.channels.get_mut(&n)) else { return };
                // what comes after `close` nobody reads
                if c.ending {
                    return;
                }
                self.unread += d.data.len() + 64;
                c.received.push_back((d.binary, d.data));
                if self.unread > UNREAD {
                    self.end("what arrives is not read");
                }
            }
            Event::ChannelClose(id) => {
                if let Some(c) = self.number(id).and_then(|n| self.channels.get_mut(&n)) {
                    c.closed = true;
                    c.open = false;
                    c.out.clear();
                }
            }
            _ => {}
        }
    }
    /// Everything that `rtc` has to say, until it only waits. It has to be after each change.
    fn drain(&mut self) {
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(t)) => {
                    self.next = t;
                    break;
                }
                Ok(Output::Transmit(t)) => {
                    if let Some((_, s)) = self.sockets.iter().find(|(a, _)| *a == t.source) {
                        // one that is lost is sent again
                        let _ = s.send_to(&t.contents, t.destination);
                    }
                }
                Ok(Output::Event(e)) => self.event(e),
                Err(e) => {
                    self.end(&e.to_string());
                    self.rtc.disconnect();
                    break;
                }
            }
        }
        if !self.rtc.is_alive() {
            self.end("the other side ended it");
        }
    }
    /// What waits in the channels goes, as far as there is room.
    fn flush(&mut self) -> bool {
        let mut changed = false;
        for c in self.channels.values_mut() {
            let Some(id) = c.id.filter(|_| c.open) else { continue };
            while let Some((binary, data)) = c.out.front() {
                let Some(mut to) = self.rtc.channel(id) else { break };
                match to.write(*binary, data) {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(e) => {
                        // it stays with no channel, and not with one that lost a message
                        self.problem = format!("channel '{}': {e}", c.label);
                        c.ending = true;
                        c.out.clear();
                        break;
                    }
                }
                c.out.pop_front();
                changed = true;
            }
            if c.ending && c.out.is_empty() {
                self.rtc.direct_api().close_data_channel(id);
                c.open = false;
                c.closed = true;
                changed = true;
            }
        }
        changed
    }
    fn step(&mut self) {
        self.drain();
        while !self.closed && self.flush() {
            self.drain();
        }
    }
    fn open(&self) -> Done<()> {
        match (self.closed, self.problem.as_str()) {
            (false, _) => Ok(()),
            (_, "") => Err(CLOSED.into()),
            (_, why) => Err(format!("{CLOSED}: {why}")),
        }
    }
    /// The channels that were asked for before the two sides agreed.
    fn join(&mut self) {
        let new: Vec<i64> = self.channels.iter().filter(|(_, c)| c.id.is_none() && !c.closed).map(|(n, _)| *n).collect();
        if !self.agreed || new.is_empty() {
            return;
        }
        let mut api = self.rtc.sdp_api();
        for n in new {
            let c = self.channels.get_mut(&n).expect("the ones above");
            c.id = Some(api.add_channel_with_config(c.config.clone()));
        }
        // there is already a place for them, so nothing has to be offered
        let _ = api.apply();
    }
    fn all_sent(&mut self) -> bool {
        let State { rtc, channels, .. } = self;
        channels.values().all(|c| c.out.is_empty() && c.id.filter(|_| c.open).and_then(|id| rtc.channel(id).map(|mut c| c.buffered_amount())).unwrap_or(0) == 0)
    }
    /// Each task that waits looks again.
    fn wake(&mut self, only: impl Fn(Option<Instant>) -> bool) {
        for (waker, _) in self.waiting.extract_if(.., |w| only(w.1)) {
            waker.wake();
        }
    }
}

impl Peer {
    /// A change, by a task.
    fn change<T>(&self, f: impl FnOnce(&mut State) -> Done<T>) -> Done<T> {
        let mut s = locked(&self.state);
        let done = f(&mut s);
        s.step();
        s.wake(|_| true);
        drop(s);
        self.changed.notify_all();
        kick();
        done
    }
    /// Until `f` has something, or `ms` pass (0: no limit).
    fn wait<T>(&self, ms: i64, mut f: impl FnMut(&mut State) -> Option<T>) -> Option<T> {
        let until = (ms > 0).then(|| Instant::now() + Duration::from_millis(ms as u64));
        let mut s = locked(&self.state);
        loop {
            if let Some(found) = f(&mut s) {
                return Some(found);
            }
            if until.is_some_and(|t| Instant::now() >= t) {
                return None;
            }
            if let Some(waker) = unsafe { task::outside() } {
                s.waiting.push((waker, until));
                drop(s);
                if until.is_some() {
                    kick();
                }
                unsafe { task::wait_outside() };
                s = locked(&self.state);
            } else {
                let most = until.map_or(Duration::from_secs(3600), |t| t.saturating_duration_since(Instant::now()));
                s = self.changed.wait_timeout(s, most).unwrap_or_else(|e| e.into_inner()).0;
            }
        }
    }
    /// The time has come for `rtc`, or for who waits.
    fn tick(&self) {
        let now = Instant::now();
        let mut s = locked(&self.state);
        if s.lost_at.is_some_and(|t| now >= t) {
            s.end("the connection was lost");
            s.rtc.disconnect();
        }
        if s.rtc.is_alive() && now >= s.next {
            let _ = s.rtc.handle_input(Input::Timeout(now));
            s.step();
            s.wake(|_| true);
            self.changed.notify_all();
        }
        s.wake(|until| until.is_some_and(|t| now >= t));
    }
    fn receive(&self, which: usize, room: &mut [u8]) {
        let mut s = locked(&self.state);
        let mut news = false;
        // the others also have to be read
        for _ in 0..256 {
            let Some((at, socket)) = s.sockets.get(which) else { break };
            let (n, source) = match socket.recv_from(room) {
                Ok(got) => got,
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                // Windows says here that nobody was at an address
                Err(_) => continue,
            };
            let Ok(contents) = (&room[..n]).try_into() else { continue };
            let input = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: *at, contents });
            if s.rtc.is_alive() && s.rtc.accepts(&input) {
                let _ = s.rtc.handle_input(input);
                s.step();
                news = true;
            }
        }
        if news {
            s.wake(|_| true);
            self.changed.notify_all();
        }
    }
}

// ---- the thread ----

static PEERS: Mutex<BTreeMap<i64, Arc<Peer>>> = Mutex::new(BTreeMap::new());
static LAST: AtomicI64 = AtomicI64::new(0);
/// A packet to `BELL` ends the wait of the thread; there is one on the way.
static BELL: OnceLock<UdpSocket> = OnceLock::new();
static RUNG: AtomicBool = AtomicBool::new(false);

fn kick() {
    if let Some(bell) = BELL.get() {
        if !RUNG.swap(true, SeqCst) && bell.send(&[1]).is_err() {
            RUNG.store(false, SeqCst);
        }
    }
}

fn start_thread() -> Done<()> {
    static STARTED: Mutex<bool> = Mutex::new(false);
    let mut started = locked(&STARTED);
    if *started {
        return Ok(());
    }
    let fail = |e: std::io::Error| format!("webrtc: {}", reason(&e));
    let bell = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).map_err(fail)?;
    // to itself, and so nobody else can ring it
    bell.connect(bell.local_addr().map_err(fail)?).map_err(fail)?;
    bell.set_nonblocking(true).map_err(fail)?;
    let _ = BELL.set(bell);
    std::thread::Builder::new().name("fogu webrtc".into()).spawn(run).map_err(fail)?;
    *started = true;
    Ok(())
}

fn run() {
    let bell = BELL.get().expect("before the thread");
    let mut room = vec![0; 65536];
    loop {
        RUNG.store(false, SeqCst);
        let peers: Vec<Arc<Peer>> = locked(&PEERS).values().cloned().collect();
        let mut items = vec![Poll { handle: handle(bell), writing: false, ready: false }];
        let mut places = vec![];
        let mut next: Option<Instant> = None;
        for (i, p) in peers.iter().enumerate() {
            let s = locked(&p.state);
            let times = [s.rtc.is_alive().then_some(s.next), s.lost_at].into_iter().chain(s.waiting.iter().map(|w| w.1));
            next = times.flatten().chain(next).min();
            for (k, (_, socket)) in s.sockets.iter().enumerate() {
                items.push(Poll { handle: handle(socket), writing: false, ready: false });
                places.push((i, k));
            }
        }
        poll(&mut items, next.map(|t| t.saturating_duration_since(Instant::now())));
        if items[0].ready {
            while bell.recv(&mut room).is_ok() {}
        }
        for (item, (i, k)) in items[1..].iter().zip(&places) {
            if item.ready {
                peers[*i].receive(*k, &mut room);
            }
        }
        for p in &peers {
            p.tick();
        }
    }
}

// ---- where a peer is ----

/// The address that goes to the others (nothing is sent), and the one of this machine, for two peers that are here.
fn addresses() -> Vec<IpAddr> {
    let own = || {
        let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        s.connect(("192.0.2.1", 9)).ok()?;
        s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
    };
    own().into_iter().chain([Ipv4Addr::LOCALHOST.into()]).collect()
}

/// The address that a server of STUN sees (RFC 8489).
fn seen_from(socket: &UdpSocket, server: &str) -> Option<SocketAddr> {
    let v4 = socket.local_addr().ok()?.is_ipv4();
    let name = server.strip_prefix("stun:").unwrap_or(server);
    let to = if name.contains(':') { name.to_socket_addrs() } else { (name, 3478).to_socket_addrs() }.ok()?.find(|a| a.is_ipv4() == v4)?;
    let mut ask = vec![0, 1, 0, 0, 0x21, 0x12, 0xA4, 0x42];
    let mut id = [0; 12];
    getrandom::fill(&mut id).ok()?;
    ask.extend(id);
    let mut room = [0; 1500];
    for _ in 0..3 {
        socket.send_to(&ask, to).ok()?;
        let until = Instant::now() + Duration::from_millis(500);
        while let Some(left) = until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
            socket.set_read_timeout(Some(left)).ok()?;
            match socket.recv_from(&mut room) {
                Ok((n, from)) if from == to => {
                    if let Some(a) = answer(&room[..n], &id) {
                        return Some(a);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// The address in the answer of STUN to `id`.
fn answer(b: &[u8], id: &[u8; 12]) -> Option<SocketAddr> {
    if b.get(..2)? != [1, 1] || b.get(8..20)? != id {
        return None;
    }
    let mut b = &b[20..];
    let mut plain = None;
    while b.len() >= 4 {
        let (kind, size) = (u16::from_be_bytes([b[0], b[1]]), u16::from_be_bytes([b[2], b[3]]) as usize);
        let v = b.get(4..4 + size)?;
        // only IPv4
        if size == 8 && v[1] == 1 {
            let hidden = |n: usize, by: [u8; 4]| v[n] ^ if kind == 0x20 { by[(n - 4) % 4] } else { 0 };
            let by = [0x21, 0x12, 0xA4, 0x42];
            let port = u16::from_be_bytes([v[2], v[3]]) ^ if kind == 0x20 { 0x2112 } else { 0 };
            let at = SocketAddr::from(([hidden(4, by), hidden(5, by), hidden(6, by), hidden(7, by)], port));
            match kind {
                0x20 => return Some(at),
                1 => plain = Some(at),
                _ => {}
            }
        }
        b = b.get(4 + size.next_multiple_of(4)..).unwrap_or(&[]);
    }
    plain
}

fn new_peer(hosts: &str, servers: &str, port: u16, patience: i64) -> Done<Peer> {
    let mut all = vec![];
    for h in hosts.lines() {
        all.push(h.parse::<IpAddr>().map_err(|_| format!("webrtc: '{h}' is not an IP address"))?);
    }
    if let Some(s) = servers.lines().find(|s| !s.starts_with("stun:")) {
        return Err(format!("webrtc: '{s}' is not a server of STUN, such as \"stun:stun.example.com:3478\" (there is no TURN)"));
    }
    if all.is_empty() {
        all = addresses();
    }
    let builder = Rtc::builder().set_crypto_provider(Arc::new(provider()));
    let mut rtc = builder.clear_codecs().set_sctp_max_buffered_amount(SENDING).set_sctp_max_message_size(LARGEST as u32).build(Instant::now());
    let mut sockets = vec![];
    let mut local = vec![];
    for ip in all {
        let fail = |e: std::io::Error| format!("webrtc: {ip}: {}", reason(&e));
        let socket = UdpSocket::bind((ip, port)).map_err(fail)?;
        let at = socket.local_addr().map_err(fail)?;
        let public = servers.lines().filter(|_| !ip.is_loopback()).find_map(|s| seen_from(&socket, s)).filter(|p| *p != at);
        let found = [Candidate::host(at, "udp").ok(), public.and_then(|p| Candidate::server_reflexive(p, at, "udp").ok())];
        for c in found.into_iter().flatten() {
            local.extend(rtc.add_local_candidate(c).map(|c| c.to_sdp_string()));
        }
        socket.set_nonblocking(true).map_err(fail)?;
        sockets.push((at, socket));
    }
    let state = State {
        rtc,
        sockets,
        pending: None,
        agreed: false,
        name: "new",
        closed: false,
        channels: BTreeMap::new(),
        last: 0,
        incoming: VecDeque::new(),
        local,
        problem: String::new(),
        unread: 0,
        next: Instant::now(),
        lost_at: None,
        patience: Duration::from_millis(patience.max(0) as u64),
        waiting: vec![],
    };
    Ok(Peer { state: Mutex::new(state), changed: Condvar::new() })
}

fn find(id: i64) -> Done<Arc<Peer>> {
    locked(&PEERS).get(&id).cloned().ok_or_else(|| CLOSED.into())
}

/// Without what `str0m` does not take: the browsers hide their addresses behind names that end in `.local`, and are
/// found when they knock.
fn known(sdp: &str) -> String {
    let good = |l: &&str| !l.starts_with("a=candidate:") || l.split_whitespace().nth(4).is_some_and(|a| a.parse::<IpAddr>().is_ok());
    sdp.lines().map(str::trim_end).filter(good).flat_map(|l| [l, "\r\n"]).collect()
}

// ---- what the module calls ----

#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_text() -> Str {
    TEXT.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_data() -> i64 {
    data::new(&TEXT.get().0)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_problem() -> Str {
    PROBLEM.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_code() -> Str {
    CODE.get().pointer()
}
/// The side of the browser.
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_client() -> i64 {
    say(include_str!("webrtc_client.js"))
}

/// Its number. `hosts` and `servers` have one in each line.
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_open(hosts: Str, servers: Str, port: i64, patience: i64) -> i64 {
    let (hosts, servers) = (text(hosts), text(servers));
    tell((|| {
        let port = u16::try_from(port).map_err(|_| "webrtc: a port goes from 0 to 65535")?;
        start_thread()?;
        // the servers have names, and take time to answer
        let peer = NAMES.call(Effect::Reads, move || new_peer(&hosts, &servers, port, patience))?;
        let id = LAST.fetch_add(1, SeqCst) + 1;
        locked(&PEERS).insert(id, Arc::new(peer));
        kick();
        Ok(id)
    })())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_close(id: i64) {
    let Ok(peer) = find(id) else { return };
    peer.wait(GOODBYE.as_millis() as i64, |s| (s.closed || s.name != "connected" || s.all_sent()).then_some(()));
    let _ = peer.change(|s| {
        if !s.closed {
            let _ = s.rtc.close();
            // the goodbye goes now
            s.drain();
            s.end("");
        }
        Ok(())
    });
    locked(&PEERS).remove(&id);
    kick();
}
/// 0: `new`, `connecting`, `connected`, `disconnected` or `closed` is in the text.
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_state(id: i64) -> i64 {
    say(find(id).map_or("closed", |p| locked(&p.state).name))
}
/// Why it ended, or nothing.
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_why(id: i64) -> i64 {
    say(find(id).map_or(String::new(), |p| locked(&p.state).problem.clone()))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_candidates(id: i64) -> i64 {
    say(find(id).map_or(String::new(), |p| locked(&p.state).local.join("\n")))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_channel(id: i64, label: Str, protocol: Str, ordered: i64, retransmits: i64, lifetime: i64) -> i64 {
    let (label, protocol) = (text(label), text(protocol));
    let few = |n: i64| u16::try_from(n).map_err(|_| "webrtc: `retransmits` and `lifetime` go from 0 to 65535".to_string());
    tell((|| {
        let reliability = match (retransmits, lifetime) {
            (-1, -1) => Reliability::Reliable,
            (n, -1) => Reliability::MaxRetransmits { retransmits: few(n)? },
            (-1, ms) => Reliability::MaxPacketLifetime { lifetime: few(ms)? },
            _ => return Err("webrtc: a channel has `retransmits` or `lifetime`, and not both".into()),
        };
        let config = ChannelConfig { label: label.clone(), ordered: ordered != 0, reliability, negotiated: None, protocol };
        find(id)?.change(|s| {
            s.open()?;
            if s.channels.len() >= CHANNELS {
                return Err(format!("webrtc: a peer has at most {CHANNELS} channels"));
            }
            s.last += 1;
            s.channels.insert(s.last, open_channel(label, config));
            s.join();
            Ok(s.last)
        })
    })())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_offer(id: i64) -> i64 {
    tell(find(id).and_then(|p| {
        p.change(|s| {
            s.open()?;
            if s.agreed || s.pending.is_some() {
                return Err("webrtc: this peer already made or took an offer".into());
            }
            if s.channels.is_empty() {
                return Err("webrtc: an offer has one channel or more: `channel` comes before `offer`".into());
            }
            let mut api = s.rtc.sdp_api();
            for c in s.channels.values_mut() {
                c.id = Some(api.add_channel_with_config(c.config.clone()));
            }
            let (offer, pending) = api.apply().ok_or("webrtc: there is nothing to offer")?;
            s.pending = Some(pending);
            s.become_("connecting");
            Ok(say(offer.to_sdp_string()))
        })
    }))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_answer(id: i64, offer: Str) -> i64 {
    let offer = known(&text(offer));
    tell(find(id).and_then(|p| {
        p.change(|s| {
            s.open()?;
            if s.agreed || s.pending.is_some() {
                return Err("webrtc: this peer already made or took an offer".into());
            }
            let offer = SdpOffer::from_sdp_string(&offer).map_err(|e| format!("webrtc: this is not an offer: {e}"))?;
            let answer = s.rtc.sdp_api().accept_offer(offer).map_err(|e| format!("webrtc: this offer cannot be taken: {e}"))?;
            s.agreed = true;
            s.become_("connecting");
            s.join();
            Ok(say(answer.to_sdp_string()))
        })
    }))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_take(id: i64, answer: Str) -> i64 {
    let answer = known(&text(answer));
    tell(find(id).and_then(|p| {
        p.change(|s| {
            s.open()?;
            let answer = SdpAnswer::from_sdp_string(&answer).map_err(|e| format!("webrtc: this is not an answer: {e}"))?;
            let pending = s.pending.take().ok_or("webrtc: this peer has no offer that waits for an answer")?;
            s.rtc.sdp_api().accept_answer(pending, answer).map_err(|e| format!("webrtc: this answer cannot be taken: {e}"))?;
            s.agreed = true;
            s.join();
            Ok(0)
        })
    }))
}
/// Another address of the other side: 1, or 0 if it is not one that can be used.
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_candidate(id: i64, candidate: Str) -> i64 {
    let given = text(candidate);
    let given = given.trim().trim_start_matches("a=");
    tell(find(id).and_then(|p| {
        if !given.split_whitespace().nth(4).is_some_and(|a| a.parse::<IpAddr>().is_ok()) {
            return Ok(0);
        }
        let c = Candidate::from_sdp_string(given).map_err(|e| format!("webrtc: this is not a candidate: {e}"))?;
        p.change(|s| {
            s.open()?;
            s.rtc.add_remote_candidate(c);
            Ok(1)
        })
    }))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_wait(id: i64, ms: i64) -> i64 {
    tell(find(id).and_then(|p| {
        let ready = |s: &mut State| match s.open() {
            Err(why) => Some(Err(why)),
            Ok(()) => (s.name == "connected").then_some(Ok(1)),
        };
        p.wait(ms, ready).unwrap_or_else(|| Err(LATE.into()))
    }))
}
/// The number of a channel that the other side opened, with its label in the text; 0 if the peer ended.
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_accept(id: i64, ms: i64) -> i64 {
    let Ok(p) = find(id) else { return 0 };
    let found = p.wait(ms, |s| match s.incoming.pop_front() {
        Some(n) => Some((n, s.channels.get(&n).map_or(String::new(), |c| c.label.clone()))),
        None => s.closed.then_some((0, String::new())),
    });
    tell(found.ok_or_else(|| LATE.into()).map(|(n, label)| {
        say(label);
        n
    }))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_ready(id: i64, channel: i64, ms: i64) -> i64 {
    tell(find(id).and_then(|p| {
        let ready = |s: &mut State| match (s.open(), s.channels.get(&channel)) {
            (Err(why), _) => Some(Err(why)),
            (_, None) => Some(Err(ended())),
            (_, Some(c)) if c.closed || c.ending => Some(Err(ended())),
            (_, Some(c)) => c.open.then_some(Ok(1)),
        };
        p.wait(ms, ready).unwrap_or_else(|| Err(LATE.into()))
    }))
}

fn ended() -> String {
    "webrtc: the channel is closed".into()
}

/// While too much waits to go, so does who sends.
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_send(id: i64, channel: i64, data: i64, binary: i64, ms: i64) -> i64 {
    let data = view(data).to_vec();
    tell((|| {
        if data.len() > LARGEST {
            return Err(format!("webrtc: a message has at most {LARGEST} bytes, and this one has {}", data.len()));
        }
        // `str0m` says that it sent one, and nothing goes
        if data.is_empty() {
            return Err("webrtc: a message cannot be empty".into());
        }
        let p = find(id)?;
        let room = |s: &mut State| match s.channels.get(&channel) {
            _ if s.closed => Some(s.open()),
            Some(c) if !c.closed && !c.ending => {
                let waits: usize = c.out.iter().map(|m| m.1.len() + 64).sum();
                (waits == 0 || waits + data.len() <= SENDING).then_some(Ok(()))
            }
            _ => Some(Err(ended())),
        };
        p.wait(ms, room).unwrap_or_else(|| Err(LATE.into()))?;
        p.change(|s| {
            s.open()?;
            let c = s.channels.get_mut(&channel).filter(|c| !c.closed && !c.ending).ok_or_else(ended)?;
            c.out.push_back((binary != 0, data));
            Ok(1)
        })
    })())
}
/// 1 if it is text, 2 if it is bytes, and 0 when there will be no more.
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_next(id: i64, channel: i64, ms: i64) -> i64 {
    let Ok(p) = find(id) else { return 0 };
    let next = |s: &mut State| {
        let closed = s.closed;
        let Some(c) = s.channels.get_mut(&channel) else { return Some(None) };
        if let Some(m) = c.received.pop_front() {
            s.unread -= m.1.len() + 64;
            return Some(Some(m));
        }
        if !closed && !c.closed && !c.ending {
            return None;
        }
        // all of it was read: nobody needs it, once its last messages have gone
        if c.closed {
            s.channels.remove(&channel);
        }
        Some(None)
    };
    match p.wait(ms, next) {
        None => tell(Err(LATE.into())),
        Some(None) => 0,
        Some(Some((binary, data))) => {
            say(data);
            1 + i64::from(binary)
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_is_open(id: i64, channel: i64) -> i64 {
    find(id).map_or(0, |p| i64::from(locked(&p.state).channels.get(&channel).is_some_and(|c| c.open && !c.ending)))
}
/// What was sent before still goes.
#[no_mangle]
pub unsafe extern "C" fn fogu_webrtc_end(id: i64, channel: i64) {
    let _ = find(id).and_then(|p| {
        p.change(|s| {
            if let Some(c) = s.channels.get_mut(&channel) {
                c.ending = true;
                let unread: usize = c.received.drain(..).map(|m| m.1.len() + 64).sum();
                s.unread -= unread;
                if c.id.is_none() {
                    c.closed = true;
                }
            }
            Ok(())
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Peer, Peer) {
        start_thread().unwrap();
        (new_peer("127.0.0.1", "", 0, 5000).unwrap(), new_peer("127.0.0.1", "", 0, 5000).unwrap())
    }

    #[test]
    fn the_answer_of_stun() {
        let id = *b"abcdefghijkl";
        let mut b = vec![1, 1, 0, 24, 0x21, 0x12, 0xA4, 0x42];
        b.extend(id);
        // a name of 3 bytes, with one more to fill, before the address
        b.extend([0x80, 0x22, 0, 3, b'a', b'b', b'c', 0, 0, 0x20, 0, 8, 0, 1, 0x21 ^ 0x1F, 0x12 ^ 0x90, 0x21 ^ 203, 0x12, 0xA4 ^ 113, 0x42 ^ 7]);
        assert_eq!(answer(&b, &id), Some("203.0.113.7:8080".parse().unwrap()));
        assert_eq!(answer(&b, b"abcdefghijkm"), None);
        for n in 0..b.len() {
            answer(&b[..n], &id);
        }
    }

    #[test]
    fn hidden_addresses_go_out() {
        let sdp = "v=0\r\na=candidate:1 1 udp 1 ab-cd.local 5 typ host\r\na=candidate:1 1 udp 1 10.0.0.1 5 typ host\r\n";
        assert_eq!(known(sdp), "v=0\r\na=candidate:1 1 udp 1 10.0.0.1 5 typ host\r\n");
    }

    #[test]
    fn what_is_not_an_address() {
        assert!(new_peer("nowhere", "", 0, 0).is_err());
        assert!(new_peer("", "turn:example.com", 0, 0).is_err());
        let (a, _) = pair();
        assert!(locked(&a.state).open().is_ok());
    }
}
