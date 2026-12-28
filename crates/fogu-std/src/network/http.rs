//! `fogu:http`: HTTP/1.1 messages over the connections of `fogu:net`. What can be read in two ways is refused
//! (RFC 9112): two servers that understood it differently would let one request hide another.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::SeqCst};
use std::sync::RwLock;
use super::net;
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::bytes::{new as new_bytes, view};
use crate::runtime::text::{bytes, Str};
use crate::base::time;
use std::time::{Duration, Instant};

const LONGEST_HEAD: usize = 64 * 1024;
const MOST_HEADERS: usize = 100;
const LONGEST_CHUNK_LINE: usize = 4096;

// What the module copies right after the call. A message: three parts of its first line, the body, and
// then the name and the value of each header.
per_thread! { static ITEMS: Vec<Buffer> = Vec::new(); }
per_thread! { static PROBLEM: Buffer = Buffer::new(); }
// What a server answers to the last problem; 0 is nothing, because the connection has failed. Of an answer
// that was read, its status.
per_thread! { static STATUS: i64 = 0; }
per_thread! { static PERSISTENT: bool = false; }
per_thread! { static OUT: Vec<u8> = Vec::new(); }

/// Its item, after the three parts of the first line.
const BODY: usize = 3;

#[no_mangle]
pub unsafe extern "C" fn fogu_http_item(i: i64) -> Str {
    ITEMS.get()[i as usize].pointer()
}
/// The body of what was read, if a text cannot have it: a zero would end it. Otherwise no bytes.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_body() -> i64 {
    let body = &ITEMS.get()[BODY].0;
    new_bytes(if body.contains(&0) { body } else { &[] })
}
#[no_mangle]
pub unsafe extern "C" fn fogu_http_item_count() -> i64 {
    ITEMS.get().len() as i64
}
#[no_mangle]
pub unsafe extern "C" fn fogu_http_problem() -> Str {
    PROBLEM.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_http_status() -> i64 {
    *STATUS.get()
}
/// Can another message come by the same connection?
#[no_mangle]
pub unsafe extern "C" fn fogu_http_persistent() -> i64 {
    (*PERSISTENT.get()).into()
}

#[derive(Debug, PartialEq)]
struct Fail {
    status: i64,
    why: String,
}
type Done<T> = Result<T, Fail>;

fn fail<T>(status: i64, why: &str) -> Done<T> {
    Err(Fail { status, why: why.into() })
}
fn bad<T>(why: &str) -> Done<T> {
    fail(400, why)
}

/// Where the bytes come from.
trait Source {
    /// The ones that arrived and nobody took.
    fn held(&mut self) -> Done<&mut Vec<u8>>;
    /// Waits for more; false at the end.
    fn more(&mut self) -> Done<bool>;
    /// The client waits for this before it sends the body.
    fn go_on(&mut self) -> Done<()>;
}

#[derive(Debug, Default)]
struct Message {
    line: [Vec<u8>; 3],
    headers: Vec<(Vec<u8>, Vec<u8>)>,
    body: Vec<u8>,
    persistent: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Request,
    Response,
    /// The answer to a HEAD: it says a length, and there is no body.
    Head,
}

pub(super) fn is_token(b: &[u8]) -> bool {
    !b.is_empty() && b.iter().all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(c))
}
pub(super) fn is_value(b: &[u8]) -> bool {
    b.iter().all(|c| *c == b'\t' || (*c >= b' ' && *c != 0x7F))
}
pub(super) fn trim(b: &[u8]) -> &[u8] {
    let blank = |c: &u8| *c == b' ' || *c == b'\t';
    let from = b.iter().position(|c| !blank(c)).unwrap_or(b.len());
    let to = b.iter().rposition(|c| !blank(c)).map_or(from, |n| n + 1);
    &b[from..to]
}
pub(super) fn number(b: &[u8]) -> Option<u64> {
    if b.is_empty() || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(b).ok()?.parse().ok()
}

/// Until the empty line, which is left out. `None`: nothing came before the end.
fn read_head(s: &mut impl Source, kind: Kind) -> Done<Option<Vec<u8>>> {
    let mut seen = 0usize;
    loop {
        let held = s.held()?;
        if kind == Kind::Request {
            // an empty line before a request, as some clients leave after a body
            while held.starts_with(b"\r\n") {
                held.drain(..2);
            }
            // both sides would wait for the other
            if held.first() == Some(&22) {
                return bad("it is TLS, and this server is of http");
            }
        }
        let from = seen.saturating_sub(3);
        if let Some(n) = held[from..].windows(4).position(|w| w == b"\r\n\r\n").map(|n| from + n) {
            if n > LONGEST_HEAD {
                return fail(431, "the headers are too long");
            }
            let head = held[..n].to_vec();
            held.drain(..n + 4);
            return Ok(Some(head));
        }
        if held.len() > LONGEST_HEAD {
            return fail(431, "the headers are too long");
        }
        // it would wait for ever
        if held[from..].windows(2).any(|w| w == b"\n\n") {
            return bad("a line does not end in CR LF");
        }
        seen = held.len();
        let more = match s.more() {
            // nobody asked for anything: the connection only stops being kept
            Err(e) if e.status == 408 && seen == 0 && kind == Kind::Request => return Ok(None),
            result => result?,
        };
        if !more {
            return if s.held()?.is_empty() { Ok(None) } else { fail(0, "the connection ended in the middle of a message") };
        }
    }
}

fn parse_head(head: &[u8], kind: Kind) -> Done<Message> {
    let mut lines = Vec::new();
    let mut rest = head;
    while let Some(n) = rest.windows(2).position(|w| w == b"\r\n") {
        lines.push(&rest[..n]);
        rest = &rest[n + 2..];
    }
    lines.push(rest);
    if lines.iter().any(|l| l.contains(&b'\r') || l.contains(&b'\n')) {
        return bad("a line does not end in CR LF");
    }
    let mut m = Message::default();
    let first = lines[0];
    if kind == Kind::Request {
        let parts: Vec<&[u8]> = first.split(|c| *c == b' ').collect();
        let [method, target, version] = parts[..] else { return bad("the first line is not a request") };
        if !is_token(method) || target.is_empty() || !target.iter().all(u8::is_ascii_graphic) {
            return bad("the first line is not a request");
        }
        match version {
            b"HTTP/1.1" | b"HTTP/1.0" => {}
            v if v.starts_with(b"HTTP/") => return fail(505, "only HTTP/1.1 and HTTP/1.0 are supported"),
            _ => return bad("the first line is not a request"),
        }
        let target = match target {
            t if t[0] == b'/' || (t == b"*" && method == b"OPTIONS") => t.to_vec(),
            // a proxy is asked like this, and a server has to accept it
            t if t.len() > 7 && t[..7].eq_ignore_ascii_case(b"http://") => {
                let rest = &t[7..];
                let n = rest.iter().position(|c| b"/?".contains(c)).unwrap_or(rest.len());
                let path = &rest[n..];
                if path.starts_with(b"/") { path.to_vec() } else { [b"/", path].concat() }
            }
            _ => return bad("the target of the request is not a path"),
        };
        m.line = [method.to_vec(), target, version.to_vec()];
    } else {
        let status = first.get(9..12).filter(|s| number(s).is_some_and(|n| n >= 100));
        let separated = first.get(8) == Some(&b' ') && first.get(12).is_none_or(|c| *c == b' ');
        let (Some(status), true, true) = (status, separated, first.starts_with(b"HTTP/1.") && is_value(first)) else {
            return bad("the answer is not HTTP/1.1");
        };
        m.line = [status.to_vec(), first.get(13..).unwrap_or_default().to_vec(), first[..8].to_vec()];
    }
    if lines.len() - 1 > MOST_HEADERS {
        return fail(431, "there are too many headers");
    }
    for line in &lines[1..] {
        // a space before the name continued the line above; before the colon, it hides the name from some
        let colon = line.iter().position(|c| *c == b':').unwrap_or(0);
        if !is_token(&line[..colon]) || !is_value(&line[colon + 1..]) {
            return bad("a header is not valid");
        }
        m.headers.push((line[..colon].to_ascii_lowercase(), trim(&line[colon + 1..]).to_vec()));
    }
    Ok(m)
}

