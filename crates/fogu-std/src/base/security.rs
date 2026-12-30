//! `fogu:security`: addresses and ranges, the text of the secrets of two steps (base32), and how hard a password is to
//! guess (`zxcvbn`). The rest is in Fogu.

use super::tree::{give, Token};
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

per_thread! { static OUT: Buffer = Buffer::new(); }

unsafe fn text(s: Str) -> String {
    String::from_utf8_lossy(bytes(s)).into_owned()
}

unsafe fn result(text: impl AsRef<[u8]>) -> Str {
    OUT.get().set(text);
    OUT.get().pointer()
}

/// The IPv4 forms the C library (and so `curl`, a browser, `ping`) also accepts:
/// `127.1`, `2130706433`, `0x7f000001`, `0177.0.0.1` — an SSRF check that only knows
/// the dotted decimal form is walked around with them.
fn inet_aton(s: &str) -> Option<std::net::Ipv4Addr> {
    fn part(p: &str) -> Option<u64> {
        if p.is_empty() {
            return None;
        }
        if let Some(h) = p.strip_prefix("0x").or_else(|| p.strip_prefix("0X")) {
            return u64::from_str_radix(h, 16).ok();
        }
        if p.len() > 1 && p.starts_with('0') {
            return u64::from_str_radix(&p[1..], 8).ok();
        }
        p.parse().ok()
    }
    let parts: Vec<u64> = s.split('.').map(part).collect::<Option<_>>()?;
    let (head, last) = parts.split_at(parts.len().checked_sub(1)?);
    if head.len() > 3 || head.iter().any(|p| *p > 255) {
        return None;
    }
    // the last part fills the bytes the others left
    let room = 8 * (4 - head.len() as u32);
    if room < 64 && last[0] >> room != 0 {
        return None;
    }
    let mut n: u64 = 0;
    for (i, p) in head.iter().enumerate() {
        n |= p << (24 - 8 * i as u32);
    }
    Some(std::net::Ipv4Addr::from((n | last[0]) as u32))
}

/// Also in the forms of the C library, and with the name of an interface after `%`.
fn address(s: &str) -> Option<IpAddr> {
    let s = s.trim();
    s.parse().ok().or_else(|| inet_aton(s).map(IpAddr::V4)).or_else(|| s.split_once('%')?.0.parse::<Ipv6Addr>().ok().map(IpAddr::V6))
}

/// The first and the last address, as numbers, and how many bits an address has.
#[derive(Clone, Copy)]
struct Range {
    first: u128,
    last: u128,
    prefix: u32,
    bits: u32,
}

fn number(ip: IpAddr) -> (u128, u32) {
    match ip {
        IpAddr::V4(v) => (u32::from(v).into(), 32),
        IpAddr::V6(v) => (v.into(), 128),
    }
}

fn shown(n: u128, bits: u32) -> String {
    if bits == 32 { Ipv4Addr::from(n as u32).to_string() } else { Ipv6Addr::from(n).to_string() }
}

fn range(s: &str) -> Option<Range> {
    let (ip, prefix) = match s.trim().split_once('/') {
        Some((ip, p)) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) => (ip, Some(p.parse::<u32>().ok()?)),
        Some(_) => return None,
        None => (s.trim(), None),
    };
    let (n, bits) = number(ip.parse().ok()?);
    let prefix = prefix.unwrap_or(bits);
    let rest = bits.checked_sub(prefix)?;
    let mask = if rest == 128 { u128::MAX } else { (1 << rest) - 1 };
    Some(Range { first: n & !mask, last: n | mask, prefix, bits })
}

impl Range {
    fn has(&self, ip: IpAddr) -> bool {
        let inside = |ip| {
            let (n, bits) = number(ip);
            bits == self.bits && (self.first..=self.last).contains(&n)
        };
        // `::ffff:10.0.0.1` is 10.0.0.1
        let hidden = if let IpAddr::V6(v) = ip { v.to_ipv4_mapped() } else { None };
        inside(ip) || hidden.is_some_and(|v| inside(IpAddr::V4(v)))
    }

