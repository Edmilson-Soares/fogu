//! `String`: UTF-8 that ends in a zero. Each one has one owner in the program, which frees it with
//! `fogu_str_drop`. An `error` is its message, or nil.

use super::memory::{drop_value, raw, raw_free, value};
use super::number::{self, Digits};
use super::output::die;
use std::cell::Cell;
use std::ffi::{c_char, CStr};
use std::ptr::null;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

pub type Str = *const c_char;

pub unsafe fn bytes<'a>(s: Str) -> &'a [u8] {
    match Head::of(s) {
        Some(head) => std::slice::from_raw_parts(s.cast(), head.length),
        None => CStr::from_ptr(s).to_bytes(),
    }
}

/// From this size on, a `String` has a `Head` before its bytes.
const LONG: usize = 128;

/// What would take a walk through a long text to know. The address of the text tells whether it has one: memory
/// comes in multiples of 8, and the text starts `BEFORE` bytes later, which is not one.
#[repr(C)]
pub struct Head {
    /// `SEAL` with the address of the text: a literal, or a text from C, may be at any address.
    seal: u64,
    /// Bytes, without the zero.
    length: usize,
    capacity: usize,
    /// One more than the characters; 0 when they were not counted, and `NOT_UTF8`.
    chars: AtomicUsize,
    /// The last position that was looked for: the character above, and its byte below.
    near: AtomicU64,
}
const BEFORE: usize = size_of::<Head>() + 4;
const SEAL: u64 = 0x9e37_79b9_f4a7_c15f;
/// The seal of an `error` that knows more than its message: after the zero of that come its code, with its own
/// zero, and the address of the literal that says where it was made, or nil.
const CODED: u64 = 0xc2b2_ae3d_27d4_eb4f;
const NOT_UTF8: usize = usize::MAX;
const PAGE: usize = 4096;

impl Head {
    fn is_long(s: Str) -> bool {
        s as usize % 8 == 4
    }

    /// Of any text. What is before a text that is not ours can only be read in its own page.
    pub unsafe fn of<'a>(s: Str) -> Option<&'a Head> {
        if !Head::is_long(s) || (s as usize) % PAGE < BEFORE {
            return None;
        }
        let head: *const Head = s.byte_sub(BEFORE).cast();
        let seal = (&raw const (*head).seal).read_volatile() ^ s as u64;
        (seal == SEAL || seal == CODED).then(|| &*head)
    }

    /// Of a `String`, which has one if its address says so.
    unsafe fn owned<'a>(s: Str) -> Option<&'a mut Head> {
        Head::is_long(s).then(|| &mut *s.byte_sub(BEFORE).cast_mut().cast())
    }

    /// A new `String` with room for `capacity` bytes, still without any.
    unsafe fn new(capacity: usize) -> *mut u8 {
        let size = capacity + BEFORE + 1;
        let mut block = value(size);
        if (block as usize + BEFORE) % PAGE < BEFORE {
            // `of` would not see it: another place
            let other = raw(size);
            raw_free(std::mem::replace(&mut block, other));
        }
        let start = block.add(BEFORE);
        let (chars, near) = (AtomicUsize::new(0), AtomicU64::new(0));
        block.cast::<Head>().write(Head { seal: SEAL ^ start as u64, length: 0, capacity, chars, near });
        start
    }

    /// The characters, if the text is UTF-8.
    pub fn count(&self, s: &[u8]) -> Option<usize> {
        let mut n = self.chars.load(Relaxed);
        if n == 0 {
            n = std::str::from_utf8(s).map_or(NOT_UTF8, |s| s.chars().count() + 1);
            self.chars.store(n, Relaxed);
        }
        (n != NOT_UTF8).then(|| n - 1)
    }

