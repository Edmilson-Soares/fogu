//! HTTP/2 (RFC 9113) over a connection of `fogu:net`: its frames, its streams and how much each side may send.
//! There is no task of its own: whoever waits for something reads for everyone, and the others wait for it.
//! What a task writes goes to the frames that wait to leave, and one of the tasks writes them.

use super::hpack::{self, Decoder, Header};
use super::{http, net};
use crate::runtime::bytes::view;
use crate::runtime::task::{add_timer, remove_timer, schedule, wake, Op, Timer};
use crate::runtime::text::{bytes, Str};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const DATA: u8 = 0;
const HEADERS: u8 = 1;
const PRIORITY: u8 = 2;
const RESET: u8 = 3;
const SETTINGS: u8 = 4;
const PUSH: u8 = 5;
const PING: u8 = 6;
const GO_AWAY: u8 = 7;
const WINDOW_UPDATE: u8 = 8;
const CONTINUATION: u8 = 9;

const END_STREAM: u8 = 1;
const ACK: u8 = 1;
const END_HEADERS: u8 = 4;
const PADDED: u8 = 8;
const PRIORITIZED: u8 = 0x20;

pub(super) const NO_ERROR: u32 = 0;
const PROTOCOL_ERROR: u32 = 1;
const FLOW_ERROR: u32 = 3;
const STREAM_CLOSED: u32 = 5;
const SIZE_ERROR: u32 = 6;
pub(super) const REFUSED: u32 = 7;
pub(super) const CANCEL: u32 = 8;
const COMPRESSION_ERROR: u32 = 9;
const CALM: u32 = 11;

const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
/// Of a frame that arrives: what everybody starts with, which we never change.
const LONGEST_FRAME: usize = 16384;
/// What the other side may send before it is told that it can go on: in each stream, and in all of them.
const ROOM: i64 = 1 << 20;
const ALL_ROOM: i64 = 8 << 20;
const FIRST_ROOM: i64 = 65535;
/// Streams at the same time. One that the other side gives up still counts while its answer is being made.
const MOST_STREAMS: usize = 100;
const LONGEST_HEADERS: usize = 64 * 1024;
const MOST_HEADERS: usize = 100;
/// Frames that wait to leave: with more, bodies wait, and nothing else is read.
const MOST_OUT: usize = 256 * 1024;
/// Of a body that is written in parts: with more, who writes waits.
const MOST_AHEAD: usize = 1 << 20;

/// The whole connection fails.
struct Broken(u32, &'static str);
type Read = Result<(), Broken>;

fn broken<T>(why: &'static str) -> Result<T, Broken> {
    Err(Broken(PROTOCOL_ERROR, why))
}

#[derive(Default)]
enum End {
    #[default]
    Open,
    Body,
    Trailers(Vec<Header>),
}

/// Why a stream ended before its time.
#[derive(Clone, Debug)]
pub(super) struct Reset {
    pub code: u32,
    pub why: String,
}

#[derive(Default)]
pub(super) struct Stream {
    pub headers: Vec<Header>,
    pub trailers: Vec<Header>,
    /// What came of the body; the first `read` bytes were taken.
    pub body: Vec<u8>,
    read: usize,
    /// The headers are there: of an answer, those that are not of 1xx.
    pub headed: bool,
    /// The other side will not send more.
    pub ended: bool,
    pub reset: Option<Reset>,
    /// What a server answers to a request that it cannot take.
    refusal: Option<(i64, String)>,
    length: Option<u64>,
    received: u64,
    /// The answer to a HEAD says a length, and has no body.
    head: bool,
    /// How much the other side may still send, and how much we may.
    room: i64,
    window: i64,
    out: Vec<u8>,
    sent: usize,
    end: End,
    /// We will not send more.
    finished: bool,
    /// Nobody here will use it again.
    done: bool,
    since: Option<Instant>,
}

struct State {
    server: bool,
    /// A request is given with its headers, and its body comes after.
    early: bool,
    /// Of a body, or of what nobody has read of one.
    most: usize,
    streams: BTreeMap<u32, Stream>,
    ready: VecDeque<u32>,
    /// The last one that the other side opened, and the next one of ours.
    last: u32,
    next: u32,
    room: i64,
    window: i64,
    first_window: i64,
    longest: usize,
    most_streams: usize,
    decoder: Decoder,
    /// Headers that go on in the next frame: whose they are, and the flags.
    block: Option<(u32, u8, Vec<u8>)>,
    input: Vec<u8>,
    prefaced: bool,
    settled: bool,
    out: Vec<u8>,
    encoded: bool,
    writing: bool,
    reading: bool,
    /// The `Op` of each task that waits.
    waiting: Vec<usize>,
    dead: Option<String>,
    /// The other side ended it in order.
    over: bool,
    /// We said that no more streams will be served; or the other side did.
    leaving: bool,
    left: bool,
}

pub(super) struct Session {
    id: i64,
    state: Mutex<State>,
}

fn put_frame(out: &mut Vec<u8>, kind: u8, flags: u8, stream: u32, payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes()[1..]);
    out.extend_from_slice(&[kind, flags]);
    out.extend_from_slice(&stream.to_be_bytes());
    out.extend_from_slice(payload);
}

fn number(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0, |n, c| n << 8 | u32::from(*c))
}

/// Without the padding, and without the priority.
fn unpadded(flags: u8, mut b: &[u8]) -> Result<&[u8], Broken> {
    let mut padding = 0;
    if flags & PADDED != 0 {
        let (&n, rest) = b.split_first().ok_or(Broken(SIZE_ERROR, "a frame is too short"))?;
        (padding, b) = (n as usize, rest);
    }
    if flags & PRIORITIZED != 0 {
        b = b.get(5..).ok_or(Broken(SIZE_ERROR, "a frame is too short"))?;
    }
    if padding > b.len() {
        return broken("the padding is longer than the frame");
    }
    Ok(&b[..b.len() - padding])
}