    /// Without the address of the network and that for all, in IPv4.
    fn usable(&self) -> (u128, u128) {
        let both = u128::from(self.bits == 32 && self.prefix < 31);
        (self.first + both, self.last - both)
    }
}

/// Not a public unicast address (what an SSRF filter must refuse): private,
/// loopback, link-local, unspecified, CGNAT, multicast, broadcast, benchmark
/// and reserved ranges — also when an IPv4 address hides inside an IPv6 one
/// (IPv4-mapped `::ffff:a.b.c.d`, IPv4-compatible `::a.b.c.d`, NAT64
/// `64:ff9b::/96`, 6to4 `2002::/16`).
fn not_public(ip: IpAddr) -> bool {
    fn v4(v: std::net::Ipv4Addr) -> bool {
        let o = v.octets();
        v.is_private()
            || v.is_loopback()
            || v.is_link_local()
            || v.is_unspecified()
            || v.is_broadcast()
            || v.is_multicast()
            || o[0] == 0
            || o[0] >= 240
            || (o[0] == 100 && (64..128).contains(&o[1]))
            || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
            || (o[0] == 192 && o[1] == 0 && o[2] == 0)
    }
    match ip {
        IpAddr::V4(v) => v4(v),
        IpAddr::V6(v) => {
            let s = v.segments();
            let embedded = |hi: u16, lo: u16| std::net::Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
            // ::ffff:a.b.c.d and ::a.b.c.d (not :: and ::1, handled below)
            if s[..5] == [0, 0, 0, 0, 0] && (s[5] == 0xffff || (s[5] == 0 && (s[6] != 0 || s[7] > 1))) {
                return v4(embedded(s[6], s[7]));
            }
            // NAT64 64:ff9b::a.b.c.d
            if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return v4(embedded(s[6], s[7]));
            }
            // 6to4 2002:aabb:ccdd::
            if s[0] == 0x2002 {
                return v4(embedded(s[1], s[2]));
            }
            v.is_loopback() || v.is_unspecified() || v.is_multicast() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
        }
    }
}

