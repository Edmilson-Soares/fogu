//! `fogu:crypto`, `fogu:password` and `fogu:jwt`. The algorithms are those of RustCrypto and dalek.

pub mod crypto;
pub mod job;
pub mod keys;
pub mod password;
pub mod uuid;

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::output::die;
use crate::runtime::{bytes, text};
use crate::system::log;
use std::borrow::Cow;

per_thread! { static PROBLEM: Buffer = Buffer::new(); }

/// New bytes for the program, or 0 if it failed (`fogu_crypto_problem`).
unsafe fn give<T: AsRef<[u8]>>(result: Result<T, String>) -> i64 {
    match result {
        Ok(data) => bytes::new(data.as_ref()),
        Err(why) => {
            PROBLEM.get().set(why);
            0
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_problem() -> text::Str {
    PROBLEM.get().pointer()
}

/// What a module finds wrong in the program, not in the data.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_stop(message: text::Str) {
    die(words(message).as_bytes());
}

/// What comes from outside, for a message: short and without control characters.
fn shown(text: &str) -> String {
    let mut out = Buffer::new();
    let end = text.char_indices().nth(40).map_or(text.len(), |(at, _)| at);
    log::plain(&mut out, &text[..end]);
    String::from_utf8_lossy(&out.0).into_owned() + if end < text.len() { "..." } else { "" }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_shown(text: text::Str) -> i64 {
    bytes::new(shown(&words(text)).as_bytes())
}

unsafe fn words<'a>(s: text::Str) -> Cow<'a, str> {
    String::from_utf8_lossy(text::bytes(s))
}

fn random<const N: usize>() -> [u8; N] {
    let mut data = [0; N];
    fill_random(&mut data);
    data
}

/// From the system. Without it nothing here is safe, so the program ends.
fn fill_random(data: &mut [u8]) {
    if let Err(why) = getrandom::fill(data) {
        die(format!("crypto: the system gives no random bytes: {why}"));
    }
}