/// The headers that begin with `:`, which come first, and only once each.
fn apart(all: Vec<Header>, names: &[&str]) -> Option<(Vec<Option<Vec<u8>>>, Vec<Header>)> {
    let mut own = vec![None; names.len()];
    let mut others = Vec::new();
    for (name, value) in all {
        if !http::is_value(&value) {
            return None;
        }
        if name.starts_with(b":") {
            let i = names.iter().position(|n| n.as_bytes() == name)?;
            if !others.is_empty() || own[i].replace(value).is_some() {
                return None;
            }
            continue;
        }
        let of_connection = [&b"connection"[..], b"keep-alive", b"proxy-connection", b"transfer-encoding", b"upgrade"];
        let lower = !name.iter().any(u8::is_ascii_uppercase);
        if !lower || !http::is_token(&name) || of_connection.contains(&&name[..]) || (name == b"te" && value != b"trailers") {
            return None;
        }
        others.push((name, http::trim(&value).to_vec()));
    }
    (others.len() <= MOST_HEADERS).then_some((own, others))
}

/// The one length that the headers say. `Err`: it is not valid.
fn length_of(headers: &[Header]) -> Result<Option<u64>, ()> {
    let mut all = headers.iter().filter(|h| h.0 == b"content-length").map(|h| http::number(&h.1));
    match (all.next(), all.next()) {
        (None, _) => Ok(None),
        (Some(Some(n)), None) => Ok(Some(n)),
        _ => Err(()),
    }
}

impl State {
    fn new(server: bool, early: bool, most: usize) -> State {
        let mut st = State {
            server,
            early,
            most,
            streams: BTreeMap::new(),
            ready: VecDeque::new(),
            last: 0,
            next: if server { 2 } else { 1 },
            room: ALL_ROOM,
            window: FIRST_ROOM,
            first_window: FIRST_ROOM,
            longest: LONGEST_FRAME,
            most_streams: MOST_STREAMS,
            decoder: Decoder::new(),
            block: None,
            input: Vec::new(),
            prefaced: !server,
            settled: false,
            out: Vec::new(),
            encoded: false,
            writing: false,
            reading: false,
            waiting: Vec::new(),
            dead: None,
            over: false,
            leaving: false,
            left: false,
        };
        if !server {
            st.out.extend_from_slice(PREFACE);
        }
        // no pushes, how many streams, the room of each one, and the longest headers
        let mut all = vec![(3u16, MOST_STREAMS as u32), (4, ROOM as u32), (6, LONGEST_HEADERS as u32)];
        if !server {
            all[0] = (2, 0);
        }
        let payload: Vec<u8> = all.iter().flat_map(|(k, v)| [&k.to_be_bytes()[..], &v.to_be_bytes()].concat()).collect();
        put_frame(&mut st.out, SETTINGS, 0, 0, &payload);
        put_frame(&mut st.out, WINDOW_UPDATE, 0, 0, &((ALL_ROOM - FIRST_ROOM) as u32).to_be_bytes());
        st
    }

    fn put_reset(&mut self, id: u32, code: u32) {
        put_frame(&mut self.out, RESET, 0, id, &code.to_be_bytes());
    }

    /// Ends a stream, and tells the other side.
    fn give_up(&mut self, id: u32, code: u32, why: &str) {
        let Some(s) = self.streams.get_mut(&id) else { return };
        if s.reset.is_none() && !(s.finished && s.ended) {
            put_frame(&mut self.out, RESET, 0, id, &code.to_be_bytes());
        }
        s.reset.get_or_insert_with(|| Reset { code, why: why.into() });
        self.tidy(id);
    }

    /// Takes away a stream that nobody will use, when it has nothing more to send. One that a server has not
    /// given to anyone is of nobody.
    fn tidy(&mut self, id: u32) {
        let Some(s) = self.streams.get(&id) else { return };
        let given = !self.server || s.done || s.since.is_none();
        let over = s.finished || s.reset.is_some();
        if over && (s.done || !given) {
            // the rest of a request that was already answered
            if s.reset.is_none() && !s.ended {
                self.put_reset(id, if self.server { NO_ERROR } else { CANCEL });
            }
            self.streams.remove(&id);
            self.ready.retain(|r| *r != id);
            self.refill();
        }
    }

    /// The bytes that nobody holds any more can come again, in the whole connection.
    fn refill(&mut self) {
        let held: usize = self.streams.values().map(|s| s.body.len()).sum();
        let want = ALL_ROOM.max(2 * self.most as i64).min(1 << 30) - held as i64 - self.room;
        if want >= ALL_ROOM / 2 {
            self.room += want;
            put_frame(&mut self.out, WINDOW_UPDATE, 0, 0, &(want as u32).to_be_bytes());
        }
    }

    /// The same for a stream: what is held of it is never much more than `most`.
    fn refill_stream(&mut self, id: u32) {
        let most = self.most as i64;
        let Some(s) = self.streams.get_mut(&id) else { return };
        if s.ended || s.reset.is_some() {
            return;
        }
        let free = ROOM.min(most + 1 + FIRST_ROOM - s.body.len() as i64);
        if free - s.room >= ROOM / 4 {
            let more = free - s.room;
            s.room = free;
            put_frame(&mut self.out, WINDOW_UPDATE, 0, id, &(more as u32).to_be_bytes());
        }
    }

