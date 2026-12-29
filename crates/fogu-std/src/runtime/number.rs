//! Numbers: as text, from text, conversions and powers.

use super::output::{die_in, fogu_panic};
use super::text::{bytes, shown, Str};
use std::ffi::c_char;
use std::fmt::{self, Display, Write};

/// A number as text, without memory of its own.
pub struct Digits {
    at: [u8; 40],
    length: usize,
}

impl Digits {
    const fn new() -> Digits {
        Digits { at: [0; 40], length: 0 }
    }

    pub fn of(v: impl Display) -> Digits {
        let mut d = Digits::new();
        let _ = write!(d, "{v}");
        d
    }

    fn add(&mut self, text: &[u8]) {
        self.at[self.length..self.length + text.len()].copy_from_slice(text);
        self.length += text.len();
    }

    fn zeros(&mut self, n: usize) {
        self.add(&[b'0'; 24][..n]);
    }
}

impl Write for Digits {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.add(s.as_bytes());
        Ok(())
    }
}

impl AsRef<[u8]> for Digits {
    fn as_ref(&self) -> &[u8] {
        &self.at[..self.length]
    }
}

/// In the largest unit that has no decimal part: `90s`, `2m`, `1500ms`.
pub fn duration(ns: i64) -> Digits {
    const UNITS: [(&str, i64); 6] = [("h", 3_600_000_000_000), ("m", 60_000_000_000), ("s", 1_000_000_000), ("ms", 1_000_000), ("us", 1_000), ("ns", 1)];
    let (unit, size) = if ns == 0 { ("s", 1) } else { *UNITS.iter().find(|u| ns % u.1 == 0).expect("ns has size 1") };
    let mut out = Digits::new();
    let _ = write!(out, "{}{unit}", ns / size);
    out
}

/// The shortest text that reads back as the same value, always with a decimal part; the exponent only
/// appears from 1e21 up or below 1e-6.
pub fn float(v: f64) -> Digits {
    let mut out = Digits::new();
    if !v.is_finite() {
        out.add(if v.is_nan() { b"NaN" } else if v > 0.0 { b"inf" } else { b"-inf" });
        return out;
    }
    let mut short = Digits::new();
    let _ = write!(short, "{v:e}");
    let text = short.as_ref();
    let e = text.iter().position(|c| *c == b'e').unwrap_or(text.len());
    let exponent: i32 = std::str::from_utf8(&text[(e + 1).min(text.len())..]).ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut digits = [0u8; 24];
    let mut n = 0;
    for c in &text[..e] {
        match c {
            b'-' => out.add(b"-"),
            b'.' => {}
            _ => {
                digits[n] = *c;
                n += 1;
            }
        }
    }
    let digits = &digits[..n];
    if !(-6..21).contains(&exponent) {
        out.add(&digits[..1]);
        if n > 1 {
            out.add(b".");
            out.add(&digits[1..]);
        }
        let _ = write!(out, "e{exponent}");
    } else if exponent < 0 {
        out.add(b"0.");
        out.zeros((-exponent - 1) as usize);
        out.add(digits);
    } else {
        let whole = exponent as usize + 1;
        out.add(&digits[..whole.min(n)]);
        out.zeros(whole.saturating_sub(n));
        out.add(b".");
        out.add(if whole < n { &digits[whole..] } else { b"0" });
    }
    out
}

/// `int(text)` and `float(text)` end the program: `parseInt` and `parseFloat` are for text from outside.
fn cannot_convert(s: &[u8], to: &str, place: Str) -> ! {
    let instead: &[u8] = match to {
        "int" => b" (parseInt gives an error instead)",
        "float" => b" (parseFloat gives an error instead)",
        _ => b"",
    };
    die_in(place, [b"cannot convert '", shown(s, 180), b"' to ", to.as_bytes(), instead].concat())
}

/// The spaces that C accepts before a number.
fn after_spaces(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|c| matches!(c, b' ' | b'\t'..=b'\r')).count();
    &s[n..]
}

fn parse<T: std::str::FromStr>(s: &[u8]) -> Option<T> {
    let end = s.iter().rposition(|c| *c != b' ')? + 1;
    std::str::from_utf8(&s[..end]).ok()?.parse().ok()
}

