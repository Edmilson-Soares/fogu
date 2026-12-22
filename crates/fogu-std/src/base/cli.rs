//! `fogu:cli`: numbers from the text of an argument, without ending the program when it is not one.

use crate::per_thread;
use crate::runtime::output::die;
use crate::runtime::text::{bytes, Str};

// The last number that was read.
per_thread! { static READ: (i64, f64) = (0, 0.0); }

/// How many of the first bytes are digits.
fn digits(text: &[u8]) -> usize {
    text.iter().take_while(|c| c.is_ascii_digit()).count()
}

/// `-12`, `+7`, `0042`: only a sign and digits. `None` if it is not that, `Some(None)` if it does not fit.
fn integer(text: &[u8]) -> Option<Option<i64>> {
    let (negative, rest) = match text.first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    if rest.is_empty() || digits(rest) != rest.len() {
        return None;
    }
    // towards the negative side, which has one more value
    let mut value: i64 = 0;
    for c in rest {
        value = match value.checked_mul(10).and_then(|v| v.checked_sub((c - b'0') as i64)) {
            Some(v) => v,
            None => return Some(None),
        };
    }
    Some(if negative { Some(value) } else { value.checked_neg() })
}

/// `1`, `-0.5`, `.5`, `3.`, `1e-3`: digits with a sign, a point and an exponent; no names (`inf`, `nan`).
fn float(text: &[u8]) -> Option<Option<f64>> {
    let mut rest = match text.first() {
        Some(b'-' | b'+') => &text[1..],
        _ => text,
    };
    let whole = digits(rest);
    rest = &rest[whole..];
    let mut fraction = 0;
    if rest.first() == Some(&b'.') {
        fraction = digits(&rest[1..]);
        rest = &rest[1 + fraction..];
    }
    if whole + fraction == 0 {
        return None;
    }
    if let Some(b'e' | b'E') = rest.first() {
        rest = match rest.get(1) {
            Some(b'-' | b'+') => &rest[2..],
            _ => &rest[1..],
        };
        let exponent = digits(rest);
        if exponent == 0 {
            return None;
        }
        rest = &rest[exponent..];
    }
    if !rest.is_empty() {
        return None;
    }
    let value: f64 = std::str::from_utf8(text).ok()?.parse().ok()?;
    Some(value.is_finite().then_some(value))
}

/// 1 if the text is an int, which `fogu_cli_integer` then gives; 2 if it is too large; 0 if it is not one.
#[no_mangle]
pub unsafe extern "C" fn fogu_cli_int(text: Str) -> i64 {
    match integer(bytes(text)) {
        Some(Some(value)) => {
            READ.get().0 = value;
            1
        }
        Some(None) => 2,
        None => 0,
    }
}

/// The same for a float, which `fogu_cli_number` gives.
#[no_mangle]
pub unsafe extern "C" fn fogu_cli_float(text: Str) -> i64 {
    match float(bytes(text)) {
        Some(Some(value)) => {
            READ.get().1 = value;
            1
        }
        Some(None) => 2,
        None => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_cli_integer() -> i64 {
    READ.get().0
}

#[no_mangle]
pub unsafe extern "C" fn fogu_cli_number() -> f64 {
    READ.get().1
}

/// A mistake in the program, not in what it was given: it ends.
#[no_mangle]
pub unsafe extern "C" fn fogu_cli_stop(message: Str) {
    die(bytes(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers() {
        assert_eq!(integer(b"0"), Some(Some(0)));
        assert_eq!(integer(b"-12"), Some(Some(-12)));
        assert_eq!(integer(b"+7"), Some(Some(7)));
        assert_eq!(integer(b"0042"), Some(Some(42)));
        assert_eq!(integer(b"9223372036854775807"), Some(Some(i64::MAX)));
        assert_eq!(integer(b"-9223372036854775808"), Some(Some(i64::MIN)));
        assert_eq!(integer(b"9223372036854775808"), Some(None));
        assert_eq!(integer(b"-9223372036854775809"), Some(None));
        assert_eq!(integer(&[b'9'; 5000]), Some(None));
        for bad in ["", "-", "+", "1.0", "1e3", " 1", "1 ", "0x10", "1_000", "--1", "abc", "１"] {
            assert_eq!(integer(bad.as_bytes()), None, "{bad}");
        }
    }

    #[test]
    fn floats() {
        assert_eq!(float(b"1"), Some(Some(1.0)));
        assert_eq!(float(b"-0.5"), Some(Some(-0.5)));
        assert_eq!(float(b".5"), Some(Some(0.5)));
        assert_eq!(float(b"3."), Some(Some(3.0)));
        assert_eq!(float(b"+1e-3"), Some(Some(0.001)));
        assert_eq!(float(b"2.5E+2"), Some(Some(250.0)));
        assert_eq!(float(b"1e999"), Some(None));
        assert_eq!(float(b"-1e999"), Some(None));
        assert_eq!(float(b"1e-999"), Some(Some(0.0)));
        for bad in ["", "-", ".", "e5", "1e", "1e+", "inf", "nan", "infinity", "0x1p3", " 1", "1 ", "1,5", "1.2.3", "--1"] {
            assert_eq!(float(bad.as_bytes()), None, "{bad}");
        }
    }
}
