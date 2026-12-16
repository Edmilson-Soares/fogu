//! Rust has no fixed way to call its own functions: what Fogu calls is `extern "C"`, with C types.

use std::collections::BTreeMap;
use std::ffi::{c_char, CStr, CString};

#[no_mangle]
pub extern "C" fn engine_add(a: i64, b: i64) -> i64 {
    a.saturating_add(b)
}

/// The most common word of a text. The caller gives it back to `engine_free`.
///
/// # Safety
/// `text` ends with a zero byte, as the `str` of Fogu does.
#[no_mangle]
pub unsafe extern "C" fn engine_top_word(text: *const c_char) -> *mut c_char {
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    let mut count = BTreeMap::new();
    for word in text.split_whitespace() {
        *count.entry(word).or_insert(0) += 1;
    }
    let top = count.into_iter().max_by_key(|(_, n)| *n).map_or("", |(word, _)| word);
    CString::new(top).expect("it came from a C text").into_raw()
}

/// # Safety
/// `text` came from `engine_top_word`, and is not used again.
#[no_mangle]
pub unsafe extern "C" fn engine_free(text: *mut c_char) {
    drop(unsafe { CString::from_raw(text) });
}