enum Length {
    None,
    Exact(u64),
    Chunked,
    /// Only an answer: until the connection ends.
    End,
}

fn length_of(m: &Message, kind: Kind) -> Done<Length> {
    let all = |name: &[u8]| m.headers.iter().filter(|h| h.0 == name).map(|h| &h.1[..]).collect::<Vec<_>>();
    let (lengths, codings) = (all(b"content-length"), all(b"transfer-encoding"));
    if kind == Kind::Request && m.line[2] == b"HTTP/1.1" && all(b"host").len() != 1 {
        return bad("a request has exactly one Host");
    }
    if kind == Kind::Head || (kind == Kind::Response && matches!(&m.line[0][..], b"204" | b"304" | [b'1', ..])) {
        return Ok(Length::None);
    }
    if !codings.is_empty() {
        if !lengths.is_empty() {
            return bad("a message has Content-Length or Transfer-Encoding, not both");
        }
        if m.line[2] == b"HTTP/1.0" {
            return bad("HTTP/1.0 has no Transfer-Encoding");
        }
        if codings.len() != 1 || !codings[0].eq_ignore_ascii_case(b"chunked") {
            return fail(501, "the only Transfer-Encoding is chunked");
        }
        return Ok(Length::Chunked);
    }
    match lengths[..] {
        [] if kind == Kind::Request => Ok(Length::None),
        [] => Ok(Length::End),
        [n] => number(n).map(Length::Exact).ok_or(Fail { status: 400, why: "Content-Length is not a number".into() }),
        _ => bad("there is more than one Content-Length"),
    }
}

fn expect_more(s: &mut impl Source) -> Done<()> {
    if s.more()? { Ok(()) } else { fail(0, "the connection ended in the middle of a message") }
}

fn read_line(s: &mut impl Source) -> Done<Vec<u8>> {
    loop {
        let held = s.held()?;
        if let Some(n) = held.iter().position(|c| *c == b'\n') {
            if n == 0 || held[n - 1] != b'\r' {
                return bad("a line does not end in CR LF");
            }
            let line = held[..n - 1].to_vec();
            held.drain(..=n);
            return Ok(line);
        }
        if held.len() > LONGEST_CHUNK_LINE {
            return bad("a line of the body is too long");
        }
        expect_more(s)?;
    }
}

fn take(s: &mut impl Source, mut n: usize, out: &mut Vec<u8>) -> Done<()> {
    loop {
        let held = s.held()?;
        let part = n.min(held.len());
        out.extend(held.drain(..part));
        n -= part;
        if n == 0 {
            return Ok(());
        }
        expect_more(s)?;
    }
}

fn read_body(s: &mut impl Source, length: Length, most: usize) -> Done<Vec<u8>> {
    let too_long = || Fail { status: 413, why: format!("the body has more than {most} bytes") };
    let mut body = Vec::new();
    match length {
        Length::None => {}
        Length::Exact(n) => {
            let n = usize::try_from(n).ok().filter(|n| *n <= most).ok_or_else(too_long)?;
            take(s, n, &mut body)?;
        }
        Length::Chunked => loop {
            let line = read_line(s)?;
            let digits = line.iter().position(|c| !c.is_ascii_hexdigit()).unwrap_or(line.len());
            // what comes after `;` means nothing to us
            let rest = trim(&line[digits..]);
            if digits == 0 || digits > 15 || !(rest.is_empty() || rest[0] == b';') || !is_value(rest) {
                return bad("the length of a part of the body is not valid");
            }
            let n = usize::from_str_radix(std::str::from_utf8(&line[..digits]).unwrap_or_default(), 16).map_err(|_| too_long())?;
            if n == 0 {
                // headers after the body: they are read and left out
                let mut total = 0;
                loop {
                    let line = read_line(s)?;
                    if line.is_empty() {
                        return Ok(body);
                    }
                    total += line.len();
                    if total > LONGEST_HEAD {
                        return fail(431, "the headers are too long");
                    }
                }
            }
            if n > most - body.len() {
                return Err(too_long());
            }
            take(s, n, &mut body)?;
            let mut end = Vec::new();
            take(s, 2, &mut end)?;
            if end != b"\r\n" {
                return bad("a part of the body has another length");
            }
        },
        Length::End => loop {
            let held = s.held()?;
            body.append(held);
            if body.len() > most {
                return Err(too_long());
            }
            if !s.more()? {
                break;
            }
        },
    }
    Ok(body)
}

fn read_message(s: &mut impl Source, kind: Kind, most: usize) -> Done<Option<Message>> {
    let mut m = loop {
        let Some(head) = read_head(s, kind)? else { return Ok(None) };
        let m = parse_head(&head, kind)?;
        // `100 Continue` and others come before the answer; 101 would be another protocol
        if kind == Kind::Request || m.line[0][0] != b'1' {
            break m;
        }
        if m.line[0] == b"101" {
            return bad("the server changed to another protocol");
        }
    };
    let says = |name: &[u8], word: &[u8]| {
        m.headers.iter().filter(|h| h.0 == name).any(|h| h.1.split(|c| *c == b',').any(|v| trim(v).eq_ignore_ascii_case(word)))
    };
    let length = length_of(&m, kind)?;
    let persistent = !matches!(length, Length::End)
        && if m.line[2] == b"HTTP/1.1" { !says(b"connection", b"close") } else { says(b"connection", b"keep-alive") };
    let too_long = matches!(length, Length::Exact(n) if n > most as u64);
    if kind == Kind::Request && !too_long && !matches!(length, Length::None | Length::Exact(0)) && says(b"expect", b"100-continue") && s.held()?.is_empty() {
        s.go_on()?;
    }
    m.body = read_body(s, length, most)?;
    m.persistent = persistent;
    Ok(Some(m))
}