    /// The byte where character `n` starts, of the `count` that the text has: from the start, the end or the
    /// last one that was looked for, whichever is nearer.
    pub fn byte(&self, s: &[u8], n: usize, count: usize) -> usize {
        if count == s.len() {
            return n;
        }
        let near = self.near.load(Relaxed);
        let near = ((near >> 32) as usize, near as u32 as usize);
        let (mut i, mut at) = [(0, 0), near, (count, s.len())].into_iter().min_by_key(|p| p.0.abs_diff(n)).unwrap();
        let inside = |at: usize| s.get(at).is_some_and(|b| b & 0xC0 == 0x80);
        while i != n {
            let forward = i < n;
            at = if forward { at + 1 } else { at - 1 };
            while inside(at) {
                at = if forward { at + 1 } else { at - 1 };
            }
            i = if forward { i + 1 } else { i - 1 };
        }
        if let (Ok(i), Ok(at)) = (u32::try_from(i), u32::try_from(at)) {
            self.near.store(u64::from(i) << 32 | u64::from(at), Relaxed);
        }
        at
    }
}

/// A new `String` with these parts together; none has a zero.
pub unsafe fn string<const N: usize>(parts: [&[u8]; N]) -> Str {
    let length: usize = parts.iter().map(|p| p.len()).sum();
    let start = if length < LONG { value(length + 1) } else { Head::new(length) };
    let mut at = start;
    for part in parts {
        at.copy_from_nonoverlapping(part.as_ptr(), part.len());
        at = at.add(part.len());
    }
    *at = 0;
    if let Some(head) = Head::owned(start.cast()) {
        head.length = CStr::from_ptr(start.cast()).to_bytes().len();
    }
    start.cast()
}

/// For a message: at most `n` bytes.
pub fn shown(s: &[u8], n: usize) -> &[u8] {
    &s[..s.len().min(n)]
}

/// A scalar value in UTF-8.
pub fn encode(c: i64, out: &mut [u8; 4]) -> &[u8] {
    char::from_u32(c as u32).filter(|c| *c != '\0').map_or(&[], |c| c.encode_utf8(out).as_bytes())
}

#[no_mangle]
pub unsafe extern "C" fn fogu_str_concat(a: Str, b: Str) -> Str {
    string([bytes(a), bytes(b)])
}

/// `a += b`: `a` is the one that grows, or a new one takes its place. With room for as much again each time, what
/// is copied is in proportion to the final size. `b` may be `a`.
#[no_mangle]
pub unsafe extern "C" fn fogu_str_append(a: Str, b: Str) -> Str {
    if a.is_null() {
        return fogu_str_copy(b);
    }
    let head = Head::owned(a);
    let start = head.as_ref().map_or_else(|| CStr::from_ptr(a).to_bytes(), |h| std::slice::from_raw_parts(a.cast(), h.length));
    let more = bytes(b);
    let (old, length) = (start.len(), start.len() + more.len());
    if length < LONG {
        let new = string([start, more]);
        fogu_str_drop(a);
        return new;
    }
    let known = head.as_ref().map_or(0, |h| h.chars.load(Relaxed));
    let added = if known == 0 || known == NOT_UTF8 { None } else { std::str::from_utf8(more).ok().map(|s| s.chars().count()) };
    let (to, replaced) = match &head {
        Some(h) if length <= h.capacity => (a.cast_mut().cast::<u8>(), false),
        _ => {
            let new = Head::new(length * 2);
            new.copy_from_nonoverlapping(start.as_ptr(), old);
            if let (Some(h), Some(n)) = (&head, Head::owned(new.cast())) {
                n.near.store(h.near.load(Relaxed), Relaxed);
            }
            (new, true)
        }
    };
    to.add(old).copy_from(more.as_ptr(), more.len());
    *to.add(length) = 0;
    let new: Str = to.cast();
    if let Some(h) = Head::owned(new) {
        h.length = length;
        h.chars.store(added.map_or(0, |n| known + n), Relaxed);
    }
    if replaced {
        fogu_str_drop(a);
    }
    new
}

/// <0, 0 or >0; the order of the bytes of UTF-8 is that of the characters
#[no_mangle]
pub unsafe extern "C" fn fogu_str_cmp(a: Str, b: Str) -> i64 {
    i64::from(libc::strcmp(a, b).signum())
}