#[no_mangle]
pub unsafe extern "C" fn fogu_str_to_int(s: Str, place: Str) -> i64 {
    let s = bytes(s);
    parse(after_spaces(s)).unwrap_or_else(|| cannot_convert(s, "int", place))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_str_to_uint(s: Str, place: Str) -> i64 {
    let s = bytes(s);
    parse::<u64>(after_spaces(s)).unwrap_or_else(|| cannot_convert(s, "u64", place)) as i64
}

extern "C" {
    fn strtod(s: *const c_char, end: *mut *mut c_char) -> f64;
    fn strtof(s: *const c_char, end: *mut *mut c_char) -> f32;
}

#[no_mangle]
pub unsafe extern "C" fn fogu_str_to_float(s: Str, place: Str) -> f64 {
    let mut end = std::ptr::null_mut();
    let v = strtod(s, &mut end);
    if end.cast_const() == s || bytes(end).iter().any(|c| *c != b' ') {
        cannot_convert(bytes(s), "float", place);
    }
    v
}

/// Rounded once, and not first to 64 bits.
#[no_mangle]
pub unsafe extern "C" fn fogu_str_to_float32(s: Str, place: Str) -> f64 {
    let mut end = std::ptr::null_mut();
    let v = strtof(s, &mut end);
    if end.cast_const() == s || bytes(end).iter().any(|c| *c != b' ') {
        cannot_convert(bytes(s), "float", place);
    }
    v.into()
}

#[no_mangle]
pub extern "C" fn fogu_float_to_int(v: f64, place: Str) -> i64 {
    if !(-9223372036854775808.0..9223372036854775808.0).contains(&v) {
        die_in(place, "float out of int range");
    }
    v as i64
}

#[no_mangle]
pub extern "C" fn fogu_float_to_uint(v: f64, place: Str) -> i64 {
    if !(v > -1.0 && v < 18446744073709551616.0) {
        die_in(place, "float out of u64 range");
    }
    v as u64 as i64
}

macro_rules! power {
    ($base:expr, $exponent:expr, $one:expr, $place:expr) => {{
        let (mut base, mut exponent, mut result) = ($base, $exponent, $one);
        while exponent > 0 {
            if exponent & 1 == 1 {
                result = result.checked_mul(base).unwrap_or_else(|| overflow($place));
            }
            exponent >>= 1;
            if exponent > 0 {
                base = base.checked_mul(base).unwrap_or_else(|| overflow($place));
            }
        }
        result
    }};
}

pub fn overflow(place: Str) -> ! {
    fogu_panic(1, place);
    unreachable!()
}

#[no_mangle]
pub extern "C" fn fogu_ipow(base: i64, exponent: i64, place: Str) -> i64 {
    if exponent < 0 {
        fogu_panic(2, place);
    }
    power!(base, exponent, 1i64, place)
}

#[no_mangle]
pub extern "C" fn fogu_upow(base: i64, exponent: i64, place: Str) -> i64 {
    power!(base as u64, exponent as u64, 1u64, place) as i64
}

mod c {
    extern "C" {
        pub fn pow(a: f64, b: f64) -> f64;
        pub fn fmod(a: f64, b: f64) -> f64;
    }
}

#[no_mangle]
pub extern "C" fn fogu_fpow(a: f64, b: f64) -> f64 {
    unsafe { c::pow(a, b) }
}
#[no_mangle]
pub extern "C" fn fogu_fmod(a: f64, b: f64) -> f64 {
    unsafe { c::fmod(a, b) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn floats() {
        for (v, text) in [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1.0, "1.0"),
            (-1.5, "-1.5"),
            (0.1, "0.1"),
            (0.1 + 0.2, "0.30000000000000004"),
            (123456.789, "123456.789"),
            (1e20, "100000000000000000000.0"),
            (1e21, "1e21"),
            (1.25e-7, "1.25e-7"),
            (0.000001, "0.000001"),
            (-0.00012, "-0.00012"),
            (f64::MAX, "1.7976931348623157e308"),
            (-f64::MAX, "-1.7976931348623157e308"),
            (5e-324, "5e-324"),
            (f64::NAN, "NaN"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
        ] {
            assert_eq!(std::str::from_utf8(super::float(v).as_ref()), Ok(text));
        }
    }
}
