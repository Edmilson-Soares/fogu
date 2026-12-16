//! `fogu:math`.

use crate::per_thread;
use crate::runtime::output::die;
use crate::runtime::text::{bytes, Str};

#[no_mangle]
pub unsafe extern "C" fn fogu_math_fail(message: Str) {
    die(bytes(message))
}

/// From the C library of the system: some of those of Rust have other last digits.
macro_rules! from_c {
    ($($name:ident $c:ident ($($x:ident),+);)+) => {
        extern "C" { $(fn $c($($x: f64),+) -> f64;)+ }
        $(#[no_mangle] pub extern "C" fn $name($($x: f64),+) -> f64 { unsafe { $c($($x),+) } })+
    };
}
from_c! {
    fogu_math_cbrt cbrt(x); fogu_math_sin sin(x); fogu_math_cos cos(x); fogu_math_tan tan(x);
    fogu_math_asin asin(x); fogu_math_acos acos(x); fogu_math_atan atan(x);
    fogu_math_sinh sinh(x); fogu_math_cosh cosh(x); fogu_math_tanh tanh(x);
    fogu_math_asinh asinh(x); fogu_math_acosh acosh(x); fogu_math_atanh atanh(x);
    fogu_math_exp exp(x); fogu_math_exp2 exp2(x); fogu_math_expm1 expm1(x);
    fogu_math_log log(x); fogu_math_log2 log2(x); fogu_math_log10 log10(x); fogu_math_log1p log1p(x);
    fogu_math_pow pow(x, y); fogu_math_hypot hypot(x, y); fogu_math_atan2 atan2(x, y);
}

macro_rules! exact {
    ($($name:ident $method:ident;)+) => { $(#[no_mangle] pub extern "C" fn $name(x: f64) -> f64 { x.$method() })+ };
}
exact! { fogu_math_sqrt sqrt; fogu_math_floor floor; fogu_math_ceil ceil; fogu_math_trunc trunc; }

/// To the nearest integer, and half away from zero. Not `f64::round`: in programs made for Windows it is
/// the one of MinGW, which adds 0.5 first and takes 0.49999999999999994 to 1.
#[no_mangle]
pub extern "C" fn fogu_math_round(x: f64) -> f64 {
    let whole = x.trunc();
    // the subtraction is exact
    if (x - whole).abs() >= 0.5 { whole + 1f64.copysign(x) } else { whole }
}


#[no_mangle]
pub extern "C" fn fogu_math_band(a: i64, b: i64) -> i64 {
    a & b
}
#[no_mangle]
pub extern "C" fn fogu_math_bor(a: i64, b: i64) -> i64 {
    a | b
}
#[no_mangle]
pub extern "C" fn fogu_math_bxor(a: i64, b: i64) -> i64 {
    a ^ b
}

fn left(a: i64, n: u64) -> i64 {
    if n > 63 { 0 } else { a << n }
}
fn right(a: i64, n: u64) -> i64 {
    a >> n.min(63)
}
/// A negative distance goes the other way.
#[no_mangle]
pub extern "C" fn fogu_math_shl(a: i64, n: i64) -> i64 {
    if n < 0 { right(a, n.unsigned_abs()) } else { left(a, n as u64) }
}
#[no_mangle]
pub extern "C" fn fogu_math_shr(a: i64, n: i64) -> i64 {
    if n < 0 { left(a, n.unsigned_abs()) } else { right(a, n as u64) }
}
#[no_mangle]
pub extern "C" fn fogu_math_ushr(a: i64, n: i64) -> i64 {
    match n {
        ..0 => left(a, n.unsigned_abs()),
        0..=63 => (a as u64 >> n) as i64,
        _ => 0,
    }
}
#[no_mangle]
pub extern "C" fn fogu_math_popcount(a: i64) -> i64 {
    a.count_ones().into()
}
#[no_mangle]
pub extern "C" fn fogu_math_clz(a: i64) -> i64 {
    a.leading_zeros().into()
}
#[no_mangle]
pub extern "C" fn fogu_math_ctz(a: i64) -> i64 {
    a.trailing_zeros().into()
}

// xoshiro256**: not for secrets.
per_thread! { static STATE: Option<[u64; 4]> = None; }

/// splitmix64 spreads the seed over the four words.
fn state_of(seed: u64) -> [u64; 4] {
    let mut x = seed;
    std::array::from_fn(|_| {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    })
}

#[no_mangle]
pub extern "C" fn fogu_math_seed(n: i64) {
    unsafe { *STATE.get() = Some(state_of(n as u64)) }
}

fn entropy() -> u64 {
    getrandom::u64().unwrap_or_else(|_| {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        now.map_or(0, |t| t.as_nanos() as u64) ^ u64::from(std::process::id()) << 32
    })
}

fn next() -> u64 {
    let s = unsafe { STATE.get() }.get_or_insert_with(|| state_of(entropy()));
    let out = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
    let t = s[1] << 17;
    s[2] ^= s[0];
    s[3] ^= s[1];
    s[1] ^= s[2];
    s[0] ^= s[3];
    s[2] ^= t;
    s[3] = s[3].rotate_left(45);
    out
}

#[no_mangle]
pub extern "C" fn fogu_math_random() -> f64 {
    (next() >> 11) as f64 / (1u64 << 53) as f64
}

#[no_mangle]
pub extern "C" fn fogu_math_random_int(lo: i64, hi: i64) -> i64 {
    let count = (hi as u64).wrapping_sub(lo as u64).wrapping_add(1); // 0: every int
    let mut r = next();
    if count != 0 {
        // the last incomplete group would favour the first numbers
        let limit = u64::MAX - u64::MAX % count;
        while r >= limit {
            r = next();
        }
        r %= count;
    }
    (lo as u64).wrapping_add(r) as i64
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_is_exact() {
        let below_half = 0.5f64.next_down();
        for (x, expected) in [
            (below_half, 0.0), (-below_half, -0.0), (0.5, 1.0), (-0.5, -1.0), (2.5, 3.0), (-2.5, -3.0), (2.4, 2.0),
            (4503599627370495.5, 4503599627370496.0), (9007199254740991.0, 9007199254740991.0), (1e300, 1e300), (-0.0, -0.0),
            (f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY),
        ] {
            let got = super::fogu_math_round(x);
            assert_eq!((got, got.is_sign_negative()), (expected, f64::is_sign_negative(expected)), "{x:?}");
        }
        assert!(super::fogu_math_round(f64::NAN).is_nan());
    }
}
