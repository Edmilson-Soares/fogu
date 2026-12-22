//! The methods of text (`std/prelude.fg`). Positions are of characters.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};

per_thread! { static OUT: Buffer = Buffer::new(); }
per_thread! { static ITEMS: Vec<Buffer> = Vec::new(); }
per_thread! {
    /// Did the last `fogu_text_parse_*` fail? Its message is then in `OUT`.
    static FAILED: bool = false;
}

/// The text of a program comes from outside too, and may not be UTF-8.
fn text<'a>(s: Str) -> std::borrow::Cow<'a, str> {
    String::from_utf8_lossy(unsafe { bytes(s) })
}

fn out(text: impl AsRef<[u8]>) {
    unsafe { OUT.get() }.set(text)
}

fn items<T: AsRef<[u8]>>(parts: impl Iterator<Item = T>) -> i64 {
    let all = unsafe { ITEMS.get() };
    all.clear();
    all.extend(parts.map(|p| Buffer(p.as_ref().to_vec())));
    all.len() as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_text_out() -> Str {
    OUT.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_text_item(i: i64) -> Str {
    ITEMS.get()[i as usize].pointer()
}
#[no_mangle]
pub extern "C" fn fogu_text_case(s: Str, up: i64) {
    out(if up != 0 { text(s).to_uppercase() } else { text(s).to_lowercase() });
}
#[no_mangle]
pub extern "C" fn fogu_text_trim(s: Str, start: i64, end: i64) {
    let s = text(s);
    let s = if start != 0 { s.trim_start() } else { &s };
    out(if end != 0 { s.trim_end() } else { s });
}
#[no_mangle]
pub extern "C" fn fogu_text_split(s: Str, by: Str) -> i64 {
    let (s, by) = (text(s), text(by));
    if by.is_empty() {
        return items(s.chars().map(String::from));
    }
    items(s.split(&*by))
}
#[no_mangle]
pub extern "C" fn fogu_text_lines(s: Str) -> i64 {
    items(text(s).lines())
}
#[no_mangle]
pub extern "C" fn fogu_text_chars(s: Str) -> i64 {
    items(text(s).chars().map(String::from))
}

fn position(s: &str, at: Option<usize>) -> i64 {
    at.map_or(-1, |at| s[..at].chars().count() as i64)
}
#[no_mangle]
pub extern "C" fn fogu_text_find(s: Str, part: Str) -> i64 {
    let s = text(s);
    position(&s, s.find(&*text(part)))
}
#[no_mangle]
pub extern "C" fn fogu_text_find_last(s: Str, part: Str) -> i64 {
    let s = text(s);
    position(&s, s.rfind(&*text(part)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_text_starts(s: Str, part: Str) -> i64 {
    bytes(s).starts_with(bytes(part)).into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_text_ends(s: Str, part: Str) -> i64 {
    bytes(s).ends_with(bytes(part)).into()
}
#[no_mangle]
pub extern "C" fn fogu_text_replace(s: Str, old: Str, by: Str) {
    let (s, old) = (text(s), text(old));
    // nothing to look for
    out(if old.is_empty() { s.into_owned() } else { s.replace(&*old, &text(by)) });
}
#[no_mangle]
pub extern "C" fn fogu_text_repeat(s: Str, n: i64) {
    out(text(s).repeat(n.max(0) as usize));
}
#[no_mangle]
pub extern "C" fn fogu_text_slice(s: Str, from: i64, to: i64) {
    let s = text(s);
    let size = s.chars().count() as i64;
    let at = |i: i64| if i < 0 { i.saturating_add(size).max(0) } else { i.min(size) };
    let (from, to) = (at(from), at(to));
    out(s.chars().skip(from as usize).take((to - from).max(0) as usize).collect::<String>());
}
#[no_mangle]
pub extern "C" fn fogu_text_pad(s: Str, n: i64, by: Str, start: i64) {
    let (s, by) = (text(s), text(by));
    let missing = (n - s.chars().count() as i64).max(0) as usize;
    let fill: String = by.chars().cycle().take(missing).collect();
    out(if start != 0 { fill + &s } else { s.into_owned() + &fill });
}
#[no_mangle]
pub unsafe extern "C" fn fogu_text_begin() {
    OUT.get().0.clear();
}
#[no_mangle]
pub unsafe extern "C" fn fogu_text_add(s: Str) {
    OUT.get().add(bytes(s));
}

// `parseInt` and `parseFloat`: the whole text is the number, as Rust reads it, with no spaces around it.

/// For a message: at most 180 bytes, without cutting a character.
fn shown(s: &[u8]) -> &[u8] {
    let mut n = s.len().min(180);
    while n > 0 && n < s.len() && s[n] & 0xC0 == 0x80 {
        n -= 1;
    }
    &s[..n]
}

fn refuse(s: &[u8], to: &str, why: &str) {
    out([b"cannot convert '", shown(s), b"' to ", to.as_bytes(), why.as_bytes()].concat());
    unsafe { *FAILED.get() = true };
}

#[no_mangle]
pub unsafe extern "C" fn fogu_text_failed() -> i64 {
    std::mem::take(FAILED.get()).into()
}
/// The number, or 0 and the problem.
#[no_mangle]
pub unsafe extern "C" fn fogu_text_parse_int(s: Str) -> i64 {
    use std::num::IntErrorKind::{NegOverflow, PosOverflow};
    let s = bytes(s);
    *FAILED.get() = false;
    match std::str::from_utf8(s).map(str::parse::<i64>) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) if matches!(e.kind(), PosOverflow | NegOverflow) => {
            refuse(s, "int", ": out of range");
            0
        }
        _ => {
            refuse(s, "int", "");
            0
        }
    }
}
/// Only finite numbers: "inf", "NaN" and "1e999" are not a value that came from a form.
#[no_mangle]
pub unsafe extern "C" fn fogu_text_parse_float(s: Str) -> f64 {
    let s = bytes(s);
    *FAILED.get() = false;
    let digits = s.strip_prefix(b"-").or_else(|| s.strip_prefix(b"+")).unwrap_or(s);
    let named = digits.first().is_some_and(|c| c.is_ascii_alphabetic());
    match std::str::from_utf8(s).map(str::parse::<f64>) {
        Ok(Ok(v)) if !named && v.is_finite() => v,
        Ok(Ok(_)) if !named => {
            refuse(s, "float", ": out of range");
            0.0
        }
        _ => {
            refuse(s, "float", "");
            0.0
        }
    }
}
