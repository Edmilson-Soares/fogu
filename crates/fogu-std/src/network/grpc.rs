//! `fogu:grpc`: messages with their length, over the streams of HTTP/2 (`http2.rs`), and the status at their end.

use super::http2::{self, Inside, Session, Why, CANCEL, REFUSED};
use super::{http, net};
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::bytes::{new as new_bytes, view};
use crate::runtime::text::{bytes, Str};
use std::time::{Duration, Instant};

type Header = (Vec<u8>, Vec<u8>);

const OK: i64 = 0;
const CANCELLED: i64 = 1;
const UNKNOWN: i64 = 2;
const DEADLINE: i64 = 4;
const EXHAUSTED: i64 = 8;
const UNIMPLEMENTED: i64 = 12;
const INTERNAL: i64 = 13;
const UNAVAILABLE: i64 = 14;

// What the module copies right after the call: a message, or the status of the end.
per_thread! { static MESSAGE: Buffer = Buffer::new(); }
per_thread! { static CODE: i64 = 0; }

struct Status(i64, String);
fn fail<T>(code: i64, why: &str) -> Result<T, Status> {
    Err(Status(code, why.into()))
}
fn status_of(why: Why) -> Status {
    let code = match &why {
        Why::Late => DEADLINE,
        Why::Gone(_) => UNAVAILABLE,
        Why::Reset(r) if r.code == REFUSED => UNAVAILABLE,
        Why::Reset(r) if r.code == CANCEL => CANCELLED,
        Why::Reset(_) => INTERNAL,
    };
    Status(code, if code == DEADLINE { "the time ended".into() } else { why.text() })
}