struct Connection {
    id: i64,
    /// What arrived and nobody took. What is left goes back to the socket at the end.
    held: Vec<u8>,
    /// For the whole message: one that comes a byte at a time also ends.
    deadline: Option<Instant>,
}
impl Connection {
    fn new(id: i64, deadline: Option<Instant>) -> Done<Connection> {
        let held = net::with_held(id, std::mem::take).map_err(|p| Fail { status: 0, why: p.text })?;
        Ok(Connection { id, held, deadline })
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        let mut held = std::mem::take(&mut self.held);
        let _ = net::with_held(self.id, |after| {
            held.append(after);
            *after = held;
        });
    }
}
impl Source for Connection {
    fn held(&mut self) -> Done<&mut Vec<u8>> {
        Ok(&mut self.held)
    }
    fn more(&mut self) -> Done<bool> {
        let left = match self.deadline {
            None => None,
            Some(d) => match d.checked_duration_since(Instant::now()).filter(|t| !t.is_zero()) {
                Some(t) => Some(t),
                None => return fail(408, "timed out"),
            },
        };
        let fail = |p: net::Problem| Fail { status: if p.text == "timed out" { 408 } else { 0 }, why: p.text };
        let more = net::receive_within(self.id, left).map_err(fail)?;
        net::with_held(self.id, |new| self.held.append(new)).map_err(fail)?;
        Ok(more)
    }
    fn go_on(&mut self) -> Done<()> {
        net::write(self.id, b"HTTP/1.1 100 Continue\r\n\r\n").map(|_| ()).map_err(|p| Fail { status: 0, why: p.text })
    }
}

/// Is the connection, which was kept, still good for a request?
#[no_mangle]
pub extern "C" fn fogu_http_is_quiet(id: i64) -> i64 {
    net::is_quiet(id).into()
}

/// Reads a message: 0 a request, 1 an answer, 2 the answer to a HEAD; up to `most` bytes of body, and in `ms`
/// (0: no limit). 1, 0 and a problem, or 2 if the other side ended before it.
#[no_mangle]
pub extern "C" fn fogu_http_read(id: i64, kind: i64, most: i64, ms: i64) -> i64 {
    net::count_operation();
    let kind = [Kind::Request, Kind::Response, Kind::Head][kind as usize];
    let deadline = (ms > 0).then(|| Instant::now() + Duration::from_millis(ms.min(1 << 40) as u64));
    let result = Connection::new(id, deadline).and_then(|mut c| read_message(&mut c, kind, most.max(0) as usize));
    unsafe {
        match result {
            Ok(None) => 2,
            Ok(Some(m)) => {
                give_message(m.line, m.body, m.headers);
                *PERSISTENT.get() = m.persistent;
                if kind != Kind::Request {
                    *STATUS.get() = ITEMS.get()[0].0.iter().fold(0, |n, c| n * 10 + i64::from(c - b'0'));
                }
                1
            }
            Err(e) => problem(e),
        }
    }
}

/// What the module copies after a message was read.
pub(super) fn give_message(line: [Vec<u8>; 3], body: Vec<u8>, headers: Vec<(Vec<u8>, Vec<u8>)>) {
    unsafe {
        let items = ITEMS.get();
        items.clear();
        items.extend(line.into_iter().chain([body]).map(Buffer));
        items.extend(headers.into_iter().flat_map(|(name, value)| [Buffer(name), Buffer(value)]));
        *PERSISTENT.get() = true;
    }
}
/// The status and the problem, for HTTP/2; it gives 0.
pub(super) fn tell(status: i64, why: &str) -> i64 {
    problem(Fail { status, why: why.into() })
}
/// What `fogu_http_start` and `fogu_http_header` wrote.
pub(super) fn take_out() -> Vec<u8> {
    std::mem::take(unsafe { OUT.get() })
}

/// The answer to a request to change the protocol, without a body: its status, or 0 and a problem.
pub(super) fn read_upgrade(id: i64, ms: i64) -> i64 {
    let deadline = (ms > 0).then(|| Instant::now() + Duration::from_millis(ms as u64));
    let read = |c: &mut Connection| {
        let head = read_head(c, Kind::Response)?.ok_or(Fail { status: 0, why: "the connection ended before the answer".into() })?;
        parse_head(&head, Kind::Response)
    };
    match Connection::new(id, deadline).and_then(|mut c| read(&mut c)) {
        Ok(m) => {
            let status = number(&m.line[0]).unwrap_or(0) as i64;
            give_message(m.line, Vec::new(), m.headers);
            status
        }
        Err(e) => problem(e),
    }
}

/// Sends what was begun as the last message of HTTP: after it the connection speaks another protocol.
#[no_mangle]
pub extern "C" fn fogu_http_switch(id: i64) -> i64 {
    let mut out = take_out();
    out.extend_from_slice(b"connection: Upgrade\r\n\r\n");
    net::write(id, &out).unwrap_or_else(|p| problem(Fail { status: 0, why: p.text }))
}

fn problem(e: Fail) -> i64 {
    unsafe {
        PROBLEM.get().set(e.why);
        *STATUS.get() = e.status;
    }
    0
}

// ---- writing: `start`, each `header`, and `send`, with nothing that waits before it ----

/// The first line: `GET /path HTTP/1.1` or `HTTP/1.1 200 OK`. 0 if it has what cannot be there.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_start(line: Str) -> i64 {
    let (out, line) = (OUT.get(), bytes(line));
    out.clear();
    out.extend_from_slice(line);
    out.extend_from_slice(b"\r\n");
    if line.starts_with(b"HTTP/") {
        out.extend_from_slice(date());
    }
    is_value(line).into()
}

/// The header with the time, which is written once in each second.
fn date() -> &'static [u8] {
    per_thread! { static DATE: (i64, Buffer) = (-1, Buffer::new()); }
    let now = time::fogu_time_now() / 1000;
    let last = unsafe { DATE.get() };
    if last.0 != now {
        last.0 = now;
        last.1 .0.clear();
        time::format(&mut last.1, now * 1000, 0, b"date: %a, %d %b %Y %H:%M:%S GMT\r\n");
    }
    &last.1 .0
}

/// 0 if it is not a header: a line inside it would be another one. What says where the message ends is
/// only written by `fogu_http_send`.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_header(name: Str, value: Str) -> i64 {
    let (name, value) = (bytes(name), bytes(value));
    if !is_token(name) || !is_value(value) {
        return 0;
    }
    if [&b"content-length"[..], b"transfer-encoding", b"connection", b"date"].iter().any(|own| name.eq_ignore_ascii_case(own)) {
        return 1;
    }
    for part in [name, b": ", value, b"\r\n"] {
        OUT.get().extend_from_slice(part);
    }
    1
}

