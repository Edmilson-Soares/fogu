//! The methods of text (`std/prelude.fg`). Positions are of characters.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::list::{self, fogu_list_grow};
use crate::runtime::memory::{raw, size};
use crate::runtime::text::{bytes, string, Head, Str};

per_thread! { static OUT: Buffer = Buffer::new(); }
per_thread! {
    /// Did the last `fogu_text_parse_*` fail? Its message is then in `OUT`.
    static FAILED: bool = false;
}

/// The text of a program comes from outside too, and may not be UTF-8. A long one is looked at once: its `Head`
/// keeps the answer, so a search that finds at the start does not read the rest.
fn text<'a>(s: Str) -> std::borrow::Cow<'a, str> {
    let all: &'a [u8] = unsafe { bytes(s) };
    match unsafe { Head::of(s) }.and_then(|head| head.count(all)) {
        // `count` is of a text that `from_utf8` accepted, or of two of them together
        Some(_) => unsafe { std::str::from_utf8_unchecked(all) }.into(),
        None => String::from_utf8_lossy(all),
    }
}

fn out(text: impl AsRef<[u8]>) {
    unsafe { OUT.get() }.set(text)
}

/// Each part is a new `String` at the end of the `list<String>`.
unsafe fn items<T: AsRef<[u8]>>(list: i64, parts: impl Iterator<Item = T>) {
    for part in parts {
        let part = string([part.as_ref()]);
        *(fogu_list_grow(list) as *mut Str) = part;
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_text_out() -> Str {
    OUT.get().pointer()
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
pub unsafe extern "C" fn fogu_text_split(s: Str, by: Str, list: i64) {
    let (s, by) = (text(s), text(by));
    if by.is_empty() {
        return characters(list, &s);
    }
    match by.as_bytes() {
        [one] if one.is_ascii() => items(list, s.split(char::from(*one))),
        _ => items(list, s.split(&*by)),
    }
}
// `for w in text.split(",")` makes no list: the text is copied once, with a zero where each part ends, and the loop goes
// from one part to the next. What the body does to the text does not change them, and they last as long as the loop.

/// At the start of the memory of the list that the loop has, and then the parts.
struct Walk {
    this: *const u8,
    next: *const u8,
    /// The zero of the last part.
    end: *const u8,
}
const EIGHT: usize = 8;

/// For `split`, `lines` and `chars`: `kind` 0, 1 and 2.
#[no_mangle]
pub unsafe extern "C" fn fogu_text_walk(s: Str, by: Str, kind: i64, list: i64) {
    let (s, by) = (text(s), text(by));
    let one = match by.as_bytes() {
        [one] if kind == 0 && one.is_ascii() => Some(*one),
        _ => None,
    };
    let apart = kind == 2 || kind == 0 && by.is_empty();
    // of the parts that are together there is a zero for each separator, or for the end of a line
    let room = if apart { s.len() * 2 } else { s.len() + 1 };
    let block = raw(size_of::<Walk>() + room + EIGHT);
    list::block(list, Some(block));
    let start = block.add(size_of::<Walk>());
    let mut at = start;
    let mut put = |part: &str| {
        at.copy_from_nonoverlapping(part.as_ptr(), part.len());
        *at.add(part.len()) = 0;
        at = at.add(part.len() + 1);
    };
    if let Some(one) = one {
        for (i, b) in s.bytes().enumerate() {
            *start.add(i) = if b == one { 0 } else { b };
        }
        *start.add(s.len()) = 0;
        at = start.add(s.len() + 1);
    } else if apart {
        s.char_indices().for_each(|(at, c)| put(&s[at..at + c.len_utf8()]));
    } else if kind == 1 {
        s.lines().for_each(put);
    } else {
        s.split(&*by).for_each(put);
    }
    // `fogu_text_next` reads eight bytes at a time
    at.write_bytes(0, EIGHT - 1);
    block.cast::<Walk>().write(Walk { this: start, next: start, end: at.wrapping_sub(1) });
}

/// Is there another part?
#[no_mangle]
pub unsafe extern "C" fn fogu_text_next(list: i64) -> bool {
    const ONES: u64 = u64::MAX / 255;
    let walk = &mut *list::block(list, None).cast::<Walk>();
    if walk.next > walk.end {
        return false;
    }
    walk.this = walk.next;
    let mut at = walk.next;
    loop {
        let eight = u64::from_le(at.cast::<u64>().read_unaligned());
        // the lowest byte that is 0 has its top bit here
        let found = eight.wrapping_sub(ONES) & !eight & (ONES * 128);
        if found != 0 {
            walk.next = at.add(found.trailing_zeros() as usize / 8 + 1);
            return true;
        }
        at = at.add(EIGHT);
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_text_this(list: i64) -> Str {
    (*list::block(list, None).cast::<Walk>()).this.cast()
}

#[no_mangle]
pub unsafe extern "C" fn fogu_text_lines(s: Str, list: i64) {
    items(list, text(s).lines());
}
#[no_mangle]
pub unsafe extern "C" fn fogu_text_chars(s: Str, list: i64) {
    characters(list, &text(s));
}

unsafe fn characters(list: i64, s: &str) {
    items(list, s.char_indices().map(|(at, c)| &s[at..at + c.len_utf8()]));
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
// What is made from a number of the program, or from the parts of a text, has its size counted first:
// one too big is "out of memory", as with `bytes(n)`, and not an abort inside Rust.

/// `OUT`, empty, with room for `size` bytes.
fn room(size: Option<usize>) -> &'static mut Vec<u8> {
    unsafe { OUT.get() }.room(size)
}

#[no_mangle]
pub extern "C" fn fogu_text_replace(s: Str, old: Str, by: Str) {
    let (s, old, by) = (text(s), text(old), text(by));
    if old.is_empty() {
        return out(&*s); // nothing to look for
    }
    let found = s.matches(&*old).count();
    let size = found.checked_mul(by.len()).and_then(|n| n.checked_add(s.len() - found * old.len()));
    let all = room(size);
    let mut last = 0;
    for (at, _) in s.match_indices(&*old) {
        all.extend_from_slice(s[last..at].as_bytes());
        all.extend_from_slice(by.as_bytes());
        last = at + old.len();
    }
    all.extend_from_slice(s[last..].as_bytes());
}
#[no_mangle]
pub extern "C" fn fogu_text_repeat(s: Str, n: i64) {
    let s = text(s);
    let n = size(n.max(0));
    let size = s.len().checked_mul(n);
    let all = room(size);
    if let (Some(size), false) = (size, s.is_empty() || n == 0) {
        // doubling what is there: what is copied is always a number of whole copies
        all.extend_from_slice(s.as_bytes());
        while all.len() < size {
            all.extend_from_within(..(size - all.len()).min(all.len()));
        }
    }
}
#[no_mangle]
pub extern "C" fn fogu_text_slice(s: Str, from: i64, to: i64) {
    let head = unsafe { Head::of(s) };
    let known = head.and_then(|head| Some((head, head.count(unsafe { bytes(s) })?)));
    let at = |i: i64, size: i64| if i < 0 { i.saturating_add(size).max(0) } else { i.min(size) };
    if let Some((head, count)) = known {
        let all = unsafe { bytes(s) };
        let (from, to) = (at(from, count as i64), at(to, count as i64));
        let byte = |i: i64| head.byte(all, i as usize, count);
        return out(if from < to { &all[byte(from)..byte(to)] } else { &[] });
    }
    let s = text(s);
    let size = s.chars().count() as i64;
    let (from, to) = (at(from, size), at(to, size));
    out(s.chars().skip(from as usize).take((to - from).max(0) as usize).collect::<String>());
}
#[no_mangle]
pub extern "C" fn fogu_text_pad(s: Str, n: i64, by: Str, start: i64) {
    let (s, by) = (text(s), text(by));
    let missing = size(n.saturating_sub(s.chars().count() as i64).max(0));
    let each = by.chars().count();
    if missing == 0 || each == 0 {
        return out(&*s);
    }
    // whole copies of `by`, and then its first characters
    let (whole, rest) = (missing / each, missing % each);
    let part = &by[..by.char_indices().nth(rest).map_or(by.len(), |(at, _)| at)];
    let size = whole.checked_mul(by.len()).and_then(|n| n.checked_add(part.len())?.checked_add(s.len()));
    let all = room(size);
    if start == 0 {
        all.extend_from_slice(s.as_bytes());
    }
    for _ in 0..whole {
        all.extend_from_slice(by.as_bytes());
    }
    all.extend_from_slice(part.as_bytes());
    if start != 0 {
        all.extend_from_slice(s.as_bytes());
    }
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