unsafe fn tell(done: Result<i64, Status>) -> i64 {
    done.unwrap_or_else(|Status(code, why)| {
        *CODE.get() = code;
        MESSAGE.get().set(why);
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn fogu_grpc_text() -> Str {
    MESSAGE.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_grpc_data() -> i64 {
    new_bytes(&MESSAGE.get().0)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_grpc_code() -> i64 {
    *CODE.get()
}

fn session(id: i64) -> Result<std::sync::Arc<Session>, Status> {
    http2::session(id).ok_or(Status(UNAVAILABLE, "the connection is closed".into()))
}
/// `until`: a moment of `fogu_grpc_until`, or 0.
fn moment(until: i64) -> Option<Instant> {
    (until > 0).then(|| Instant::now() + Duration::from_millis((until - now()).max(0) as u64))
}
fn now() -> i64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as i64 + 1
}
/// The moment that is `ms` from now, for all that a call does; 0 if there is no limit.
#[no_mangle]
pub extern "C" fn fogu_grpc_until(ms: i64) -> i64 {
    if ms > 0 { now().saturating_add(ms) } else { 0 }
}

/// The connection speaks HTTP/2 from here on. `most` is for each message.
#[no_mangle]
pub extern "C" fn fogu_grpc_start(id: i64, server: i64, most: i64) {
    http2::start(id, server != 0, true, (most.max(0) as usize).saturating_add(5));
}

/// As much as the header of the time can say: "50m" are 50 milliseconds.
fn written_time(ms: i64) -> String {
    if ms < 100_000_000 { format!("{ms}m") } else { format!("{}S", (ms / 1000).min(99_999_999)) }
}
fn read_time(text: &[u8]) -> Option<i64> {
    let (unit, digits) = text.split_last()?;
    let n = Some(digits).filter(|d| d.len() <= 8).and_then(http::number)? as i64;
    Some(match unit {
        b'H' => n * 3_600_000,
        b'M' => n * 60_000,
        b'S' => n * 1000,
        b'm' => n,
        b'u' => n / 1000,
        b'n' => n / 1_000_000,
        _ => return None,
    })
}

/// A call to `path`, with the headers that `fogu_http_header` wrote: the number of its stream.
#[no_mangle]
pub unsafe extern "C" fn fogu_grpc_open(id: i64, host: Str, path: Str, secure: i64, until: i64) -> i64 {
    let out = http::take_out();
    net::count_operation();
    let mut headers: Vec<Header> = vec![
        (b":method".to_vec(), b"POST".to_vec()),
        (b":scheme".to_vec(), if secure != 0 { &b"https"[..] } else { b"http" }.to_vec()),
        (b":path".to_vec(), bytes(path).to_vec()),
        (b":authority".to_vec(), bytes(host).to_vec()),
        (b"te".to_vec(), b"trailers".to_vec()),
        (b"content-type".to_vec(), b"application/grpc+proto".to_vec()),
        (b"user-agent".to_vec(), b"grpc-fogu".to_vec()),
    ];
    if until > 0 {
        headers.push((b"grpc-timeout".to_vec(), written_time((until - now()).max(1)).into_bytes()));
    }
    headers.extend(http2::written(&out, None).into_iter().filter(|h| !h.0.starts_with(b"grpc-") && h.0 != b"content-type" && h.0 != b"user-agent"));
    tell(session(id).and_then(|s| s.begin(&headers, false, false, moment(until)).map(i64::from).map_err(status_of)))
}

/// 1, or 0 and a status. It waits while the other side does not take what it was sent.
#[no_mangle]
pub unsafe extern "C" fn fogu_grpc_send(id: i64, stream: i64, data: i64, until: i64) -> i64 {
    net::count_operation();
    let data = view(data);
    let mut whole = Vec::with_capacity(data.len() + 5);
    whole.push(0);
    whole.extend_from_slice(&(data.len() as u32).to_be_bytes());
    whole.extend_from_slice(data);
    tell(session(id).and_then(|s| s.write(stream as u32, &whole, moment(until)).map(|()| 1).map_err(status_of)))
}
/// A client has nothing more to send.
#[no_mangle]
pub extern "C" fn fogu_grpc_finish(id: i64, stream: i64) {
    if let Some(s) = http2::session(id) {
        s.finish(stream as u32, None);
    }
}
/// A client does not want the rest, or has it all.
#[no_mangle]
pub extern "C" fn fogu_grpc_leave(id: i64, stream: i64) {
    if let Some(s) = http2::session(id) {
        s.let_go(stream as u32);
    }
}

fn header<'a>(all: &'a [Header], name: &[u8]) -> Option<&'a [u8]> {
    all.iter().find(|h| h.0 == name).map(|h| &h.1[..])
}

/// How a call ended for the client.
fn ended(headers: &[Header], trailers: &[Header]) -> Status {
    let said = header(trailers, b"grpc-status").or(header(headers, b"grpc-status"));
    let Some(code) = said else {
        let status = header(headers, b":status").and_then(http::number).unwrap_or(0);
        let code = match status {
            200 | 400 => INTERNAL,
            401 => 16,
            403 => 7,
            404 => UNIMPLEMENTED,
            429 | 502..=504 => UNAVAILABLE,
            _ => UNKNOWN,
        };
        return Status(code, format!("the server did not say how the call ended (HTTP {status})"));
    };
    let code = http::number(code).filter(|n| *n <= 16).map_or(UNKNOWN, |n| n as i64);
    let text = header(trailers, b"grpc-message").or(header(headers, b"grpc-message")).unwrap_or_default();
    Status(code, String::from_utf8_lossy(&decoded(text)).replace('\0', ""))
}

fn next(id: i64, stream: u32, most: usize, client: bool, until: i64) -> Result<Option<Vec<u8>>, Status> {
    let session = session(id)?;
    let found = session.until(moment(until), |st: &mut Inside| {
        let Some(s) = st.stream(stream) else { return Some(Ok(fail(CANCELLED, "the call ended"))) };
        let held = s.held();
        if let [flag, a, b, c, d, ..] = *held {
            let n = u32::from_be_bytes([a, b, c, d]) as usize;
            if flag != 0 {
                return Some(Ok(fail(UNIMPLEMENTED, "the message is compressed, which nobody asked for")));
            }
            if n > most {
                return Some(Ok(fail(EXHAUSTED, &format!("the message has more than {most} bytes"))));
            }
            if let Some(data) = held.get(5..5 + n) {
                let data = data.to_vec();
                s.take(5 + n);
                st.took(stream);
                return Some(Ok(Ok(Some(data))));
            }
        }
        // a server can end a call before it has all of it: the status is there
        if s.ended {
            if !s.held().is_empty() {
                return Some(Ok(fail(INTERNAL, "the message ends before its time")));
            }
            return Some(Ok(match ended(&s.headers, &s.trailers) {
                _ if !client => Ok(None),
                Status(OK, _) => Ok(None),
                status => Err(status),
            }));
        }
        s.reset.clone().map(|r| Err(Why::Reset(r)))
    });
    found.map_err(status_of)?
}
/// The next message: 1 and it is in `fogu_grpc_data`, 2 at the end, or 0 and a status. `client`: the end has one.
#[no_mangle]
pub unsafe extern "C" fn fogu_grpc_next(id: i64, stream: i64, most: i64, client: i64, until: i64) -> i64 {
    net::count_operation();
    match next(id, stream as u32, most.max(0) as usize, client != 0, until) {
        Ok(None) => 2,
        Ok(Some(data)) => {
            MESSAGE.get().set(data);
            1
        }
        Err(status) => tell(Err(status)),
    }
}

// ---- server ----

/// The next call: its stream, or 0 if there will be no more. Its path and headers are as those of `fogu_http_read`,
/// and its limit, in milliseconds or 0, is in `fogu_grpc_code`.
#[no_mangle]
pub unsafe extern "C" fn fogu_grpc_accept(id: i64) -> i64 {
    let Some(session) = http2::session(id) else { return 0 };
    loop {
        let Some(stream) = session.next(None) else { return 0 };
        let taken = session.until(None, |st| {
            Some(Ok(st.stream(stream).map(|s| {
                s.keep();
                std::mem::take(&mut s.headers)
            })))
        });
        let Ok(Some(headers)) = taken else { continue };
        let good = header(&headers, b":method") == Some(b"POST") && header(&headers, b"content-type").is_some_and(|t| t.starts_with(b"application/grpc"));
        if !good {
            session.answer(stream, &[(b":status".to_vec(), b"415".to_vec())], true);
            session.let_go(stream);
            continue;
        }
        *CODE.get() = header(&headers, b"grpc-timeout").and_then(read_time).map_or(0, |n| n.max(1));
        let mut headers = headers.into_iter();
        let (method, path) = (headers.next().unwrap_or_default().1, headers.next().unwrap_or_default().1);
        http::give_message([method, path, b"HTTP/2".to_vec()], Vec::new(), headers.collect());
        return stream.into();
    }
}

fn first_headers() -> Vec<Header> {
    vec![(b":status".to_vec(), b"200".to_vec()), (b"content-type".to_vec(), b"application/grpc+proto".to_vec())]
}
/// Before the first message that a server sends.
#[no_mangle]
pub extern "C" fn fogu_grpc_answer(id: i64, stream: i64) {
    if let Some(s) = http2::session(id) {
        s.answer(stream as u32, &first_headers(), false);
    }
}
/// The end of a call, with its status. `answered`: there were messages before.
#[no_mangle]
pub unsafe extern "C" fn fogu_grpc_end(id: i64, stream: i64, answered: i64, code: i64, message: Str) {
    let Some(s) = http2::session(id) else { return };
    let mut last = vec![(b"grpc-status".to_vec(), code.to_string().into_bytes())];
    if !bytes(message).is_empty() {
        last.push((b"grpc-message".to_vec(), encoded(bytes(message))));
    }
    let stream = stream as u32;
    if answered != 0 {
        s.finish(stream, Some(last));
    } else {
        let mut all = first_headers();
        all.extend(last);
        s.answer(stream, &all, true);
    }
    s.let_go(stream);
}

/// What is not a visible character of ASCII goes as `%C3`.
fn encoded(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for c in text.iter().take(4096) {
        if (b' '..=b'~').contains(c) && *c != b'%' {
            out.push(*c);
        } else {
            out.extend_from_slice(format!("%{c:02X}").as_bytes());
        }
    }
    out
}
fn decoded(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let hex = text.get(i + 1..i + 3).filter(|_| text[i] == b'%').and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(text[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_texts() {
        for (text, ms) in [("50m", Some(50)), ("2S", Some(2000)), ("1H", Some(3_600_000)), ("5u", Some(0)), ("x", None), ("", None), ("123456789m", None)] {
            assert_eq!(read_time(text.as_bytes()), ms, "{text}");
        }
        assert_eq!(read_time(written_time(1 << 40).as_bytes()), Some(99_999_999_000));
        assert_eq!(encoded("a%ç\n".as_bytes()), b"a%25%C3%A7%0A");
        assert_eq!(decoded(b"a%25%C3%A7%0A%zz%"), "a%ç\n%zz%".as_bytes());
    }
}