/// `what`: 0 neither the length nor the body, 1 only the length, 2 both. `close`: 1, it is the last message;
/// 2, it is not, for HTTP/1.0, which has to be told. The body is `data`, or the text if it has nothing.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_send(id: i64, body: Str, data: i64, what: i64, close: i64) -> i64 {
    // before anything that gives the turn to another task, which would start its own here
    let mut out = std::mem::take(OUT.get());
    net::count_operation();
    let text = without_seal(bytes(body));
    let body = if view(data).is_empty() { &text[..] } else { view(data) };
    if what > 0 {
        out.extend_from_slice(format!("content-length: {}\r\n", body.len()).as_bytes());
    }
    match close {
        1 => out.extend_from_slice(b"connection: close\r\n"),
        2 => out.extend_from_slice(b"connection: keep-alive\r\n"),
        _ => {}
    }
    out.extend_from_slice(b"\r\n");
    if what == 2 {
        out.extend_from_slice(body);
    }
    net::write(id, &out).unwrap_or_else(|p| problem(Fail { status: 0, why: p.text }))
}

// ---- the seal of the errors of `http.problem` ----

// The text of an error that `http.problem` made starts with a seal: "\x01http:", the HMAC-SHA256 of the rest
// in hex, and "\x01". Only an error whose seal verifies is public: the client sees its status and message,
// and a 500 for any other. The key is made once in each process from the random source of the system;
// without it nothing is public. A seal that leaks, in a body or a log, is harmless: it only fits that same
// text, which the client already saw, and any change to the text, the status or the seal is a 500.

/// Before the MAC, and after it.
const SEAL_START: &[u8] = b"\x01http:";
const SEAL_END: u8 = 1;
/// "\x01http:", 64 hex digits and "\x01".
const SEAL: usize = SEAL_START.len() + 64 + 1;

type Fill = fn(&mut [u8]) -> Result<(), getrandom::Error>;

fn key() -> Option<&'static [u8; 32]> {
    static KEY: std::sync::OnceLock<Option<[u8; 32]>> = std::sync::OnceLock::new();
    key_in(&KEY, getrandom::fill, |line| crate::runtime::output::Stream::Error.write(line))
}
/// The key in `lock`, made the first time: so `say` is told at most once that there is none.
fn key_in<'a>(lock: &'a std::sync::OnceLock<Option<[u8; 32]>>, fill: Fill, say: impl FnOnce(&str)) -> Option<&'a [u8; 32]> {
    lock.get_or_init(|| made_key(fill, say)).as_ref()
}
/// What the log of the server says, once, when the system gives no random bytes.
const NO_KEY: &str = "http: no random source is available, so every http.problem answers 500\n";
fn made_key(fill: Fill, say: impl FnOnce(&str)) -> Option<[u8; 32]> {
    let mut key = [0u8; 32];
    if fill(&mut key).is_err() {
        say(NO_KEY);
        return None;
    }
    Some(key)
}

/// HMAC-SHA256 (RFC 2104), with the `sha2` that the crate already has: `ring` is only reached through rustls.
fn mac(key: &[u8; 32], text: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let pad = |with: u8| {
        let mut block = [with; 64];
        for (b, k) in block.iter_mut().zip(key) {
            *b ^= k;
        }
        block
    };
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(text).finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::new().chain_update(pad(0x5c)).chain_update(&inner[..]).finalize());
    out
}

fn sealed(key: Option<&[u8; 32]>, text: &[u8]) -> Vec<u8> {
    let Some(key) = key else { return text.to_vec() }; // nothing is public
    let mut out = SEAL_START.to_vec();
    for b in mac(key, text) {
        out.extend_from_slice(format!("{b:02x}").as_bytes());
    }
    out.push(SEAL_END);
    out.extend_from_slice(text);
    out
}

/// Does the seal at the start verify over the rest? The comparison takes the same time for any MAC.
fn verifies(key: Option<&[u8; 32]>, message: &[u8]) -> bool {
    let Some(key) = key else { return false };
    if message.len() < SEAL || !message.starts_with(SEAL_START) || message[SEAL - 1] != SEAL_END {
        return false;
    }
    let hex = &message[SEAL_START.len()..SEAL - 1];
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut given = [0u8; 32];
    for (i, pair) in hex.chunks(2).enumerate() {
        let (Some(high), Some(low)) = (digit(pair[0]), digit(pair[1])) else { return false };
        given[i] = high << 4 | low;
    }
    let expected = mac(key, &message[SEAL..]);
    given.iter().zip(expected).fold(0, |differ, (a, b)| differ | (a ^ b)) == 0
}

per_thread! { static SEALED: Buffer = Buffer::new(); }
/// Of the room of `SEALED`, what is kept from one problem to the next.
const KEPT: usize = 64 << 10;
/// The text of an error of `http.problem(status, message)`: `text` is "<status>: <message>".
#[no_mangle]
pub unsafe extern "C" fn fogu_http_seal(text: Str) -> Str {
    let buffer = SEALED.get();
    // The program copies the text after the call, so a huge one is let go at the next problem of the thread.
    if buffer.0.capacity() > KEPT {
        buffer.0 = Vec::new();
    }
    buffer.set(sealed(key(), bytes(text)));
    buffer.pointer()
}
/// 1 if the error is public: its text after the first `SEAL` characters is "<status>: <message>".
#[no_mangle]
pub unsafe extern "C" fn fogu_http_verifies(message: Str) -> i64 {
    verifies(key(), bytes(message)).into()
}

/// Without what looks like a seal: a courtesy, so that a body made from `err.message` is not cluttered with it.
/// It is not what keeps errors private, which the MAC does.
pub(super) fn without_seal(text: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let looks = |at: &[u8]| {
        at.len() >= SEAL && at.starts_with(SEAL_START) && at[SEAL - 1] == SEAL_END
            && at[SEAL_START.len()..SEAL - 1].iter().all(|c| c.is_ascii_hexdigit())
    };
    if !text.windows(SEAL_START.len()).any(|w| w == SEAL_START) {
        return text.into();
    }
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if looks(&text[i..]) {
            i += SEAL;
        } else {
            out.push(text[i]);
            i += 1;
        }
    }
    out.into()
}

/// Of a message in the log, at most this; then how much was left out.
const LOGGED: usize = 4096;

