//! `String`: UTF-8 that ends in a zero. Each one has one owner in the program, which frees it with
//! `fogu_str_drop`. An `error` is its message, or nil.

use super::memory::{drop_value, value};
use super::number::{self, Digits};
use super::output::die;
use std::cell::Cell;
use std::ffi::{c_char, CStr};
use std::ptr::null;

pub type Str = *const c_char;

pub unsafe fn bytes<'a>(s: Str) -> &'a [u8] {
    CStr::from_ptr(s).to_bytes()
}

/// A new `String` with these parts together; none has a zero.
pub unsafe fn string<const N: usize>(parts: [&[u8]; N]) -> Str {
    let length: usize = parts.iter().map(|p| p.len()).sum();
    let start = value(length + 1);
    let mut at = start;
    for part in parts {
        at.copy_from_nonoverlapping(part.as_ptr(), part.len());
        at = at.add(part.len());
    }
    *at = 0;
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

/// <0, 0 or >0; the order of the bytes of UTF-8 is that of the characters
#[no_mangle]
pub unsafe extern "C" fn fogu_str_cmp(a: Str, b: Str) -> i64 {
    i64::from(libc::strcmp(a, b).signum())
}

#[no_mangle]
pub unsafe extern "C" fn fogu_str_len(s: Str) -> i64 {
    bytes(s).iter().filter(|c| **c & 0xC0 != 0x80).count() as i64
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
#[no_mangle]
pub unsafe extern "C" fn fogu_error_text(e: Str) -> Str {
    if e.is_null() { string([b"nil"]) } else { string([b"error: ", bytes(e)]) }
}
