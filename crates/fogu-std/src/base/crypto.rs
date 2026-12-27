//! `fogu:crypto`: bytes from the random source of the system, for keys, tokens and salts.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::{self, text::Str};

/// What one call may ask for: a key is 32 bytes, and more is a mistake, or a request that someone made.
const MOST: i64 = 1 << 20;

per_thread! { static PROBLEM: Buffer = Buffer::new(); }

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_problem() -> Str {
    PROBLEM.get().pointer()
}

/// New bytes, or 0 and the problem. There is no other source: without the one of the system, it is an error.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_random(n: i64) -> i64 {
    let problem = |text: String| {
        PROBLEM.get().set(text);
        0
    };
    if n < 0 {
        return problem(format!("crypto.randomBytes: a negative number of bytes ({n})"));
    }
    if n > MOST {
        return problem(format!("crypto.randomBytes: at most {MOST} bytes in one call, got {n}"));
    }
    let mut data = vec![0u8; n as usize];
    if let Err(e) = getrandom::fill(&mut data) {
        return problem(format!("crypto.randomBytes: the system gave no random bytes: {e}"));
    }
    runtime::bytes::new(&data)
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes() {
        unsafe {
            assert_eq!(super::fogu_crypto_random(-1), 0);
            assert_eq!(super::fogu_crypto_random(super::MOST + 1), 0);
        }
    }
}