/// An error for the log of the server, on one line: a problem whose seal verifies is shown as "problem: " and
/// its text, and any other error as "error: " and its text, which may say anything, also "problem: ". Both
/// with the control characters escaped (also those of Unicode: C1, U+2028, U+2029, and the format characters
/// that reorder or hide text: U+200B..U+200F, U+202A..U+202E, U+2060..U+2069, U+FEFF), so that a request can
/// neither write lines of its own there, nor hide or move what is around it, nor pass for a verified problem.
fn logged(key: Option<&[u8; 32]>, message: &[u8], out: &mut Vec<u8>) {
    out.clear();
    let mut text = message;
    if verifies(key, message) {
        out.extend_from_slice(b"problem: ");
        text = &message[SEAL..];
    } else {
        out.extend_from_slice(b"error: ");
    }
    let mut end = text.len().min(LOGGED);
    while end < text.len() && end > 0 && text[end] & 0xC0 == 0x80 {
        end -= 1;
    }
    let shown = String::from_utf8_lossy(&text[..end]);
    for c in shown.chars() {
        match c {
            '\n' => out.extend_from_slice(b"\\n"),
            '\r' => out.extend_from_slice(b"\\r"),
            '\t' => out.extend_from_slice(b"\\t"),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\0'..='\x1f'
            | '\x7f'..='\u{9f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}' => {
                out.extend_from_slice(format!("\\u{{{:x}}}", c as u32).as_bytes())
            }
            c => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    if end < text.len() {
        out.extend_from_slice(format!("…({} bytes more)", text.len() - end).as_bytes());
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_http_logged(message: Str) -> Str {
    logged(key(), bytes(message), &mut OUT_LOG.get().0);
    OUT_LOG.get().pointer()
}
per_thread! { static OUT_LOG: Buffer = Buffer::new(); }

// ---- the servers of the program: what their connections, on any core, have in common ----

struct Server {
    closed: AtomicBool,
    /// Answers that are being made.
    busy: AtomicI64,
}
static SERVERS: RwLock<Vec<Server>> = RwLock::new(Vec::new());

fn with_server<T>(id: i64, f: impl FnOnce(&Server) -> T) -> T {
    f(&SERVERS.read().unwrap_or_else(|e| e.into_inner())[id as usize])
}
/// Its number, from 0.
#[no_mangle]
pub extern "C" fn fogu_http_server() -> i64 {
    let mut all = SERVERS.write().unwrap_or_else(|e| e.into_inner());
    all.push(Server { closed: AtomicBool::new(false), busy: AtomicI64::new(0) });
    all.len() as i64 - 1
}
#[no_mangle]
pub extern "C" fn fogu_http_close(server: i64, closed: i64) {
    with_server(server, |s| s.closed.store(closed != 0, SeqCst));
}
#[no_mangle]
pub extern "C" fn fogu_http_is_closed(server: i64) -> i64 {
    with_server(server, |s| s.closed.load(SeqCst)).into()
}
/// Changes how many answers are being made, and says how many there are.
#[no_mangle]
pub extern "C" fn fogu_http_busy(server: i64, by: i64) -> i64 {
    with_server(server, |s| s.busy.fetch_add(by, SeqCst) + by)
}

// ---- addresses ----

#[derive(Debug, PartialEq)]
struct Url {
    secure: bool,
    /// As in `Host`: without the port, if it is the one of the scheme.
    host: String,
    address: String,
    target: String,
}

/// The address as an error shows it: without the user and the password. Everything up to the last `@` goes, as
/// the password can have `/`, `?` and `#`.
fn shown_url(url: &str) -> String {
    let from = url.find("://").map_or(0, |n| n + 3);
    match url[from..].rfind('@') {
        Some(at) => format!("{}***{}", &url[..from], &url[from + at..]),
        None => url.to_string(),
    }
}

fn parse_url(url: &str) -> Result<Url, String> {
    let wrong = |why: &str| Err(format!("{:?}: {why}", shown_url(url)));
    if !url.bytes().all(|c| c.is_ascii_graphic()) {
        return wrong("an address has no spaces or accents: encode them, as %20");
    }
    let Some((scheme, rest)) = url.split_once("://") else { return wrong("an address begins with http:// or https://") };
    let secure = scheme.eq_ignore_ascii_case("https");
    if !secure && !scheme.eq_ignore_ascii_case("http") {
        return wrong("an address begins with http:// or https://");
    }
    let usual = if secure { "443" } else { "80" };
    let rest = rest.split('#').next().unwrap_or_default();
    let n = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, target) = rest.split_at(n);
    if authority.contains('@') {
        return wrong("the user and password do not go in the address");
    }
    let (name, port) = match authority.rfind(':').filter(|n| !authority[*n..].contains(']')) {
        Some(n) => (&authority[..n], &authority[n + 1..]),
        None => (authority, usual),
    };
    let port = match port {
        "" => usual,
        p => p,
    };
    let inside = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).unwrap_or(name);
    let valid = |c: u8| c.is_ascii_alphanumeric() || b"-._".contains(&c) || (c == b':' && inside != name);
    if inside.is_empty() || !inside.bytes().all(valid) || number(port.as_bytes()).is_none_or(|p| p > 65535) {
        return wrong("the host is not valid");
    }
    let host = if port == usual { name.to_string() } else { format!("{name}:{port}") };
    let target = if target.starts_with('/') { target.to_string() } else { format!("/{target}") };
    Ok(Url { secure, host, address: format!("{name}:{port}"), target })
}

/// `to` as a page at `url` would mean it: an address, `//host/a`, `/a`, `a`, `../a` or `?a`.
fn join_url(url: &str, to: &str) -> String {
    let scheme_end = to.find(':').filter(|n| to[..*n].bytes().all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(&c)));
    if scheme_end.is_some_and(|n| n > 0) {
        return to.to_string();
    }
    if to.starts_with("//") {
        let scheme = url.split_once("://").map_or("http", |u| u.0);
        return format!("{scheme}:{to}");
    }
    let to = to.split('#').next().unwrap_or_default();
    let start = url.find("://").map_or(0, |n| n + 3);
    let n = url[start..].find(['/', '?', '#']).map_or(url.len(), |n| start + n);
    let (origin, rest) = url.split_at(n);
    let rest = rest.split('#').next().unwrap_or_default();
    let path = rest.split('?').next().unwrap_or_default();
    if to.is_empty() {
        return format!("{origin}{rest}");
    }
    if to.starts_with('?') {
        return format!("{origin}{path}{to}");
    }
    let (to_path, query) = to.find('?').map_or((to, ""), |n| to.split_at(n));
    let whole = if to_path.starts_with('/') { to_path.to_string() } else { format!("{}/{to_path}", path.rsplit_once('/').map_or("", |p| p.0)) };
    let mut parts: Vec<&str> = Vec::new();
    let all: Vec<&str> = whole.split('/').skip(1).collect();
    for (i, part) in all.iter().enumerate() {
        match *part {
            "." | ".." => {
                if *part == ".." {
                    parts.pop();
                }
                if i + 1 == all.len() {
                    parts.push("");
                }
            }
            p => parts.push(p),
        }
    }
    format!("{origin}/{}{query}", parts.join("/"))
}

fn give(items: impl IntoIterator<Item = String>) -> i64 {
    *unsafe { ITEMS.get() } = items.into_iter().map(|t| Buffer(t.into_bytes())).collect();
    1
}

/// The items are the `Host`, the address to connect to, the path with the query, and "tls" if it is https.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_url(url: Str) -> i64 {
    match parse_url(&String::from_utf8_lossy(bytes(url))) {
        Ok(u) => give([u.host, u.address, u.target, if u.secure { "tls".into() } else { String::new() }]),
        Err(why) => problem(Fail { status: 0, why }),
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_http_join(url: Str, to: Str) {
    give([join_url(&String::from_utf8_lossy(bytes(url)), &String::from_utf8_lossy(bytes(to)))]);
}

/// `%20` is a space, and in a form `+` also. `None` if it is not text.
fn decode(b: &[u8], form: bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        out.push(match b[i] {
            b'%' => {
                let digit = |n: usize| b.get(n).and_then(|c| (*c as char).to_digit(16));
                let c = (digit(i + 1)? * 16 + digit(i + 2)?) as u8;
                i += 2;
                c
            }
            b'+' if form => b' ',
            c => c,
        });
        i += 1;
    }
    (!out.contains(&0) && std::str::from_utf8(&out).is_ok()).then_some(out)
}

/// The path as everyone has to see it: decoded once, with no empty parts, `.` or `..`.
fn clean_path(path: &[u8]) -> Done<Vec<u8>> {
    if path == b"*" {
        return Ok(path.to_vec());
    }
    let mut parts: Vec<Vec<u8>> = Vec::new();
    for part in path.split(|c| *c == b'/') {
        let part = decode(part, false).filter(|p| !p.iter().any(|c| c.is_ascii_control() || b"/\\".contains(c)));
        let Some(part) = part else { return bad("the path is not valid") };
        match &part[..] {
            b"" | b"." => {}
            b".." => {
                if parts.pop().is_none() {
                    return bad("the path is not valid");
                }
            }
            _ => parts.push(part),
        }
    }
    let mut out = b"/".to_vec();
    out.extend(parts.join(&b'/'));
    if path.ends_with(b"/") && out.len() > 1 {
        out.push(b'/');
    }
    Ok(out)
}

/// `a=1&b=2`, the name and the value of each one. What is badly encoded stays as it came.
fn pairs(form: &[u8]) -> Vec<Buffer> {
    let text = |b: &[u8]| Buffer(decode(b, true).unwrap_or_else(|| b.to_vec()));
    let all = form.split(|c| *c == b'&').filter(|p| !p.is_empty());
    all.flat_map(|p| {
        let n = p.iter().position(|c| *c == b'=');
        [text(&p[..n.unwrap_or(p.len())]), text(n.map_or(b"", |n| &p[n + 1..]))]
    })
    .collect()
}

/// The items are the path and the pairs of the query.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_target(target: Str) -> i64 {
    let target = bytes(target);
    let n = target.iter().position(|c| *c == b'?').unwrap_or(target.len());
    match clean_path(&target[..n]) {
        Ok(path) => {
            let mut items = vec![Buffer(path)];
            items.extend(pairs(target.get(n + 1..).unwrap_or_default()));
            *ITEMS.get() = items;
            1
        }
        Err(e) => problem(e),
    }
}

