//! `fogu:websocket` (RFC 6455): its frames over a connection of `fogu:net`. One task reads, and any of them writes:
//! each frame leaves whole, even when several tasks write at the same time.

use super::{http, net};
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::bytes::{new as new_bytes, to_base64, view};
use crate::runtime::task;
use crate::runtime::text::{bytes, Str};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MORE: u8 = 0;
const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

/// Waiting to leave: with more, who writes waits.
const MOST_OUT: usize = 1 << 20;

// What the module copies right after the call: a message, or why there is none.
per_thread! { static MESSAGE: Buffer = Buffer::new(); }
per_thread! { static CODE: i64 = 0; }

struct Socket {
    /// The client hides what it sends, and the server does not.
    client: bool,
    state: Mutex<State>,
}
#[derive(Default)]
struct State {
    out: Vec<u8>,
    writing: bool,
    /// A task waits for the messages.
    reading: bool,
    /// We sent the close: nothing goes after it.
    closed: bool,
}
impl Socket {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// From here on the connection speaks WebSocket.
#[no_mangle]
pub extern "C" fn fogu_ws_start(id: i64, client: i64) {
    net::put_upper(id, Arc::new(Socket { client: client != 0, state: Mutex::default() }));
}

fn mask(data: &mut [u8], key: [u8; 4]) {
    data.iter_mut().zip(key.iter().cycle()).for_each(|(b, k)| *b ^= k);
}

fn frame(kind: u8, data: &[u8], client: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 14);
    let hidden = if client { 0x80 } else { 0 };
    out.push(0x80 | kind);
    match data.len() {
        n @ 0..=125 => out.push(hidden | n as u8),
        n @ 126..=65535 => {
            out.push(hidden | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(hidden | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    let mut key = [0; 4];
    if client {
        // without a random source it is hidden with zeros: the other side reads it all the same
        let _ = getrandom::fill(&mut key);
        out.extend_from_slice(&key);
    }
    let from = out.len();
    out.extend_from_slice(data);
    mask(&mut out[from..], key);
    out
}

fn send(id: i64, s: &Socket, kind: u8, data: &[u8]) -> Result<(), String> {
    let out = frame(kind, data, s.client);
    let mut st = s.lock();
    if st.closed {
        return Err("the connection is closed".into());
    }
    st.closed = kind == CLOSE;
    st.out.extend_from_slice(&out);
    // the task that is writing takes it; if there is too much, this one lets it work
    while st.writing {
        if st.out.len() <= MOST_OUT || kind >= CLOSE {
            return Ok(());
        }
        drop(st);
        unsafe { task::sleep(1) };
        st = s.lock();
    }
    st.writing = true;
    let mut done = Ok(());
    while !st.out.is_empty() && done.is_ok() {
        let out = std::mem::take(&mut st.out);
        drop(st);
        done = net::write(id, &out).map(|_| ()).map_err(|p| p.text);
        st = s.lock();
    }
    st.writing = false;
    st.closed |= done.is_err();
    done
}

/// `kind`: 1 text, 2 any bytes, 9 a ping. 0 and a problem if it is closed.
#[no_mangle]
pub unsafe extern "C" fn fogu_ws_send(id: i64, kind: i64, data: i64) -> i64 {
    net::count_operation();
    let Some(s) = net::upper::<Socket>(id) else { return tell("the connection is closed") };
    match send(id, &s, kind as u8, view(data)) {
        Ok(()) => 1,
        Err(why) => tell(&why),
    }
}
/// Ends it: the other side answers with its own.
#[no_mangle]
pub unsafe extern "C" fn fogu_ws_close(id: i64, code: i64, reason: Str) {
    if let Some(s) = net::upper::<Socket>(id) {
        let mut data = (code as u16).to_be_bytes().to_vec();
        let reason = bytes(reason);
        let mut n = reason.len().min(123);
        while n < reason.len() && reason[n] & 0xC0 == 0x80 {
            n -= 1;
        }
        data.extend_from_slice(&reason[..n]);
        let _ = send(id, &s, CLOSE, &data);
    }
}

fn tell(why: &str) -> i64 {
    unsafe { MESSAGE.get() }.set(why);
    0
}

/// Why it cannot go on, with the code that the other side receives.
struct Fail(u16, String);
fn wrong<T>(why: &str) -> Result<T, Fail> {
    Err(Fail(1002, why.into()))
}

struct Head {
    last: bool,
    kind: u8,
    key: Option<[u8; 4]>,
    /// Of the head, and of what comes after it.
    size: usize,
    length: usize,
}

/// `None` if it is not all there.
fn head(b: &[u8], from_client: bool, most: usize) -> Result<Option<Head>, Fail> {
    let [first, second, ..] = *b else { return Ok(None) };
    let (last, kind) = (first & 0x80 != 0, first & 15);
    if first & 0x70 != 0 || !matches!(kind, MORE | TEXT | BINARY | CLOSE | PING | PONG) {
        return wrong("a frame is not valid");
    }
    if (second & 0x80 != 0) != from_client {
        return wrong("what a client sends is hidden, and only that");
    }
    let (mut length, mut size) = (u64::from(second & 0x7F), 2);
    if kind >= CLOSE && (!last || length > 125) {
        return wrong("a frame is not valid");
    }
    if length >= 126 {
        let n = if length == 126 { 2 } else { 8 };
        let Some(all) = b.get(2..2 + n) else { return Ok(None) };
        length = all.iter().fold(0, |n, c| n << 8 | u64::from(*c));
        size += n;
        if length < if n == 2 { 126 } else { 65536 } || length >> 63 != 0 {
            return wrong("the length of a frame is not valid");
        }
    }
    if length > most as u64 {
        return Err(Fail(1009, format!("the message has more than {most} bytes")));
    }
    let mut key = None;
    if from_client {
        let Some(k) = b.get(size..size + 4) else { return Ok(None) };
        key = Some([k[0], k[1], k[2], k[3]]);
        size += 4;
    }
    Ok(Some(Head { last, kind, key, size, length: length as usize }))
}

enum Came {
    Text(Vec<u8>),
    Binary(Vec<u8>),
    Close(i64, Vec<u8>),
}

fn next(id: i64, s: &Socket, most: usize, deadline: Option<Instant>) -> Result<Came, Fail> {
    // the parts of a message, which stay with the connection if the time ends
    let mut message: Option<(u8, Vec<u8>)> = None;
    let gone = |p: net::Problem| Fail(0, p.text);
    let mut at = 0;
    loop {
        let found = net::with_held(id, |held| -> Result<Option<(bool, u8, Vec<u8>)>, Fail> {
            let Some(h) = head(&held[at..], !s.client, most)? else { return Ok(None) };
            let from = at + h.size;
            if held.len() < from + h.length {
                return Ok(None);
            }
            let mut data = held[from..from + h.length].to_vec();
            if let Some(key) = h.key {
                mask(&mut data, key);
            }
            if h.kind >= CLOSE {
                held.drain(at..from + h.length);
            } else {
                at = from + h.length;
            }
            Ok(Some((h.last, h.kind, data)))
        }).map_err(gone)??;
        let Some((last, kind, data)) = found else {
            let left = match deadline.map(|d| d.saturating_duration_since(Instant::now())) {
                Some(left) if left.is_zero() => return Err(Fail(0, "timed out".into())),
                left => left,
            };
            if !net::receive_within(id, left).map_err(gone)? {
                // without the frame that ends it
                return Ok(Came::Close(1006, Vec::new()));
            }
            continue;
        };
        match kind {
            PING => {
                let _ = send(id, s, PONG, &data);
                continue;
            }
            PONG => continue,
            CLOSE => {
                let code = match data[..] {
                    [] => 1005,
                    [_] => return wrong("a close is not valid"),
                    [a, b, ..] => i64::from(a) << 8 | i64::from(b),
                };
                if !(code == 1005 && data.is_empty()) && !matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999) {
                    return wrong("the code of a close is not valid");
                }
                let reason = data.get(2..).unwrap_or_default().to_vec();
                if std::str::from_utf8(&reason).is_err() {
                    return Err(Fail(1007, "a text is not UTF-8".into()));
                }
                let _ = send(id, s, CLOSE, &data[..data.len().min(2)]);
                return Ok(Came::Close(code, reason));
            }
            _ => {}
        }
        match &mut message {
            None if kind == MORE => return wrong("a message begins in the middle"),
            None => message = Some((kind, data)),
            Some(_) if kind != MORE => return wrong("a message begins inside another"),
            Some((_, all)) => {
                if all.len() + data.len() > most {
                    return Err(Fail(1009, format!("the message has more than {most} bytes")));
                }
                all.extend_from_slice(&data);
            }
        }
        if last {
            let _ = net::with_held(id, |held| drop(held.drain(..at.min(held.len()))));
            return match message.take() {
                Some((TEXT, all)) if std::str::from_utf8(&all).is_err() => Err(Fail(1007, "a text is not UTF-8".into())),
                Some((TEXT, all)) => Ok(Came::Text(all)),
                Some((_, all)) => Ok(Came::Binary(all)),
                None => wrong("a message begins in the middle"),
            };
        }
    }
}

/// The next message: 1 text, 2 any bytes, 3 the end, whose code is in `fogu_ws_code`, 4 if another task is
/// already here, and 0 a problem.
#[no_mangle]
pub extern "C" fn fogu_ws_next(id: i64, most: i64, ms: i64) -> i64 {
    net::count_operation();
    let Some(s) = net::upper::<Socket>(id) else { return tell("the connection is closed") };
    let deadline = (ms > 0).then(|| Instant::now() + Duration::from_millis(ms.min(1 << 40) as u64));
    if std::mem::replace(&mut s.lock().reading, true) {
        return 4;
    }
    let came = next(id, &s, most.max(0) as usize, deadline);
    s.lock().reading = false;
    let (kind, text) = match came {
        Ok(Came::Text(t)) => (1, t),
        Ok(Came::Binary(b)) => (2, b),
        Ok(Came::Close(code, reason)) => {
            unsafe { *CODE.get() = code };
            (3, reason)
        }
        Err(Fail(code, why)) => {
            if code != 0 {
                let _ = send(id, &s, CLOSE, &code.to_be_bytes());
            }
            unsafe { *CODE.get() = code.into() };
            (0, why.into_bytes())
        }
    };
    unsafe { MESSAGE.get() }.set(text);
    kind
}
#[no_mangle]
pub unsafe extern "C" fn fogu_ws_text() -> Str {
    MESSAGE.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_ws_data() -> i64 {
    new_bytes(&MESSAGE.get().0)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_ws_code() -> i64 {
    *CODE.get()
}

/// What proves that a server speaks it: the answer to `key`. Without a key, a new one.
#[no_mangle]
pub unsafe extern "C" fn fogu_ws_accept(key: Str) -> Str {
    use sha1::{Digest, Sha1};
    let key = bytes(key);
    let text = if key.is_empty() {
        let mut new = [0u8; 16];
        let _ = getrandom::fill(&mut new);
        to_base64(&new, false)
    } else {
        to_base64(&Sha1::new().chain_update(key).chain_update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").finalize(), false)
    };
    MESSAGE.get().set(text);
    MESSAGE.get().pointer()
}

/// The first answer of a server, whose status is given; 0 and a problem in `fogu_http_problem`.
#[no_mangle]
pub unsafe extern "C" fn fogu_ws_ask(id: i64, ms: i64) -> i64 {
    let mut out = http::take_out();
    out.extend_from_slice(b"connection: Upgrade\r\nupgrade: websocket\r\nsec-websocket-version: 13\r\n\r\n");
    if let Err(p) = net::write(id, &out) {
        return http::tell(0, &p.text);
    }
    http::read_upgrade(id, ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads() {
        let read = |b: &[u8], client| head(b, client, 1 << 20);
        for n in [0, 125, 126, 65535, 65536] {
            for client in [false, true] {
                let whole = frame(BINARY, &vec![7; n], client);
                let Ok(Some(h)) = read(&whole, client) else { panic!("{n}") };
                assert!(h.last && h.kind == BINARY && h.length == n && h.size + n == whole.len() && h.key.is_some() == client);
                assert!(matches!(read(&whole[..h.size - 1], client), Ok(None)));
                assert!(read(&whole, !client).is_err());
            }
        }
        // unknown bits and kinds, a long ping, a ping in parts, and lengths that are longer than they need
        for bad in [&[0xC1, 0][..], &[0x83, 0], &[0x89, 126, 0, 200], &[0x09, 0], &[0x82, 126, 0, 5], &[0x82, 127, 0, 0, 0, 0, 0, 0, 1, 0]] {
            assert!(read(bad, false).is_err(), "{bad:?}");
        }
        assert!(matches!(read(&[0x82, 127, 0, 0, 0, 1, 0, 0, 0, 0], false), Err(Fail(1009, _))));
    }
}