// ---- base32 ----

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for &b in data {
        buf = (buf << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            out.push(B32[((buf >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(B32[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.chars().filter(|c| !c.is_whitespace() && *c != '=' && *c != '-') {
        let v = B32.iter().position(|b| *b as char == c.to_ascii_uppercase())? as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push((buf >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

// ---- for the program ----

/// 1 if it is private or for another special use, 0 if it is public, -1 if it is not an address.
#[no_mangle]
pub unsafe extern "C" fn fogu_security_private(ip: Str) -> i64 {
    address(&text(ip)).map_or(-1, |ip| not_public(ip).into())
}
/// 1 or 0; -1 if it is not an address, -2 if it is not a range.
#[no_mangle]
pub unsafe extern "C" fn fogu_security_inside(ip: Str, of: Str) -> i64 {
    match (address(&text(ip)), range(&text(of))) {
        (None, _) => -1,
        (_, None) => -2,
        (Some(ip), Some(r)) => r.has(ip).into(),
    }
}
/// For `fogu:json/tree`: the network, the last address, the mask, the first and the last that can be used, the
/// version, the prefix and the size (as text if it does not fit an int).
#[no_mangle]
pub unsafe extern "C" fn fogu_security_range(of: Str) -> i64 {
    let of = text(of);
    let Some(r) = range(&of) else { return give(Err(format!("'{of}' is not a range of addresses"))) };
    let word = |s: String| Token::Text(s.into_bytes());
    let show = |n| word(shown(n, r.bits));
    let (first, last) = r.usable();
    let all = r.last - r.first;
    let size = match i64::try_from(all) {
        Ok(n) if n < i64::MAX => Token::Int(n + 1),
        _ => Token::Int(-1),
    };
    let mask = !all & if r.bits == 32 { u32::MAX.into() } else { u128::MAX };
    let version = Token::Int(if r.bits == 32 { 4 } else { 6 });
    give(Ok(vec![Token::List, show(r.first), show(r.last), show(mask), show(first), show(last), version, Token::Int(r.prefix.into()), size, Token::End]))
}
/// The usable address number `index`, or "" after the last one.
#[no_mangle]
pub unsafe extern "C" fn fogu_security_host(of: Str, index: i64) -> Str {
    let found = range(&text(of)).and_then(|r| {
        let (first, last) = r.usable();
        first.checked_add(index as u128).filter(|n| *n <= last).map(|n| shown(n, r.bits))
    });
    result(found.unwrap_or_default())
}

#[no_mangle]
pub unsafe extern "C" fn fogu_security_base32(hex: Str) -> Str {
    let hex = bytes(hex);
    let digit = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
    let data: Vec<u8> = hex.chunks_exact(2).map(|p| digit(p[0]) << 4 | digit(p[1])).collect();
    result(base32_encode(&data))
}
/// In hexadecimal, or "" if it is not base32.
#[no_mangle]
pub unsafe extern "C" fn fogu_security_from_base32(s: Str) -> Str {
    let data = base32_decode(&text(s)).unwrap_or_default();
    result(data.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// For `fogu:json/tree`: from 0 to 4, the logarithm in base 10 of the attempts, the warning and the advice. The words,
/// one in each line, are those that someone who knows the person would try.
#[cfg(not(target_family = "wasm"))]
#[no_mangle]
pub unsafe extern "C" fn fogu_security_strength(password: Str, words: Str) -> i64 {
    // the time that it takes grows a lot with the length, and what comes after does not make it weaker
    let password: String = text(password).chars().take(100).collect();
    let words = text(words);
    let words: Vec<&str> = words.lines().filter(|w| !w.is_empty()).collect();
    let found = zxcvbn::zxcvbn(&password, &words);
    let word = |s: String| Token::Text(s.into_bytes());
    let (warning, advice) = match found.feedback() {
        Some(f) => (f.warning().map_or(String::new(), |w| w.to_string()), f.suggestions().iter().map(|s| s.to_string()).collect()),
        None => (String::new(), Vec::new()),
    };
    let mut out = vec![Token::List, Token::Int(u8::from(found.score()).into()), Token::Float(found.guesses_log10().max(0.0)), word(warning)];
    out.extend(advice.into_iter().map(word));
    out.push(Token::End);
    give(Ok(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let r = range("10.1.2.3/8").unwrap();
        assert_eq!((shown(r.first, 32), shown(r.last, 32)), ("10.0.0.0".into(), "10.255.255.255".into()));
        assert!(r.has(address("::ffff:10.0.0.1").unwrap()) && r.has(address("0x0a000001").unwrap()) && !r.has(address("11.0.0.1").unwrap()));
        assert!(range("::/0").unwrap().has("::1".parse().unwrap()) && range("0.0.0.0/0").unwrap().has("1.2.3.4".parse().unwrap()));
        assert!(!range("::/0").unwrap().has("1.2.3.4".parse().unwrap()));
        for bad in ["", "10.0.0.0/33", "10.0.0/8", "::/129", "10.0.0.0/", "10.0.0.0/+8", "x/8", "10.0.0.0/8/8"] {
            assert!(range(bad).is_none(), "{bad}");
        }
        assert_eq!(range("10.0.0.0/31").unwrap().usable().1, range("10.0.0.0/31").unwrap().last);
    }

    #[test]
    fn what_is_not_public() {
        let private = |s: &str| not_public(address(s).unwrap());
        for s in ["127.0.0.1", "127.1", "2130706433", "0x7f000001", "0177.0.0.1", "10.0.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "224.0.0.1",
            "::1", "::", "fe80::1%en0", "fc00::1", "::ffff:127.0.0.1", "::127.0.0.1", "64:ff9b::7f00:1", "2002:7f00:1::"] {
            assert!(private(s), "{s}");
        }
        for s in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111", "::ffff:8.8.8.8", "172.32.0.1"] {
            assert!(!private(s), "{s}");
        }
        assert!(address("256.1.1.1").is_none() && address("1.2.3.4.5").is_none() && address("").is_none() && address("a.b").is_none());
    }

    #[test]
    fn base32() {
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32_decode("mzxw 6ytb oi==").as_deref(), Some(&b"foobar"[..]));
        assert_eq!(base32_decode("m1"), None);
    }
}