/// The items are the pairs of a form.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_form(text: Str) {
    let items = pairs(bytes(text));
    *ITEMS.get() = items;
}

/// For one part of a path or of a query: all but letters, digits and `-._~` becomes `%XX`.
#[no_mangle]
pub unsafe extern "C" fn fogu_http_encode(text: Str) {
    let mut out = String::new();
    for c in bytes(text) {
        if c.is_ascii_alphanumeric() || b"-._~".contains(c) { out.push(*c as char) } else { out += &format!("%{c:02X}") }
    }
    give([out]);
}

#[cfg(test)]
mod tests {
    #[test]
    fn seal() {
        // RFC 4231, test case 2, with the key padded with zeros as HMAC does
        let mut jefe = [0u8; 32];
        jefe[..4].copy_from_slice(b"Jefe");
        let hex: String = super::mac(&jefe, b"what do ya want for nothing?").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");

        let quiet = |line: &str| panic!("{line}");
        let key = super::made_key(getrandom::fill, quiet).unwrap();
        let other = super::made_key(getrandom::fill, quiet).unwrap();
        assert_ne!(key, other);
        let message = super::sealed(Some(&key), b"404: no such user");
        assert_eq!(message.len(), super::SEAL + 17);
        assert!(super::verifies(Some(&key), &message));
        // any single bit changed, in the seal, the status or the text, does not verify
        for i in 0..message.len() {
            for bit in 0..8 {
                let mut changed = message.clone();
                changed[i] ^= 1 << bit;
                assert!(!super::verifies(Some(&key), &changed), "byte {i}, bit {bit}");
            }
        }
        assert!(!super::verifies(Some(&other), &message));
        let mut longer = message.clone();
        longer.push(b'!');
        assert!(!super::verifies(Some(&key), &longer));
        assert!(!super::verifies(Some(&key), &message[..message.len() - 1]));
        assert!(!super::verifies(Some(&key), b"\x01http\x01404: x"));
        assert!(!super::verifies(Some(&key), b"404: x"));
        // without a key nothing is sealed, and nothing verifies
        let mut said = String::new();
        assert!(super::made_key(|_| Err(getrandom::Error::UNSUPPORTED), |line| said.push_str(line)).is_none());
        assert_eq!(said, super::NO_KEY);
        // and the log is told once in a process, not at each problem
        let lock = std::sync::OnceLock::new();
        let mut said = 0;
        for _ in 0..3 {
            assert!(super::key_in(&lock, |_| Err(getrandom::Error::UNSUPPORTED), |_| said += 1).is_none());
        }
        assert_eq!(said, 1);
        assert_eq!(super::sealed(None, b"404: x"), b"404: x");
        assert!(!super::verifies(None, &message));

        // the courtesy in bodies
        let body = [&b"a"[..], &message, b"b"].concat();
        assert_eq!(&super::without_seal(&body)[..], b"a404: no such userb");
        assert_eq!(&super::without_seal(b"\x01http\x01404: x")[..], b"\x01http\x01404: x");

        // the log
        let mut out = Vec::new();
        super::logged(Some(&key), &message, &mut out);
        assert_eq!(out, b"problem: 404: no such user");
        let lookalike = [&b"\x01http:"[..], &[b'0'; 64], b"\x01404: x"].concat();
        super::logged(Some(&key), &lookalike, &mut out);
        assert_eq!(out, [&b"error: \\u{1}http:"[..], &[b'0'; 64], b"\\u{1}404: x"].concat());
        // a text that says it is a problem is not shown as one
        super::logged(Some(&key), b"problem: 404: x", &mut out);
        assert_eq!(out, b"error: problem: 404: x");
        super::logged(None, &message, &mut out);
        assert!(out.starts_with(b"error: \\u{1}http:"));
        super::logged(Some(&key), "a\nb\\c\x7f\u{85}\u{9b}\u{2028}\u{2029}é".as_bytes(), &mut out);
        assert_eq!(std::str::from_utf8(&out).unwrap(), "error: a\\nb\\\\c\\u{7f}\\u{85}\\u{9b}\\u{2028}\\u{2029}é");
        // the format characters, at both ends of each range, and those next to them that are kept
        let format = "\u{200a}\u{200b}\u{200f}\u{2010}\u{202a}\u{202e}\u{202f}\u{205f}\u{2060}\u{2069}\u{206a}\u{feff}";
        super::logged(Some(&key), format.as_bytes(), &mut out);
        assert_eq!(
            std::str::from_utf8(&out).unwrap(),
            "error: \u{200a}\\u{200b}\\u{200f}\u{2010}\\u{202a}\\u{202e}\u{202f}\u{205f}\\u{2060}\\u{2069}\u{206a}\\u{feff}"
        );
        let sealed_format = super::sealed(Some(&key), "404: a\u{202e}b".as_bytes());
        super::logged(Some(&key), &sealed_format, &mut out);
        assert_eq!(std::str::from_utf8(&out).unwrap(), "problem: 404: a\\u{202e}b");
        super::logged(Some(&key), "é".repeat(3000).as_bytes(), &mut out);
        assert_eq!(std::str::from_utf8(&out).unwrap(), "error: ".to_string() + &"é".repeat(2048) + "…(1904 bytes more)");
    }