    /// Every whole frame that arrived.
    fn read(&mut self) -> Read {
        if !self.prefaced {
            let n = self.input.len().min(PREFACE.len());
            if self.input[..n] != PREFACE[..n] {
                return broken("the connection does not start as HTTP/2");
            }
            if n < PREFACE.len() {
                return Ok(());
            }
            self.input.drain(..n);
            self.prefaced = true;
        }
        let input = std::mem::take(&mut self.input);
        let mut rest = &input[..];
        while rest.len() >= 9 {
            let n = number(&rest[..3]) as usize;
            if n > LONGEST_FRAME {
                return Err(Broken(SIZE_ERROR, "a frame is too long"));
            }
            if rest.len() < 9 + n {
                break;
            }
            let (kind, flags, id) = (rest[3], rest[4], number(&rest[5..9]) & 0x7FFF_FFFF);
            self.frame(kind, flags, id, &rest[9..9 + n])?;
            rest = &rest[9 + n..];
        }
        self.input = rest.to_vec();
        Ok(())
    }

    fn frame(&mut self, kind: u8, flags: u8, id: u32, b: &[u8]) -> Read {
        if !self.settled && (kind != SETTINGS || flags & ACK != 0) {
            return broken("the first frame is not SETTINGS");
        }
        if self.block.is_some() && (kind != CONTINUATION || self.block.as_ref().is_some_and(|k| k.0 != id)) {
            return broken("the headers of a stream were interrupted");
        }
        let of_stream = matches!(kind, DATA | HEADERS | PRIORITY | RESET | PUSH | CONTINUATION);
        let of_all = matches!(kind, SETTINGS | PING | GO_AWAY);
        if (of_stream && id == 0) || (of_all && id != 0) {
            return broken("a frame has the wrong stream");
        }
        let exact = |n: usize| if b.len() == n { Ok(()) } else { Err(Broken(SIZE_ERROR, "a frame has another size")) };
        match kind {
            DATA => self.data(id, flags, b),
            HEADERS => {
                let part = unpadded(flags, b)?;
                if flags & PRIORITIZED != 0 && number(&b[usize::from(flags & PADDED != 0)..]) & 0x7FFF_FFFF == id {
                    return broken("a stream depends on itself");
                }
                self.block = Some((id, flags, part.to_vec()));
                self.block_ends(flags)
            }
            CONTINUATION => {
                let Some(block) = &mut self.block else { return broken("there are no headers to go on") };
                // empty ones could come for ever
                block.2.extend_from_slice(b);
                if block.2.len() > LONGEST_HEADERS || b.is_empty() {
                    return Err(Broken(CALM, "the headers are too long"));
                }
                self.block_ends(flags)
            }
            PRIORITY => exact(5),
            RESET => {
                exact(4)?;
                if self.is_idle(id) {
                    return broken("a stream ended before it began");
                }
                if let Some(s) = self.streams.get_mut(&id) {
                    // the rest of what we send is not wanted, and what it answered is whole
                    if s.ended && number(b) == NO_ERROR {
                        s.finished = true;
                    } else {
                        s.reset.get_or_insert(Reset { code: number(b), why: "the other side ended the stream".into() });
                    }
                    self.tidy(id);
                }
                Ok(())
            }
            SETTINGS => {
                if flags & ACK != 0 {
                    return exact(0);
                }
                if b.len() % 6 != 0 {
                    return exact(b.len() + 1);
                }
                self.settled = true;
                for one in b.chunks_exact(6) {
                    self.setting(number(&one[..2]), number(&one[2..]))?;
                }
                put_frame(&mut self.out, SETTINGS, ACK, 0, &[]);
                Ok(())
            }
            PUSH => broken("nobody asked for a push"),
            PING => {
                exact(8)?;
                if flags & ACK == 0 {
                    put_frame(&mut self.out, PING, ACK, 0, b);
                }
                Ok(())
            }
            GO_AWAY => {
                if b.len() < 8 {
                    return exact(8);
                }
                self.left = true;
                let last = number(b) & 0x7FFF_FFFF;
                if !self.server {
                    for (_, s) in self.streams.range_mut(last.saturating_add(1)..) {
                        s.reset.get_or_insert(Reset { code: REFUSED, why: "the server is closing".into() });
                    }
                }
                Ok(())
            }
            WINDOW_UPDATE => {
                exact(4)?;
                let more = i64::from(number(b) & 0x7FFF_FFFF);
                if id == 0 {
                    self.window += more;
                    if more == 0 || self.window > i64::from(i32::MAX) {
                        return Err(Broken(if more == 0 { PROTOCOL_ERROR } else { FLOW_ERROR }, "the window is not valid"));
                    }
                    return Ok(());
                }
                if self.is_idle(id) {
                    return broken("a window is of a stream that did not begin");
                }
                if let Some(s) = self.streams.get_mut(&id) {
                    s.window += more;
                    if more == 0 || s.window > i64::from(i32::MAX) {
                        self.give_up(id, if more == 0 { PROTOCOL_ERROR } else { FLOW_ERROR }, "the window is not valid");
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn is_idle(&self, id: u32) -> bool {
        let of_other = (id % 2 == 1) == self.server;
        if of_other { id > self.last } else { id >= self.next }
    }

    fn setting(&mut self, name: u32, value: u32) -> Read {
        match name {
            2 if value > 1 => broken("a setting is not valid"),
            3 => {
                self.most_streams = value as usize;
                Ok(())
            }
            4 => {
                let value = i64::from(value);
                let change = value - self.first_window;
                self.first_window = value;
                let fits = |n: i64| n <= i64::from(i32::MAX);
                self.streams.values_mut().for_each(|s| s.window += change);
                if fits(value) && self.streams.values().all(|s| fits(s.window)) { Ok(()) } else { Err(Broken(FLOW_ERROR, "a setting is not valid")) }
            }
            5 if !(16384..=0xFF_FFFF).contains(&value) => broken("a setting is not valid"),
            5 => {
                self.longest = value as usize;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn data(&mut self, id: u32, flags: u8, b: &[u8]) -> Read {
        if self.is_idle(id) {
            return broken("a body is of a stream that did not begin");
        }
        let all = b.len() as i64;
        self.room -= all;
        if self.room < 0 {
            return Err(Broken(FLOW_ERROR, "more arrived than the window allows"));
        }
        let part = unpadded(flags & PADDED, b)?;
        let ends = flags & END_STREAM != 0;
        let most = self.most;
        let whole = self.server && !self.early;
        let Some(s) = self.streams.get_mut(&id).filter(|s| s.reset.is_none()) else {
            // what was on the way when the stream ended
            self.refill();
            return Ok(());
        };
        if s.ended || !s.headed {
            self.give_up(id, STREAM_CLOSED, "a body came where it cannot");
            return Ok(());
        }
        s.room -= all;
        if s.room < 0 {
            self.give_up(id, FLOW_ERROR, "more arrived than the window allows");
            return Ok(());
        }
        s.received += part.len() as u64;
        if s.refusal.is_none() {
            s.body.extend_from_slice(part);
        }
        // to a client it is an error, and a server answers it
        if s.body.len() > most && (whole || !self.early) {
            s.body = Vec::new();
            let why = format!("the body has more than {most} bytes");
            if whole {
                s.refusal = Some((413, why));
                self.ready.push_back(id);
            } else {
                self.give_up(id, CANCEL, &why);
                return Ok(());
            }
        }
        if ends {
            self.ends(id);
        }
        self.refill_stream(id);
        self.refill();
        Ok(())
    }

    /// The other side sent everything.
    fn ends(&mut self, id: u32) {
        let Some(s) = self.streams.get_mut(&id) else { return };
        s.ended = true;
        let without = s.head || (s.received == 0 && s.headers.first().is_some_and(|h| h.0 == b":status" && (h.1 == b"204" || h.1 == b"304")));
        if s.length.is_some_and(|n| n != s.received) && !without && s.refusal.is_none() {
            return self.give_up(id, PROTOCOL_ERROR, "the body has another length");
        }
        if self.server && !self.early && s.refusal.is_none() {
            self.ready.push_back(id);
        }
        self.tidy(id);
    }

    fn block_ends(&mut self, flags: u8) -> Read {
        if flags & END_HEADERS == 0 {
            return Ok(());
        }
        let Some((id, first, block)) = self.block.take() else { return Ok(()) };
        // also those that nobody will use: the table goes on with them
        let headers = self.decoder.decode(&block, LONGEST_HEADERS).map_err(|why| Broken(COMPRESSION_ERROR, why))?;
        let ends = first & END_STREAM != 0;
        if let Some(s) = self.streams.get(&id) {
            return if s.headed { self.trailers(id, headers, ends) } else { self.answered(id, headers, ends) };
        }
        if !self.server {
            return if self.is_idle(id) || id % 2 == 0 { broken("an answer is of a stream that did not begin") } else { Ok(()) };
        }
        if id % 2 == 0 {
            return broken("the number of a stream is not valid");
        }
        if id <= self.last {
            return Ok(()); // what was on the way when it ended
        }
        self.last = id;
        if self.leaving || self.streams.len() >= MOST_STREAMS {
            self.put_reset(id, REFUSED);
            return Ok(());
        }
        self.request(id, headers, ends);
        Ok(())
    }

    fn request(&mut self, id: u32, headers: Option<Vec<Header>>, ends: bool) {
        let mut s = Stream { headed: true, room: ROOM, window: self.first_window, since: Some(Instant::now()), ..Stream::default() };
        match headers {
            None => s.refusal = Some((431, "the headers are too long".into())),
            Some(all) => {
                let parts = apart(all, &[":method", ":path", ":scheme", ":authority"]);
                let length = parts.as_ref().map(|p| length_of(&p.1));
                let (Some((own, mut others)), Some(Ok(length))) = (parts, length) else { return self.put_reset(id, PROTOCOL_ERROR) };
                let mut own = own.into_iter();
                let (Some(Some(method)), Some(Some(path)), Some(Some(_))) = (own.next(), own.next(), own.next()) else {
                    return self.put_reset(id, PROTOCOL_ERROR);
                };
                let good = path.starts_with(b"/") || (path == b"*" && method == b"OPTIONS");
                if !http::is_token(&method) || !good || !path.iter().all(u8::is_ascii_graphic) {
                    return self.put_reset(id, PROTOCOL_ERROR);
                }
                if let Some(Some(host)) = own.next() {
                    if others.iter().any(|h| h.0 == b"host" && !h.1.eq_ignore_ascii_case(&host)) {
                        return self.put_reset(id, PROTOCOL_ERROR);
                    }
                    others.retain(|h| h.0 != b"host");
                    others.insert(0, (b"host".to_vec(), host));
                }
                let expects = others.iter().any(|h| h.0 == b"expect" && h.1.eq_ignore_ascii_case(b"100-continue"));
                if expects && !ends && length.is_none_or(|n| n <= self.most as u64) {
                    self.put_headers(id, 0, &[(b":status".to_vec(), b"100".to_vec())]);
                }
                s.length = length;
                s.headers = vec![(b":method".to_vec(), method), (b":path".to_vec(), path)];
                s.headers.extend(others);
                if !self.early && length.is_some_and(|n| n > self.most as u64) {
                    s.refusal = Some((413, format!("the body has more than {} bytes", self.most)));
                }
            }
        }
        if self.early || s.refusal.is_some() {
            self.ready.push_back(id);
        }
        self.streams.insert(id, s);
        if ends {
            self.ends(id);
        }
    }

    /// The headers of an answer.
    fn answered(&mut self, id: u32, headers: Option<Vec<Header>>, ends: bool) -> Read {
        let Some(all) = headers else {
            self.give_up(id, CANCEL, "the headers are too long");
            return Ok(());
        };
        let parts = apart(all, &[":status"]).and_then(|(own, others)| Some((own.into_iter().next()??, others)));
        let status = parts.as_ref().and_then(|p| http::number(&p.0)).filter(|n| (100..1000).contains(n));
        let (Some((text, others)), Some(status), Some(s)) = (parts, status, self.streams.get_mut(&id)) else {
            self.give_up(id, PROTOCOL_ERROR, "the answer is not valid");
            return Ok(());
        };
        if status < 200 {
            if ends || status == 101 {
                self.give_up(id, PROTOCOL_ERROR, "the answer is not valid");
            }
            return Ok(());
        }
        let Ok(length) = length_of(&others) else {
            self.give_up(id, PROTOCOL_ERROR, "the answer is not valid");
            return Ok(());
        };
        s.length = length;
        s.headed = true;
        s.headers = vec![(b":status".to_vec(), text)];
        s.headers.extend(others);
        if ends {
            self.ends(id);
        }
        Ok(())
    }

    fn trailers(&mut self, id: u32, headers: Option<Vec<Header>>, ends: bool) -> Read {
        let Some(s) = self.streams.get_mut(&id) else { return Ok(()) };
        if s.reset.is_some() {
            return Ok(());
        }
        let was = s.ended;
        match headers.and_then(|all| apart(all, &[])) {
            Some((_, others)) if ends && !was => {
                s.trailers = others;
                self.ends(id);
            }
            _ => self.give_up(id, if was { STREAM_CLOSED } else { PROTOCOL_ERROR }, "the headers after the body are not valid"),
        }
        Ok(())
    }

    // ---- writing ----

    fn put_headers(&mut self, id: u32, flags: u8, headers: &[Header]) {
        let mut block = Vec::new();
        if !std::mem::replace(&mut self.encoded, true) {
            block.push(hpack::NO_TABLE);
        }
        headers.iter().for_each(|(name, value)| hpack::encode(&mut block, name, value));
        let mut parts = block.chunks(self.longest).peekable();
        let mut kind = HEADERS;
        while let Some(part) = parts.next() {
            let last = if parts.peek().is_none() { END_HEADERS } else { 0 };
            put_frame(&mut self.out, kind, last | if kind == HEADERS { flags } else { 0 }, id, part);
            kind = CONTINUATION;
        }
    }

    /// As much of the bodies as the other side takes, a frame of each stream at a time.
    fn pump(&mut self) {
        let ids: Vec<u32> = self.streams.iter().filter(|(_, s)| s.sends()).map(|(id, _)| *id).collect();
        let mut more = !ids.is_empty();
        while more {
            more = false;
            for id in &ids {
                if self.out.len() >= MOST_OUT {
                    return;
                }
                more |= self.pump_one(*id);
            }
        }
    }

    fn pump_one(&mut self, id: u32) -> bool {
        let Some(s) = self.streams.get_mut(&id).filter(|s| s.sends()) else { return false };
        let left = s.out.len() - s.sent;
        let n = (left as i64).min(s.window).min(self.window).min(self.longest as i64).max(0) as usize;
        if left > 0 && n == 0 {
            return false;
        }
        let all = n == left;
        let last = all && matches!(s.end, End::Body);
        if n > 0 || last {
            put_frame(&mut self.out, DATA, if last { END_STREAM } else { 0 }, id, &s.out[s.sent..s.sent + n]);
        }
        s.sent += n;
        s.window -= n as i64;
        self.window -= n as i64;
        if all {
            s.out = Vec::new();
            s.sent = 0;
            let end = std::mem::take(&mut s.end);
            s.finished = !matches!(end, End::Open);
            let finished = s.finished;
            if let End::Trailers(trailers) = end {
                self.put_headers(id, END_STREAM, &trailers);
            }
            if finished {
                self.tidy(id);
            }
        }
        true
    }

    fn die(&mut self, why: &str) {
        self.dead.get_or_insert_with(|| why.into());
    }
}

impl Stream {
    /// The part of the body that nobody took.
    pub(super) fn held(&self) -> &[u8] {
        &self.body[self.read..]
    }
    /// The first `n` bytes of it were taken.
    pub(super) fn take(&mut self, n: usize) {
        self.read += n;
        if self.read == self.body.len() {
            self.body.clear();
            self.read = 0;
        } else if self.read > 1 << 16 {
            self.body.drain(..self.read);
            self.read = 0;
        }
    }
    /// It is of someone, who will let it go.
    pub(super) fn keep(&mut self) {
        self.since = None;
    }

    /// Does it have something to send, if it can?
    fn sends(&self) -> bool {
        !self.finished && self.reset.is_none() && (self.sent < self.out.len() || !matches!(self.end, End::Open))
    }
}

/// Why something that was waited for did not come.
#[derive(Debug)]
pub(super) enum Why {
    Late,
    Gone(String),
    Reset(Reset),
}
impl Why {
    pub(super) fn text(&self) -> String {
        match self {
            Why::Late => "timed out".into(),
            Why::Gone(why) => why.clone(),
            Why::Reset(r) if r.code == NO_ERROR || r.code == CANCEL => r.why.clone(),
            Why::Reset(r) => format!("{} (HTTP/2 error {})", r.why, r.code),
        }
    }
}

impl Session {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wake_all(st: &mut State) {
        for op in std::mem::take(&mut st.waiting) {
            let op = op as *mut Op;
            // with the lock, the task has not gone on yet, and its `Op` exists
            unsafe {
                if Op::claim(op) {
                    wake(op, 0);
                }
            }
        }
    }

    /// Until something changes, or that moment.
    fn park(&self, mut st: MutexGuard<'_, State>, until: Option<Instant>) {
        unsafe {
            let mut op = Op::new();
            let op = &raw mut op;
            let mut timer = Timer::NONE;
            st.waiting.push(op as usize);
            if let Some(until) = until {
                let left = until.saturating_duration_since(Instant::now());
                add_timer(&raw mut timer, left.as_nanos().min(1 << 60) as i64, op, 1);
            }
            drop(st);
            schedule();
            if until.is_some() {
                remove_timer(&raw mut timer);
            }
            self.lock().waiting.retain(|w| *w != op as usize);
        }
    }

    /// Sends what waits, if no other task is doing it.
    fn flush(&self) {
        let mut st = self.lock();
        if st.writing {
            return;
        }
        loop {
            st.pump();
            if st.out.is_empty() || st.dead.is_some() {
                break;
            }
            let out = std::mem::take(&mut st.out);
            st.writing = true;
            drop(st);
            let sent = net::write(self.id, &out);
            st = self.lock();
            st.writing = false;
            if let Err(p) = sent {
                st.die(&p.text);
            }
            Session::wake_all(&mut st);
        }
    }

    /// Until `ready` gives something, which it is asked again after each thing that arrives.
    pub(super) fn until<T>(&self, deadline: Option<Instant>, mut ready: impl FnMut(&mut Inside) -> Option<Result<T, Why>>) -> Result<T, Why> {
        loop {
            let mut st = self.lock();
            if let Some(result) = ready(&mut Inside(&mut st)) {
                drop(st);
                self.flush();
                return result;
            }
            if let Some(why) = &st.dead {
                return Err(Why::Gone(why.clone()));
            }
            let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
            if left.is_some_and(|l| l.is_zero()) {
                return Err(Why::Late);
            }
            if st.reading || (st.writing && st.out.len() >= MOST_OUT) {
                self.park(st, deadline);
                continue;
            }
            st.reading = true;
            drop(st);
            self.flush();
            self.read_more(net::receive_within(self.id, left.map(|l| l.max(Duration::from_millis(1)))));
        }
    }

    fn read_more(&self, came: Result<bool, net::Problem>) {
        let mut st = self.lock();
        st.reading = false;
        match came {
            Err(p) if p.text == "timed out" => {}
            Err(p) => st.die(&p.text),
            Ok(more) => {
                let _ = net::with_held(self.id, |new| st.input.append(new));
                if let Err(Broken(code, why)) = st.read() {
                    let mut payload = st.last.to_be_bytes().to_vec();
                    payload.extend_from_slice(&code.to_be_bytes());
                    put_frame(&mut st.out, GO_AWAY, 0, 0, &payload);
                    drop(st);
                    self.flush();
                    st = self.lock();
                    st.die(&format!("{why} (HTTP/2 error {code})"));
                }
                if !more {
                    st.over = true;
                    st.die("the connection ended before the answer");
                }
            }
        }
        Session::wake_all(&mut st);
        drop(st);
        self.flush();
    }

    // ---- what the servers and the clients do ----

    /// The next request: `None` if there will be none, also after `idle` without any.
    pub(super) fn next(&self, idle: Option<Duration>) -> Option<u32> {
        loop {
            let deadline = idle.map(|d| Instant::now() + d);
            match self.until(deadline, |st| if st.0.leaving { Some(Ok(0)) } else { st.0.ready.pop_front().map(Ok) }) {
                Ok(0) => return None,
                Ok(id) => return Some(id),
                Err(Why::Late) => {
                    let mut st = self.lock();
                    if st.streams.is_empty() {
                        return None;
                    }
                    // a request that does not end; those that are being answered have all their time
                    let slow: Vec<u32> = st.streams.iter().filter(|(_, s)| !st.early && !s.ended && !s.done && s.refusal.is_none())
                        .filter(|(_, s)| s.since.zip(idle).is_some_and(|(t, idle)| t.elapsed() > idle)).map(|(id, _)| *id).collect();
                    for id in slow {
                        st.give_up(id, CANCEL, "timed out");
                        st.streams.remove(&id);
                    }
                }
                Err(_) => return None,
            }
        }
    }

    /// No more streams, and waits for those that there are.
    pub(super) fn leave(&self, limit: Duration) {
        {
            let mut st = self.lock();
            if !std::mem::replace(&mut st.leaving, true) {
                let mut payload = st.last.to_be_bytes().to_vec();
                payload.extend_from_slice(&NO_ERROR.to_be_bytes());
                put_frame(&mut st.out, GO_AWAY, 0, 0, &payload);
            }
            Session::wake_all(&mut st);
        }
        self.flush();
        let _ = self.until(Some(Instant::now() + limit), |st| {
            (st.0.streams.is_empty() && st.0.out.is_empty() && !st.0.writing).then_some(Ok(()))
        });
    }

    /// Begins a stream with these headers.
    pub(super) fn begin(&self, headers: &[Header], ends: bool, head: bool, deadline: Option<Instant>) -> Result<u32, Why> {
        self.until(deadline, |Inside(st)| {
            if st.left || st.next > 0x7FFF_FFFF {
                return Some(Err(Why::Reset(Reset { code: REFUSED, why: "the server is closing".into() })));
            }
            if st.streams.len() >= st.most_streams {
                return None;
            }
            let id = st.next;
            st.next += 2;
            let s = Stream { room: ROOM, window: st.first_window, head, finished: ends, ..Stream::default() };
            st.streams.insert(id, s);
            st.put_headers(id, if ends { END_STREAM } else { 0 }, headers);
            Some(Ok(id))
        })
    }

    /// The headers of the answer of a server.
    pub(super) fn answer(&self, id: u32, headers: &[Header], ends: bool) {
        let mut st = self.lock();
        if let Some(s) = st.streams.get_mut(&id).filter(|s| s.reset.is_none() && !s.finished) {
            s.finished = ends;
            st.put_headers(id, if ends { END_STREAM } else { 0 }, headers);
        }
    }

    /// More of the body. It waits while the other side does not take what there is.
    pub(super) fn write(&self, id: u32, data: &[u8], deadline: Option<Instant>) -> Result<(), Why> {
        {
            let mut st = self.lock();
            if let Some(s) = st.streams.get_mut(&id).filter(|s| s.reset.is_none() && !s.finished) {
                s.out.drain(..s.sent);
                s.sent = 0;
                s.out.extend_from_slice(data);
            }
        }
        self.flush();
        self.until(deadline, |Inside(st)| match st.streams.get(&id) {
            None => Some(Err(Why::Gone("the stream ended".into()))),
            Some(Stream { reset: Some(r), .. }) => Some(Err(Why::Reset(r.clone()))),
            Some(s) => (s.out.len() - s.sent <= MOST_AHEAD).then_some(Ok(())),
        })
    }

    /// Nothing more will be written.
    pub(super) fn finish(&self, id: u32, trailers: Option<Vec<Header>>) {
        if let Some(s) = self.lock().streams.get_mut(&id).filter(|s| !s.finished) {
            s.end = trailers.map_or(End::Body, End::Trailers);
        }
        self.flush();
    }

    /// Nobody here will use the stream again: what is still to be sent goes on.
    pub(super) fn let_go(&self, id: u32) {
        let mut st = self.lock();
        let client = !st.server;
        if let Some(s) = st.streams.get_mut(&id) {
            s.done = true;
            // the answer came before the end of the request, whose rest has no use
            if client && !s.finished {
                st.give_up(id, CANCEL, "cancelled");
            }
        }
        st.tidy(id);
        // `leave` waits for it, and `begin` for a place
        Session::wake_all(&mut st);
        drop(st);
        self.flush();
    }

    pub(super) fn cancel(&self, id: u32, code: u32) {
        self.lock().give_up(id, code, "cancelled");
        self.let_go(id);
    }
}

/// What `until` gives to look at.
pub(super) struct Inside<'a>(&'a mut State);
impl Inside<'_> {
    pub(super) fn stream(&mut self, id: u32) -> Option<&mut Stream> {
        self.0.streams.get_mut(&id)
    }
    /// After reading from the body of a stream: more of it can come.
    pub(super) fn took(&mut self, id: u32) {
        self.0.refill_stream(id);
        self.0.refill();
    }
}

pub(super) fn session(id: i64) -> Option<Arc<Session>> {
    net::upper(id)
}

/// From here on the connection speaks HTTP/2.
pub(super) fn start(id: i64, server: bool, early: bool, most: usize) -> Arc<Session> {
    let session = Arc::new(Session { id, state: Mutex::new(State::new(server, early, most)) });
    net::put_upper(id, session.clone());
    // what arrived with the end of TLS is already there
    if let Ok(n) = net::with_held(id, |held| held.len()) {
        if n > 0 {
            session.read_more(Ok(true));
        }
    }
    session.flush();
    session
}

fn limit(ms: i64) -> Option<Duration> {
    (ms > 0).then(|| Duration::from_millis(ms.min(1 << 40) as u64))
}
fn from_now(ms: i64) -> Option<Instant> {
    limit(ms).map(|d| Instant::now() + d)
}

// ---- for fogu:http ----

/// `server`: 0 a client. `most` is for each body.
#[no_mangle]
pub extern "C" fn fogu_http_h2_start(id: i64, server: i64, most: i64) {
    start(id, server != 0, false, most.max(0) as usize);
}

/// The next request, as `fogu_http_read` gives it: the number of its stream, or 0 if there will be no more.
/// `fogu_http_status` is 0, or what to answer to one that cannot be taken.
#[no_mangle]
pub extern "C" fn fogu_http_h2_next(id: i64, ms: i64) -> i64 {
    net::count_operation();
    let Some(session) = session(id) else { return 0 };
    loop {
        let Some(stream) = session.next(limit(ms)) else { return 0 };
        let mut st = session.lock();
        let Some(s) = st.streams.get_mut(&stream) else { continue };
        // from here on `let_go` is what takes it away
        s.since = None;
        let (body, mut headers) = (std::mem::take(&mut s.body), std::mem::take(&mut s.headers).into_iter());
        let refusal = s.refusal.clone();
        st.refill();
        let (method, path) = (headers.next().unwrap_or_default().1, headers.next().unwrap_or_default().1);
        http::give_message([method, path, b"HTTP/2".to_vec()], body, headers.collect());
        let (status, why) = refusal.unwrap_or_default();
        http::tell(status, &why);
        return stream.into();
    }
}

/// The headers that `fogu_http_start` and `fogu_http_header` wrote, after the first line.
pub(super) fn written(text: &[u8], length: Option<usize>) -> Vec<Header> {
    let mut all = Vec::new();
    for line in text.split(|c| *c == b'\n').filter(|l| l.len() > 1) {
        let line = &line[..line.len() - 1];
        let Some(colon) = line.iter().position(|c| *c == b':') else { continue };
        let name = line[..colon].to_ascii_lowercase();
        if ![&b"keep-alive"[..], b"proxy-connection", b"upgrade", b"te", b"host"].contains(&&name[..]) {
            all.push((name, http::trim(&line[colon + 1..]).to_vec()));
        }
    }
    if let Some(n) = length {
        all.push((b"content-length".to_vec(), n.to_string().into_bytes()));
    }
    all
}

fn first_line(text: &[u8]) -> (Vec<&[u8]>, &[u8]) {
    let n = text.iter().position(|c| *c == b'\r').unwrap_or(text.len());
    (text[..n].splitn(3, |c| *c == b' ').collect(), text.get(n + 2..).unwrap_or_default())
}

/// The answer to a request; `what` is as in `fogu_http_send`. The stream ends here.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_h2_answer(id: i64, stream: i64, body: Str, data: i64, what: i64) {
    let out = http::take_out();
    let Some(session) = session(id) else { return };
    let text = http::without_seal(bytes(body));
    let body = if view(data).is_empty() { &text[..] } else { view(data) };
    let (line, rest) = first_line(&out);
    let mut headers = vec![(b":status".to_vec(), line.get(1).copied().unwrap_or(b"500").to_vec())];
    headers.extend(written(rest, (what > 0).then_some(body.len())));
    let stream = stream as u32;
    let ends = what != 2 || body.is_empty();
    session.answer(stream, &headers, ends);
    if !ends {
        let mut st = session.lock();
        if let Some(s) = st.streams.get_mut(&stream).filter(|s| s.reset.is_none()) {
            s.out = body.to_vec();
            s.end = End::Body;
        }
    }
    session.let_go(stream);
}

// ---- an answer that is sent as it is made: `http.sse`. The stream is 0 in HTTP/1.1 ----

/// The headers, as those of `fogu_http_h2_answer`, without a length.
#[no_mangle]
pub extern "C" fn fogu_http_events_start(id: i64, stream: i64) {
    let out = http::take_out();
    let Some(session) = session(id) else { return };
    let (line, rest) = first_line(&out);
    let mut headers = vec![(b":status".to_vec(), line.get(1).copied().unwrap_or(b"500").to_vec())];
    headers.extend(written(rest, None));
    session.answer(stream as u32, &headers, false);
    session.flush();
}
/// 1, or 0 and a problem. It waits while the other side does not take what it was sent.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_events_send(id: i64, stream: i64, text: Str, ms: i64) -> i64 {
    net::count_operation();
    let done = if stream == 0 {
        net::write(id, bytes(text)).map(|_| ()).map_err(|p| p.text)
    } else {
        let deadline = limit(ms).map(|d| Instant::now() + d);
        match session(id) {
            Some(s) => s.write(stream as u32, bytes(text), deadline).map_err(|why| why.text()),
            None => Err("the connection is closed".into()),
        }
    };
    done.map_or_else(|why| http::tell(0, &why), |()| 1)
}
#[no_mangle]
pub extern "C" fn fogu_http_events_open(id: i64, stream: i64) -> i64 {
    if stream == 0 {
        return net::is_quiet(id).into();
    }
    let Some(session) = session(id) else { return 0 };
    let st = session.lock();
    (st.dead.is_none() && st.streams.get(&(stream as u32)).is_some_and(|s| s.reset.is_none())).into()
}
#[no_mangle]
pub extern "C" fn fogu_http_events_end(id: i64, stream: i64) {
    if let Some(session) = session(id) {
        session.finish(stream as u32, None);
        session.let_go(stream as u32);
    }
}

/// No more requests, and waits for the answers that are being made.
#[no_mangle]
pub extern "C" fn fogu_http_h2_end(id: i64, ms: i64) {
    if let Some(session) = session(id) {
        session.leave(limit(ms).unwrap_or(Duration::from_secs(10)));
    }
}

/// Can a connection that was kept be used? What arrived meanwhile is read.
#[no_mangle]
pub extern "C" fn fogu_http_h2_is_quiet(id: i64) -> i64 {
    let Some(session) = session(id) else { return 0 };
    loop {
        match net::receive_now(id) {
            Ok(None) => break,
            Ok(Some(more)) => session.read_more(Ok(more)),
            Err(p) => session.read_more(Err(p)),
        }
        if session.lock().dead.is_some() {
            break;
        }
    }
    let st = session.lock();
    (st.dead.is_none() && !st.left).into()
}

/// Sends what `fogu_http_start` began and gives the answer as `fogu_http_read`: 1, 0 and a problem, or 3 if the
/// server did not begin to do it, and it can be asked again.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_h2_ask(id: i64, host: Str, body: Str, data: i64, what: i64, head: i64, most: i64, ms: i64) -> i64 {
    let out = http::take_out();
    net::count_operation();
    let Some(session) = session(id) else { return http::tell(0, "the connection is closed") };
    session.lock().most = most.max(0) as usize;
    let text = http::without_seal(bytes(body));
    let body = if view(data).is_empty() { &text[..] } else { view(data) };
    let (line, rest) = first_line(&out);
    let part = |i: usize| line.get(i).copied().unwrap_or_default().to_vec();
    let mut headers: Vec<Header> = vec![
        (b":method".to_vec(), part(0)),
        (b":scheme".to_vec(), b"https".to_vec()),
        (b":authority".to_vec(), bytes(host).to_vec()),
        (b":path".to_vec(), part(1)),
    ];
    headers.extend(written(rest, (what > 0).then_some(body.len())));
    let deadline = from_now(ms);
    let ends = what != 2 || body.is_empty();
    let mut begun = 0;
    let result = session.begin(&headers, ends, head != 0, deadline).and_then(|stream| {
        begun = stream;
        if !ends {
            let mut st = session.lock();
            if let Some(s) = st.streams.get_mut(&stream) {
                s.out = body.to_vec();
                s.end = End::Body;
            }
        }
        session.until(deadline, |st| {
            let s = st.stream(stream)?;
            // a whole answer is good, even if the server did not want the rest of the request
            if s.ended && s.reset.is_none() {
                return Some(Ok((std::mem::take(&mut s.headers), std::mem::take(&mut s.body))));
            }
            s.reset.clone().map(|r| Err(Why::Reset(r)))
        })
    });
    if begun != 0 {
        if matches!(result, Err(Why::Late)) {
            session.cancel(begun, CANCEL);
        } else {
            session.let_go(begun);
        }
    }
    match result {
        Ok((headers, body)) => {
            let mut headers = headers.into_iter();
            let status = headers.next().unwrap_or_default().1;
            let n = http::number(&status).unwrap_or(0) as i64;
            http::give_message([status, Vec::new(), b"HTTP/2".to_vec()], body, headers.collect());
            http::tell(n, "");
            1
        }
        Err(Why::Reset(r)) if r.code == REFUSED => {
            http::tell(0, &Why::Reset(r).text());
            3
        }
        Err(Why::Late) => http::tell(408, "timed out"),
        Err(why) => http::tell(0, &why.text()),
    }
}