#[no_mangle]
pub unsafe extern "C" fn fogu_str_len(s: Str) -> i64 {
    let s_bytes = bytes(s);
    if let Some(n) = Head::of(s).and_then(|head| head.count(s_bytes)) {
        return n as i64;
    }
    s_bytes.iter().filter(|c| **c & 0xC0 != 0x80).count() as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_int_to_str(v: i64) -> Str {
    string([Digits::of(v).as_ref()])
}
#[no_mangle]
pub unsafe extern "C" fn fogu_uint_to_str(v: i64) -> Str {
    string([Digits::of(v as u64).as_ref()])
}
#[no_mangle]
pub unsafe extern "C" fn fogu_float_to_str(v: f64) -> Str {
    string([number::float(v).as_ref()])
}
#[no_mangle]
pub unsafe extern "C" fn fogu_bool_to_str(v: i64) -> Str {
    string([if v != 0 { b"true" } else { b"false" }])
}
#[no_mangle]
pub unsafe extern "C" fn fogu_char_to_str(c: i64) -> Str {
    string([encode(c, &mut [0; 4])])
}

#[no_mangle]
pub unsafe extern "C" fn fogu_duration_to_str(ns: i64) -> Str {
    string([number::duration(ns).as_ref()])
}

/// Zero is left out: it ends the texts.
#[no_mangle]
pub extern "C" fn fogu_int_to_char(c: i64) -> i64 {
    if c == 0 || u32::try_from(c).ok().and_then(char::from_u32).is_none() {
        die("invalid char code");
    }
    c
}

#[no_mangle]
pub unsafe extern "C" fn fogu_str_copy(s: Str) -> Str {
    string([bytes(s)])
}
/// Copy of a `String?`.
#[no_mangle]
pub unsafe extern "C" fn fogu_str_maybe_copy(s: Str) -> Str {
    if s.is_null() { s } else { fogu_str_copy(s) }
}
/// The value of a `String` that was already moved.
#[no_mangle]
pub extern "C" fn fogu_str_none() -> Str {
    null()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_str_drop(s: Str) {
    if let Some(head) = Head::owned(s) {
        // another text may come to this place without a head
        (&raw mut head.seal).write_volatile(0);
        return drop_value(head);
    }
    drop_value(s.cast_mut());
}

thread_local! {
    /// A function that returns `(T, error)` leaves the error here, and the caller collects it right after.
    static PENDING_ERROR: Cell<Str> = const { Cell::new(null()) };
}
#[no_mangle]
pub extern "C" fn fogu_err_set(e: Str) {
    PENDING_ERROR.set(e);
}
#[no_mangle]
pub extern "C" fn fogu_err_take() -> Str {
    PENDING_ERROR.replace(null())
}

#[no_mangle]
pub extern "C" fn fogu_error_message(e: Str) -> Str {
    if e.is_null() {
        die("nil error has no message");
    }
    e
}
/// An error with a code, or "". The message is not used any more; the code is only read. `place` is a literal.
#[no_mangle]
pub unsafe extern "C" fn fogu_error_new(message: Str, code: Str, place: Str) -> Str {
    let e = error_with(bytes(message), bytes(code), if *place == 0 { null() } else { place });
    fogu_str_drop(message);
    e
}
unsafe fn error_with(message: &[u8], code: &[u8], place: Str) -> Str {
    if code.is_empty() && place.is_null() {
        return string([message]);
    }
    let start = Head::new(message.len() + 1 + code.len() + 1 + size_of::<Str>());
    start.copy_from_nonoverlapping(message.as_ptr(), message.len());
    start.add(message.len()).write(0);
    start.add(message.len() + 1).copy_from_nonoverlapping(code.as_ptr(), code.len());
    start.add(message.len() + 1 + code.len()).write(0);
    start.add(message.len() + 1 + code.len() + 1).cast::<Str>().write_unaligned(place);
    let head = start.sub(BEFORE).cast::<Head>();
    (*head).length = message.len();
    (&raw mut (*head).seal).write_volatile(CODED ^ start as u64);
    start.cast()
}
/// The code of an error that has more than a message.
unsafe fn coded(e: Str) -> Option<Str> {
    let head = Head::of(e)?;
    ((&raw const head.seal).read_volatile() == CODED ^ e as u64).then(|| e.add(head.length + 1))
}
/// Text inside the error, or a literal.
#[no_mangle]
pub unsafe extern "C" fn fogu_error_code(e: Str) -> Str {
    if e.is_null() {
        die("nil error has no code");
    }
    coded(e).unwrap_or(c"".as_ptr())
}
/// Where it was made: a literal, or nil.
pub unsafe fn error_place(e: Str) -> Str {
    coded(e).map_or(null(), |code| code.add(CStr::from_ptr(code).to_bytes().len() + 1).cast::<Str>().read_unaligned())
}
/// Copy of an `error`, which may be nil, with its code.
#[no_mangle]
pub unsafe extern "C" fn fogu_error_copy(e: Str) -> Str {
    if e.is_null() { e } else { error_with(bytes(e), bytes(fogu_error_code(e)), error_place(e)) }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_error_text(e: Str) -> Str {
    if e.is_null() { string([b"nil"]) } else { string([b"error: ", bytes(e)]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe fn new(s: &[u8]) -> Str {
        string([s])
    }

    /// Against `Vec`: what is appended, at every size, also a text to itself and bytes that are not UTF-8.
    #[test]
    fn appended_texts() {
        unsafe {
            let live = || (*crate::runtime::task::core()).live;
            let before = live();
            let pieces: [&[u8]; 6] = [b"a", "\u{e9}".as_bytes(), b"", &[0xC3], &[0xA9], "\u{1d11e}xyz".as_bytes()];
            for valid in [true, false] {
                let (mut s, mut wanted) = (new(b""), Vec::new());
                for i in 0..2000 {
                    let piece = pieces[i % 6];
                    if valid && std::str::from_utf8(piece).is_err() {
                        continue;
                    }
                    let more = new(piece);
                    s = fogu_str_append(s, more);
                    fogu_str_drop(more);
                    wanted.extend_from_slice(piece);
                    if i % 700 == 0 {
                        s = fogu_str_append(s, s);
                        wanted.extend_from_within(..);
                    }
                    assert_eq!(bytes(s), wanted);
                    assert_eq!(CStr::from_ptr(s).to_bytes(), wanted);
                    assert_eq!(fogu_str_len(s), wanted.iter().filter(|c| **c & 0xC0 != 0x80).count() as i64);
                    assert_eq!(Head::owned(s).is_some(), wanted.len() >= LONG);
                }
                fogu_str_drop(s);
            }
            let s = fogu_str_append(null(), c"x".as_ptr());
            assert_eq!(bytes(s), b"x");
            fogu_str_drop(s);
            assert_eq!(live(), before);
        }
    }

    /// Every character of a text, from every last position.
    #[test]
    fn positions_of_characters() {
        unsafe {
            let text = "a\u{e9}\u{20ac}\u{1d11e}".repeat(20);
            let s = new(text.as_bytes());
            let head = Head::of(s).unwrap();
            let count = head.count(bytes(s)).unwrap();
            let places: Vec<usize> = text.char_indices().map(|(at, _)| at).chain([text.len()]).collect();
            assert_eq!(count, 80);
            for a in 0..=count {
                for b in 0..=count {
                    assert_eq!(head.byte(bytes(s), a, count), places[a]);
                    assert_eq!(head.byte(bytes(s), b, count), places[b]);
                }
            }
            fogu_str_drop(s);
        }
    }

    /// A text that is not ours has no head, at any address, also at the start of a page.
    #[test]
    fn texts_from_elsewhere() {
        let block = vec![b'x'; 3 * PAGE];
        for at in 0..2 * PAGE {
            assert!(unsafe { Head::of(block.as_ptr().add(at).cast()) }.is_none());
        }
    }
}