    /// A thread does not keep the room of one huge problem for all the others.
    #[test]
    fn seal_room() {
        let huge = std::ffi::CString::new(format!("404: {}", "x".repeat(1 << 20))).unwrap();
        let small = std::ffi::CString::new("404: x").unwrap();
        unsafe {
            super::fogu_http_seal(huge.as_ptr());
            assert!(super::SEALED.get().0.capacity() > 1 << 20);
            let text = super::fogu_http_seal(small.as_ptr());
            assert!(std::ffi::CStr::from_ptr(text).to_bytes().ends_with(b"404: x"));
            assert!(super::SEALED.get().0.capacity() <= super::KEPT);
        }
    }

    use super::*;

    /// It gives `step` bytes each time.
    struct Drip {
        coming: Vec<u8>,
        held: Vec<u8>,
        step: usize,
        went_on: usize,
    }
    impl Source for Drip {
        fn held(&mut self) -> Done<&mut Vec<u8>> {
            Ok(&mut self.held)
        }
        fn more(&mut self) -> Done<bool> {
            let n = self.step.min(self.coming.len());
            self.held.extend(self.coming.drain(..n));
            Ok(n > 0)
        }
        fn go_on(&mut self) -> Done<()> {
            self.went_on += 1;
            Ok(())
        }
    }
    fn drip(text: &str, step: usize) -> Drip {
        Drip { coming: text.as_bytes().to_vec(), held: Vec::new(), step, went_on: 0 }
    }

    /// However the bytes arrive, the result is the same.
    fn each_step(text: &str, kind: Kind, check: impl Fn(Done<Option<Message>>, &mut Drip)) {
        for step in [1, 2, 3, 7, 1 << 20] {
            let mut s = drip(text, step);
            let m = read_message(&mut s, kind, 1000);
            check(m, &mut s);
        }
    }
    fn body_of(text: &str, kind: Kind) -> String {
        let mut s = drip(text, 5);
        String::from_utf8(read_message(&mut s, kind, 1000).unwrap().unwrap().body).unwrap()
    }
    fn status_of(text: &str) -> i64 {
        let mut status = None;
        for step in [1, 4, 1 << 20] {
            let e = read_message(&mut drip(text, step), Kind::Request, 1000).expect_err(text);
            assert!(status.is_none_or(|s| s == e.status), "{text:?}");
            status = Some(e.status);
        }
        status.unwrap()
    }

    #[test]
    fn requests_one_after_the_other() {
        let text = "\r\nPOST /a?b=1 HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\nX-Y:  z \t\r\n\r\nhelloGET / HTTP/1.1\r\nhost:x\r\nConnection: Foo, Close\r\n\r\n";
        each_step(text, Kind::Request, |m, s| {
            let m = m.unwrap().unwrap();
            assert_eq!(m.line, [b"POST".to_vec(), b"/a?b=1".to_vec(), b"HTTP/1.1".to_vec()]);
            assert_eq!((&m.body[..], m.persistent), (&b"hello"[..], true));
            assert_eq!(m.headers[2], (b"x-y".to_vec(), b"z".to_vec()));
            let m = read_message(s, Kind::Request, 1000).unwrap().unwrap();
            assert_eq!((&m.line[0][..], m.persistent), (&b"GET"[..], false));
            assert!(read_message(s, Kind::Request, 1000).unwrap().is_none());
        });
    }

    #[test]
    fn bodies_in_parts() {
        let text = "POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: Chunked\r\nExpect: 100-continue\r\n\r\n4;a=b\r\nWiki\r\n5 \r\npedia\r\n0\r\nTrailer: 1\r\n\r\nrest";
        each_step(text, Kind::Request, |m, s| {
            assert_eq!(m.unwrap().unwrap().body, b"Wikipedia");
            assert!([&s.held[..], &s.coming[..]].concat() == b"rest");
        });
        assert_eq!(drip_goes_on(text), 1);
        assert_eq!(drip_goes_on(&text.replace("Expect", "Other")), 0);
    }
    fn drip_goes_on(text: &str) -> usize {
        // the body only comes after it is asked for
        let head = text.find("\r\n\r\n").unwrap() + 4;
        let mut s = drip(text, head);
        read_message(&mut s, Kind::Request, 1000).unwrap();
        s.went_on
    }

    #[test]
    fn answers() {
        assert_eq!(body_of("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi", Kind::Response), "hi");
        assert_eq!(body_of("HTTP/1.0 200\r\n\r\nto the end", Kind::Response), "to the end");
        assert_eq!(body_of("HTTP/1.1 204 No Content\r\nContent-Length: 9\r\n\r\n", Kind::Response), "");
        assert_eq!(body_of("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n", Kind::Head), "");
        for text in ["HTTP/2 200 OK\r\n\r\n", "HTTP/1.1 20 OK\r\n\r\n", "HTTP/1.1 2000\r\n\r\n", "hello\r\n\r\n", "HTTP/1.1 101 x\r\n\r\n"] {
            assert!(read_message(&mut drip(text, 3), Kind::Response, 1000).is_err(), "{text:?}");
        }
        // cut in the middle
        for text in ["HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nhi", "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n", "HTTP/1.1 200"] {
            assert!(read_message(&mut drip(text, 3), Kind::Response, 1000).is_err(), "{text:?}");
        }
    }

