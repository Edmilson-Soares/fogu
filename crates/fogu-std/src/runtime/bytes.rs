//! `bytes`: one block with the bytes, which may be any, and their number. Each has one owner in the
//! program, like a list. Here 0, which is the `nil` of a `bytes?`, has no bytes.

use super::memory::{drop_value, raw_free, raw_resize, size, value};
use super::output::{die, die_in, Stream};
use super::text::{self, Str};
use crate::buffer::Buffer;
use crate::per_thread;
use std::fmt::Write;
use std::mem::offset_of;
use std::ptr::{null, null_mut};

/// The generated code reads the three fields: see `__fogu_bytes_get` in `src/codegen/helpers.rs`. The numbers have 64
/// bits also where a pointer has 32.
#[repr(C)]
struct Bytes {
    length: u64,
    capacity: u64,
    data: *mut u8,
}
const _: () = assert!(offset_of!(Bytes, length) == 0 && offset_of!(Bytes, capacity) == 8 && offset_of!(Bytes, data) == 16);

// What `fogu_bytes_text` gives, which the program copies, and why `fogu_bytes_decode` gave 0.
per_thread! { static OUT: Buffer = Buffer::new(); }
per_thread! { static PROBLEM: Buffer = Buffer::new(); }

unsafe fn reserve(b: *mut Bytes, capacity: usize) {
    if capacity as u64 > (*b).capacity {
        (*b).data = raw_resize((*b).data, capacity);
        (*b).capacity = capacity as u64;
    }
}

/// A new value with these bytes.
pub unsafe fn new(data: &[u8]) -> i64 {
    let b: *mut Bytes = value(size_of::<Bytes>()).cast();
    b.write(Bytes { length: 0, capacity: 0, data: null_mut() });
    add(b, data);
    b as i64
}

unsafe fn add(b: *mut Bytes, data: &[u8]) {
    let (old, capacity) = ((*b).length as usize, (*b).capacity as usize);
    let length = old + data.len();
    if length > capacity {
        // what is made once has the right size; what grows, room for more
        let more = if capacity == 0 { length } else { length.max(capacity * 2).max(16) };
        reserve(b, more);
    }
    if !data.is_empty() {
        (*b).data.add(old).copy_from_nonoverlapping(data.as_ptr(), data.len());
    }
    (*b).length = length as u64;
}

/// The bytes of a value, while no one changes it.
pub unsafe fn view<'a>(h: i64) -> &'a [u8] {
    let b = h as *const Bytes;
    if b.is_null() || (*b).length == 0 {
        return &[];
    }
    std::slice::from_raw_parts((*b).data, (*b).length as usize)
}

/// To change them: there is no other view of the same value.
pub unsafe fn view_mut<'a>(h: i64) -> &'a mut [u8] {
    let b = h as *mut Bytes;
    if b.is_null() || (*b).length == 0 {
        return &mut [];
    }
    std::slice::from_raw_parts_mut((*b).data, (*b).length as usize)
}