    /// What another server could read in another way.
    #[test]
    fn refuses_what_is_ambiguous() {
        let with = |headers: &str| status_of(&format!("POST / HTTP/1.1\r\nHost: x\r\n{headers}\r\n\r\n0\r\n\r\n"));
        for (headers, status) in [
            ("Content-Length: 5\r\nTransfer-Encoding: chunked", 400),
            ("Content-Length: 5\r\nContent-Length: 5", 400),
            ("Content-Length: +5", 400),
            ("Content-Length: 5, 5", 400),
            ("Content-Length:", 400),
            ("Content-Length: 99999999999999999999", 400),
            ("Content-Length: 1001", 413),
            ("Transfer-Encoding: gzip, chunked", 501),
            ("Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked", 501),
            ("Transfer-Encoding : chunked", 400),
            (" Content-Length: 5", 400),
            ("A: b\r\n c", 400),
            ("A: b\nc: d", 400),
            ("A: b\rc: d", 400),
            ("A: \x01", 400),
            ("no colon", 400),
            ("Host: y", 400),
        ] {
            assert_eq!(with(headers), status, "{headers:?}");
        }
        for (text, status) in [
            ("GET / HTTP/1.1\r\n\r\n", 400),
            ("GET  / HTTP/1.1\r\nHost: x\r\n\r\n", 400),
            ("GET /a b HTTP/1.1\r\nHost: x\r\n\r\n", 400),
            ("GET x HTTP/1.1\r\nHost: x\r\n\r\n", 400),
            ("G(T / HTTP/1.1\r\nHost: x\r\n\r\n", 400),
            ("GET / HTTP/2.0\r\nHost: x\r\n\r\n", 505),
            ("GET / HTTP/1.1\nHost: x\n\n", 400),
            ("POST / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n", 400),
        ] {
            assert_eq!(status_of(text), status, "{text:?}");
        }
        let chunked = |body: &str| status_of(&format!("POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n{body}"));
        for (body, status) in [
            ("5\r\nhelloo\r\n0\r\n\r\n", 400), ("\r\n\r\n", 400), ("x\r\n", 400), ("-1\r\n", 400), ("0x1\r\na\r\n", 400), ("1\na\r\n", 400),
            ("3e9\r\n", 413), ("ffffffffffffffff\r\n", 400), ("fffffffffffffff\r\n", 413),
        ] {
            assert_eq!(chunked(body), status, "{body:?}");
        }
    }

    #[test]
    fn limits() {
        assert_eq!(status_of(&format!("GET /{} HTTP/1.1\r\nHost: x\r\n\r\n", "a".repeat(LONGEST_HEAD + 10))), 431);
        assert_eq!(status_of(&format!("GET / HTTP/1.1\r\nHost: x\r\n{}\r\n", "a: b\r\n".repeat(MOST_HEADERS))), 431);
        // how TLS begins
        assert_eq!(status_of("\x16\x03\x01"), 400);
        // one that never ends
        assert_eq!(status_of(&"a".repeat(LONGEST_HEAD + 1)), 431);
    }

    #[test]
    fn urls() {
        let url = |text: &str| parse_url(text).map(|u| [if u.secure { "tls " } else { "" }, &[u.host, u.address, u.target].join(" ")].concat());
        for (text, expected) in [
            ("http://a.b", "a.b a.b:80 /"),
            ("HTTP://a:80/x?y#z", "a a:80 /x?y"),
            ("http://a:8080?q=1", "a:8080 a:8080 /?q=1"),
            ("http://[::1]:90/", "[::1]:90 [::1]:90 /"),
            ("http://[::1]/", "[::1] [::1]:80 /"),
            ("https://a", "tls a a:443 /"),
            ("HTTPS://a:443/b", "tls a a:443 /b"),
            ("https://a:80", "tls a:80 a:80 /"),
            ("http://a:443", "a:443 a:443 /"),
        ] {
            assert_eq!(url(text).unwrap(), expected);
        }
        for text in ["a.b", "ftp://a", "http://", "http://u:p@a/", "http://a b/", "http://a:x/", "http://a:70000/", "http://a/\r\nX: y", "http://a:b:1/"] {
            assert!(url(text).is_err(), "{text:?}");
        }
        assert_eq!(parse_url("https://u:secret@a/x").unwrap_err(), "\"https://***@a/x\": the user and password do not go in the address");
        assert_eq!(parse_url("u:secret@a b").unwrap_err(), "\"***@a b\": an address has no spaces or accents: encode them, as %20");
        for text in ["https://u:pa/secret@a/", "https://u:pa?secret@a/", "https://u:pa#secret@a/", "https://é:pa/sécret@a/x", "https://u:a@b@c/"] {
            let why = parse_url(text).unwrap_err();
            assert!(why.starts_with("\"https://***@") && !why.contains("secret"), "{why}");
        }
        for (to, expected) in [
            ("http://c/d", "http://c/d"), ("//c/d", "http://c/d"), ("/d", "http://a:1/d"), ("d?e", "http://a:1/b/d?e"),
            ("../d", "http://a:1/d"), ("../../../d", "http://a:1/d"), ("..", "http://a:1/"), ("./", "http://a:1/b/"), ("?x", "http://a:1/b/c?x"), ("#f", "http://a:1/b/c?q"),
        ] {
            assert_eq!(join_url("http://a:1/b/c?q#f", to), expected, "{to}");
        }
        assert_eq!(join_url("http://a", "b"), "http://a/b");
        assert_eq!(join_url("https://a/b", "//c/d"), "https://c/d");
    }

    #[test]
    fn paths_and_queries() {
        for (path, expected) in [("/", "/"), ("//a/./b//", "/a/b/"), ("/a/../b", "/b"), ("/a%20b/%C3%A1+", "/a b/á+"), ("*", "*"), ("/a/..", "/")] {
            assert_eq!(clean_path(path.as_bytes()).unwrap(), expected.as_bytes());
        }
        for path in ["/..", "/a/../../b", "/%2e%2e/a", "/a%2fb", "/a%5Cb", "/a\\b", "/%0a", "/%00", "/%", "/%ff"] {
            assert!(clean_path(path.as_bytes()).is_err(), "{path}");
        }
        let all: Vec<Vec<u8>> = pairs(b"a=1&b=x+y%26&&c&d=100%&=e=f").into_iter().map(|b| b.0).collect();
        assert_eq!(all, ["a", "1", "b", "x y&", "c", "", "d", "100%", "", "e=f"].map(|t| t.as_bytes().to_vec()));
    }

    #[test]
    fn percent() {
        assert_eq!(decode(b"a%20b+%C3%A1", true).unwrap(), "a b á".as_bytes());
        assert_eq!(decode(b"a+b", false).unwrap(), b"a+b");
        for text in [&b"%"[..], b"%2", b"%zz", b"%00", b"%ff", b"%+1"] {
            assert!(decode(text, true).is_none());
        }
    }
}