fn byte(v: i64, place: Str) -> u8 {
    u8::try_from(v).unwrap_or_else(|_| die_in(place, format!("{v} is not a byte (0 to 255)")))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_zeros(n: i64) -> i64 {
    if n < 0 {
        die(format!("bytes of a negative length ({n})"));
    }
    let h = new(&[]);
    let b = h as *mut Bytes;
    reserve(b, size(n));
    if n > 0 {
        (*b).data.write_bytes(0, n as usize);
        (*b).length = n as u64;
    }
    h
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_from_text(s: Str) -> i64 {
    new(text::bytes(s))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_from_list(list: i64) -> i64 {
    let data: Vec<u8> = super::list::items(list).iter().map(|v| byte(*v, null())).collect();
    new(&data)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_copy(h: i64) -> i64 {
    if h == 0 { 0 } else { new(view(h)) }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_free(h: i64) {
    let b = h as *mut Bytes;
    if !b.is_null() {
        raw_free((*b).data);
        drop_value(b);
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_len(h: i64) -> i64 {
    view(h).len() as i64
}

unsafe fn at<'a>(h: i64, i: i64, place: Str) -> &'a mut u8 {
    let all = view_mut(h);
    let length = all.len() as i64;
    let k = if i < 0 { i + length } else { i };
    if k as u64 >= length as u64 {
        die_in(place, format!("index {i} out of bounds (length {length})"));
    }
    &mut all[k as usize]
}
/// Negative indices count from the end.
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_get(h: i64, i: i64, place: Str) -> i64 {
    i64::from(*at(h, i, place))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_set(h: i64, i: i64, v: i64, place: Str) {
    *at(h, i, place) = byte(v, place);
}

#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_push(h: i64, v: i64) {
    add(h as *mut Bytes, &[byte(v, null())]);
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_append(h: i64, other: i64) {
    let b = h as *mut Bytes;
    if h == other {
        // growing may move its own bytes
        let length = (*b).length as usize;
        reserve(b, length * 2);
    }
    add(b, view(other));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_clear(h: i64) {
    (*(h as *mut Bytes)).length = 0;
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_fill(h: i64, v: i64) {
    view_mut(h).fill(byte(v, null()));
}

#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_equal(a: i64, b: i64) -> i64 {
    i64::from(view(a) == view(b))
}

/// Positions as in the `slice` of text: negative from the end, and what is outside is left out.
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_slice(h: i64, from: i64, to: i64) -> i64 {
    let all = view(h);
    let length = all.len() as i64;
    let place = |i: i64| if i < 0 { i.saturating_add(length).max(0) } else { i.min(length) } as usize;
    new(all.get(place(from)..place(to)).unwrap_or_default())
}

/// -1 if it is not there. Empty bytes are at the start.
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_find(h: i64, part: i64, from: i64) -> i64 {
    let (all, part) = (view(h), view(part));
    let length = all.len() as i64;
    let from = if from < 0 { from.saturating_add(length).max(0) } else { from };
    if from > length {
        return -1;
    }
    let rest = &all[from as usize..];
    let found = match part {
        [] => Some(0),
        [one] => rest.iter().position(|b| b == one),
        [first, ..] => {
            let last = rest.len().checked_sub(part.len());
            last.and_then(|last| (0..=last).find(|&i| rest[i] == *first && rest[i..].starts_with(part)))
        }
    };
    found.map_or(-1, |i| i as i64 + from)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_starts(h: i64, part: i64) -> i64 {
    i64::from(view(h).starts_with(view(part)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_ends(h: i64, part: i64) -> i64 {
    i64::from(view(h).ends_with(view(part)))
}

/// The first bytes in hexadecimal, as `print` shows them: `<3 bytes: 01 02 ff>`.
pub unsafe fn preview(h: i64) -> String {
    const SHOWN: usize = 32;
    let all = view(h);
    let mut out = format!("<{} byte{}", all.len(), if all.len() == 1 { "" } else { "s" });
    for (i, b) in all.iter().take(SHOWN).enumerate() {
        let _ = write!(out, "{} {b:02x}", if i == 0 { ":" } else { "" });
    }
    out.push_str(if all.len() > SHOWN { " ...>" } else { ">" });
    out
}
#[no_mangle]
pub unsafe extern "C" fn fogu_print_bytes(h: i64) {
    Stream::Out.write(preview(h));
}

// ---- text ----

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const ENCODINGS: &str = "utf8, hex, base64, base64url or latin1";

pub fn to_hex(data: &[u8]) -> Vec<u8> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    data.iter().flat_map(|b| [DIGITS[usize::from(b >> 4)], DIGITS[usize::from(b & 15)]]).collect()
}

/// For addresses (`url`) without the `=` of the end.
pub fn to_base64(data: &[u8], url: bool) -> Vec<u8> {
    let letters = if url { URL } else { STANDARD };
    let mut out = Vec::with_capacity(data.len().div_ceil(3) * 4);
    for group in data.chunks(3) {
        let n = (0..3).fold(0u32, |n, i| n << 8 | u32::from(group.get(i).copied().unwrap_or(0)));
        for i in 0..4 {
            if i <= group.len() {
                out.push(letters[(n >> (18 - 6 * i) & 63) as usize]);
            } else if !url {
                out.push(b'=');
            }
        }
    }
    out
}

pub fn from_hex(s: &[u8]) -> Result<Vec<u8>, String> {
    let digit = |i: usize| {
        let c = char::from(s[i]);
        c.to_digit(16).ok_or_else(|| format!("invalid hex: {} at position {i}", shown(s, i)))
    };
    if s.len() % 2 != 0 {
        return Err("invalid hex: an odd number of digits".into());
    }
    (0..s.len() / 2).map(|i| Ok((digit(2 * i)? << 4 | digit(2 * i + 1)?) as u8)).collect()
}

/// The character at this byte, as it is written in a message.
fn shown(s: &[u8], i: usize) -> String {
    let c = String::from_utf8_lossy(&s[i..(i + 4).min(s.len())]).chars().next().unwrap_or('\u{FFFD}');
    format!("{c:?}")
}

/// Both alphabets, with or without the `=`. Ends of lines are left out: files often have them.
pub fn from_base64(s: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut bits, mut n, mut padding) = (0u32, 0, 0);
    for (i, &c) in s.iter().enumerate() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'\r' | b'\n' => continue,
            b'=' => {
                padding += 1;
                continue;
            }
            _ => return Err(format!("invalid base64: {} at position {i}", shown(s, i))),
        };
        if padding > 0 {
            return Err(format!("invalid base64: text after the '=' at position {i}"));
        }
        bits = bits << 6 | u32::from(v);
        n += 1;
        if n == 4 {
            out.extend_from_slice(&bits.to_be_bytes()[1..]);
            (bits, n) = (0, 0);
        }
    }
    let left = match n {
        0 => 0,
        2 => 1,
        3 => 2,
        _ => return Err("invalid base64: it is incomplete".into()),
    };
    if padding > 0 && (n == 0 || n + padding != 4) {
        return Err("invalid base64: wrong number of '='".into());
    }
    bits <<= 6 * (4 - n);
    if n > 0 {
        out.extend_from_slice(&bits.to_be_bytes()[1..1 + left]);
    }
    Ok(out)
}

/// 0 if the text is not in that encoding (`fogu_bytes_problem`).
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_decode(s: Str, encoding: Str) -> i64 {
    let s = text::bytes(s);
    let encoding = String::from_utf8_lossy(text::bytes(encoding));
    let done = match &*encoding {
        "utf8" => Ok(s.to_vec()),
        "hex" => from_hex(s),
        "base64" | "base64url" => from_base64(s),
        "latin1" => String::from_utf8_lossy(s)
            .chars()
            .map(|c| u8::try_from(u32::from(c)).map_err(|_| format!("{c:?} is not in latin1")))
            .collect(),
        other => Err(format!("unknown encoding '{other}': it is {ENCODINGS}")),
    };
    match done {
        Ok(data) => new(&data),
        Err(why) => {
            PROBLEM.get().set(why);
            0
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_problem() -> Str {
    PROBLEM.get().pointer()
}

/// What is not UTF-8, and a zero, which would end the text, become U+FFFD.
pub fn readable(data: &[u8]) -> String {
    let s = String::from_utf8_lossy(data);
    if s.contains('\0') { s.replace('\0', "\u{FFFD}") } else { s.into_owned() }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_text(h: i64, encoding: Str) -> Str {
    let all = view(h);
    let encoding = String::from_utf8_lossy(text::bytes(encoding));
    let text = match &*encoding {
        "utf8" => readable(all).into_bytes(),
        "hex" => to_hex(all),
        "base64" => to_base64(all, false),
        "base64url" => to_base64(all, true),
        "latin1" => all.iter().map(|b| if *b == 0 { '\u{FFFD}' } else { char::from(*b) }).collect::<String>().into_bytes(),
        other => die(format!("unknown encoding '{other}': it is {ENCODINGS}")),
    };
    let out = OUT.get();
    out.0 = text;
    out.pointer()
}

// ---- numbers: `size` bytes at `i`, from the smallest unless `big` ----

unsafe fn part<'a>(h: i64, i: i64, size: i64) -> &'a mut [u8] {
    let all = view_mut(h);
    let length = all.len();
    let from = usize::try_from(i).ok().filter(|f| f.checked_add(size as usize).is_some_and(|end| end <= length));
    match from {
        Some(f) => &mut all[f..f + size as usize],
        None => die(format!("{size} byte{} at {i} are out of bounds (length {length})", if size == 1 { "" } else { "s" })),
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_read(h: i64, i: i64, size: i64, signed: i64, big: i64) -> i64 {
    let part = &*part(h, i, size);
    let join = |n: u64, b: &u8| n << 8 | u64::from(*b);
    let n = if big != 0 { part.iter().fold(0, join) } else { part.iter().rev().fold(0, join) };
    let unused = 64 - 8 * size as u32;
    if signed != 0 { (n << unused) as i64 >> unused } else { n as i64 }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_write(h: i64, i: i64, size: i64, signed: i64, v: i64, big: i64) {
    let bits = 8 * size as u32;
    let fits = bits == 64 || if signed != 0 { (v << (64 - bits)) >> (64 - bits) == v } else { v >= 0 && v >> bits == 0 };
    if !fits {
        die(format!("{v} does not fit in {} {bits} bits", if signed != 0 { "signed" } else { "unsigned" }));
    }
    let part = part(h, i, size);
    part.copy_from_slice(&v.to_le_bytes()[..size as usize]);
    if big != 0 {
        part.reverse();
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_read_float(h: i64, i: i64, size: i64, big: i64) -> f64 {
    let bits = fogu_bytes_read(h, i, size, 0, big) as u64;
    if size == 4 { f64::from(f32::from_bits(bits as u32)) } else { f64::from_bits(bits) }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bytes_write_float(h: i64, i: i64, size: i64, v: f64, big: i64) {
    let bits = if size == 4 { i64::from((v as f32).to_bits()) } else { v.to_bits() as i64 };
    fogu_bytes_write(h, i, size, 0, bits, big);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_goes_and_comes_back() {
        for (data, text) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE=")] {
            assert_eq!(to_base64(data.as_bytes(), false), text.as_bytes());
            assert_eq!(from_base64(text.as_bytes()).unwrap(), data.as_bytes());
            assert_eq!(from_base64(&to_base64(data.as_bytes(), true)).unwrap(), data.as_bytes());
        }
        for wrong in ["Z", "Zg=", "Zg===", "Zg==Zg==", "Z g=", "Zm9v=", "===="] {
            assert!(from_base64(wrong.as_bytes()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn every_byte_in_hex() {
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(from_hex(&to_hex(&all)).unwrap(), all);
        assert!(from_hex(b"abc").is_err() && from_hex(b"zz").is_err());
    }
}
