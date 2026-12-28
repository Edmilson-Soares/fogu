//! HPACK (RFC 7541), the headers of HTTP/2. Reading follows the table that the other side builds; what is written
//! never adds to one, so any task can write headers at any moment.

use std::collections::VecDeque;

pub(super) type Header = (Vec<u8>, Vec<u8>);

/// What a header of the table occupies besides its text.
const OVERHEAD: usize = 32;
/// The size of the table of the other side: the one that everybody starts with, which we never change.
const TABLE: usize = 4096;

pub(super) struct Decoder {
    table: VecDeque<Header>,
    size: usize,
    most: usize,
}

/// `None` in `Ok`: the headers were read, and are longer than `most`; the connection can go on.
type Block = Result<Option<Vec<Header>>, &'static str>;

impl Decoder {
    pub(super) fn new() -> Decoder {
        Decoder { table: VecDeque::new(), size: 0, most: TABLE }
    }

    /// A whole block. An error is of the connection: from there on the tables of the two sides differ.
    pub(super) fn decode(&mut self, mut b: &[u8], most: usize) -> Block {
        let mut all = Vec::new();
        let mut total = 0;
        let mut resized = 0;
        while let Some(&first) = b.first() {
            if first & 0xE0 == 0x20 {
                let size = integer(&mut b, 5)?;
                resized += 1;
                if total > 0 || resized > 2 || size > TABLE {
                    return Err("the size of the table of headers is not valid");
                }
                self.most = size;
                self.shrink(0);
                continue;
            }
            let header = if first & 0x80 != 0 {
                let i = integer(&mut b, 7)?;
                self.at(i)?.clone()
            } else {
                let adds = first & 0x40 != 0;
                let i = integer(&mut b, if adds { 6 } else { 4 })?;
                let name = if i == 0 { text(&mut b)? } else { self.at(i)?.0.clone() };
                let header = (name, text(&mut b)?);
                if adds {
                    self.add(header.clone());
                }
                header
            };
            total += header.0.len() + header.1.len() + OVERHEAD;
            if total <= most {
                all.push(header);
            }
        }
        Ok((total <= most).then_some(all))
    }

    fn at(&self, i: usize) -> Result<Header, &'static str> {
        if let Some((name, value)) = i.checked_sub(1).and_then(|i| STATIC.get(i)) {
            return Ok((name.as_bytes().to_vec(), value.as_bytes().to_vec()));
        }
        let found = i.checked_sub(STATIC.len() + 1).and_then(|i| self.table.get(i));
        found.cloned().ok_or("a header is not in the table")
    }

    fn add(&mut self, header: Header) {
        let size = header.0.len() + header.1.len() + OVERHEAD;
        self.shrink(size);
        if size <= self.most {
            self.size += size;
            self.table.push_front(header);
        }
    }

    /// Until there is room for `more`.
    fn shrink(&mut self, more: usize) {
        while self.size + more > self.most {
            let Some(old) = self.table.pop_back() else { return };
            self.size -= old.0.len() + old.1.len() + OVERHEAD;
        }
    }
}

fn integer(b: &mut &[u8], bits: u32) -> Result<usize, &'static str> {
    const WRONG: &str = "a number of the headers is not valid";
    let (&first, rest) = b.split_first().ok_or(WRONG)?;
    *b = rest;
    let full = (1usize << bits) - 1;
    let mut n = first as usize & full;
    if n < full {
        return Ok(n);
    }
    for shift in [0, 7, 14, 21] {
        let (&c, rest) = b.split_first().ok_or(WRONG)?;
        *b = rest;
        n += (c as usize & 0x7F) << shift;
        if c & 0x80 == 0 {
            return Ok(n);
        }
    }
    Err(WRONG)
}

fn text(b: &mut &[u8]) -> Result<Vec<u8>, &'static str> {
    let packed = b.first().is_some_and(|c| c & 0x80 != 0);
    let n = integer(b, 7)?;
    if n > b.len() {
        return Err("a header ends before its text");
    }
    let (own, rest) = b.split_at(n);
    *b = rest;
    if packed { unpack(own) } else { Ok(own.to_vec()) }
}

/// The codes by length: of each one, the first code, the place of its first symbol in `ORDER`, and how many there are.
struct Lengths {
    first: [u32; 31],
    from: [u16; 31],
    count: [u16; 31],
    order: [u8; 256],
}
/// The code is canonical: with the same length, the codes follow each other in the order of the symbols.
static LENGTHS: Lengths = {
    let mut l = Lengths { first: [0; 31], from: [0; 31], count: [0; 31], order: [0; 256] };
    let mut place = 0;
    let mut bits = 5;
    while bits <= 30 {
        l.from[bits] = place as u16;
        let mut c = 0;
        while c < 256 {
            if CODES[c].1 as usize == bits {
                if l.count[bits] == 0 {
                    l.first[bits] = CODES[c].0;
                }
                l.count[bits] += 1;
                l.order[place] = c as u8;
                place += 1;
            }
            c += 1;
        }
        bits += 1;
    }
    l
};

fn unpack(b: &[u8]) -> Result<Vec<u8>, &'static str> {
    const WRONG: &str = "the text of a header is not valid";
    let mut out = Vec::with_capacity(b.len() * 8 / 5);
    let (mut code, mut bits) = (0u32, 0usize);
    for byte in b {
        for i in (0..8).rev() {
            code = code << 1 | u32::from(byte >> i & 1);
            bits += 1;
            if bits < 5 {
                continue;
            }
            // the end of the text has 30 bits, all ones: nobody can send it
            if bits > 30 {
                return Err(WRONG);
            }
            let at = code.wrapping_sub(LENGTHS.first[bits]);
            if code >= LENGTHS.first[bits] && at < u32::from(LENGTHS.count[bits]) {
                out.push(LENGTHS.order[LENGTHS.from[bits] as usize + at as usize]);
                (code, bits) = (0, 0);
            }
        }
    }
    // what is left of the last byte is ones
    if bits > 7 || code != (1 << bits) - 1 {
        return Err(WRONG);
    }
    Ok(out)
}

// ---- writing ----

fn write_integer(out: &mut Vec<u8>, mark: u8, bits: u32, mut n: usize) {
    let full = (1usize << bits) - 1;
    if n < full {
        return out.push(mark | n as u8);
    }
    out.push(mark | full as u8);
    n -= full;
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn write_text(out: &mut Vec<u8>, text: &[u8]) {
    let bits: usize = text.iter().map(|c| CODES[*c as usize].1 as usize).sum();
    let size = bits.div_ceil(8);
    if size >= text.len() {
        write_integer(out, 0, 7, text.len());
        return out.extend_from_slice(text);
    }
    write_integer(out, 0x80, 7, size);
    let (mut held, mut n) = (0u64, 0);
    for c in text {
        let (code, bits) = CODES[*c as usize];
        held = held << bits | u64::from(code);
        n += u32::from(bits);
        while n >= 8 {
            n -= 8;
            out.push((held >> n) as u8);
        }
    }
    if n > 0 {
        out.push((held << (8 - n)) as u8 | (0xFF >> n));
    }
}

/// In a table of the other side with no size: it has to be told once, before the first header.
pub(super) const NO_TABLE: u8 = 0x20;

pub(super) fn encode(out: &mut Vec<u8>, name: &[u8], value: &[u8]) {
    let named = STATIC.iter().position(|h| h.0.as_bytes() == name);
    if let Some(from) = named {
        let same = STATIC[from..].iter().take_while(|h| h.0.as_bytes() == name).position(|h| h.1.as_bytes() == value);
        if let Some(n) = same {
            return write_integer(out, 0x80, 7, from + n + 1);
        }
    }
    // what proves who someone is does not go in the table of anyone on the way
    let secret = [&b"authorization"[..], b"cookie", b"set-cookie", b"proxy-authorization"].contains(&name);
    write_integer(out, if secret { 0x10 } else { 0 }, 4, named.map_or(0, |i| i + 1));
    if named.is_none() {
        write_text(out, name);
    }
    write_text(out, value);
}

/// Appendix A.
const STATIC: [(&str, &str); 61] = [
    (":authority", ""), (":method", "GET"), (":method", "POST"), (":path", "/"), (":path", "/index.html"), (":scheme", "http"), (":scheme", "https"),
    (":status", "200"), (":status", "204"), (":status", "206"), (":status", "304"), (":status", "400"), (":status", "404"), (":status", "500"),
    ("accept-charset", ""), ("accept-encoding", "gzip, deflate"), ("accept-language", ""), ("accept-ranges", ""), ("accept", ""),
    ("access-control-allow-origin", ""), ("age", ""), ("allow", ""), ("authorization", ""), ("cache-control", ""), ("content-disposition", ""),
    ("content-encoding", ""), ("content-language", ""), ("content-length", ""), ("content-location", ""), ("content-range", ""), ("content-type", ""),
    ("cookie", ""), ("date", ""), ("etag", ""), ("expect", ""), ("expires", ""), ("from", ""), ("host", ""), ("if-match", ""),
    ("if-modified-since", ""), ("if-none-match", ""), ("if-range", ""), ("if-unmodified-since", ""), ("last-modified", ""), ("link", ""),
    ("location", ""), ("max-forwards", ""), ("proxy-authenticate", ""), ("proxy-authorization", ""), ("range", ""), ("referer", ""), ("refresh", ""),
    ("retry-after", ""), ("server", ""), ("set-cookie", ""), ("strict-transport-security", ""), ("transfer-encoding", ""), ("user-agent", ""),
    ("vary", ""), ("via", ""), ("www-authenticate", ""),
];

/// Appendix B: the code of each byte, and how many bits it has.
const CODES: [(u32, u8); 256] = [
    (0x1ff8, 13), (0x7fffd8, 23), (0xfffffe2, 28), (0xfffffe3, 28), (0xfffffe4, 28), (0xfffffe5, 28), (0xfffffe6, 28), (0xfffffe7, 28),
    (0xfffffe8, 28), (0xffffea, 24), (0x3ffffffc, 30), (0xfffffe9, 28), (0xfffffea, 28), (0x3ffffffd, 30), (0xfffffeb, 28), (0xfffffec, 28),
    (0xfffffed, 28), (0xfffffee, 28), (0xfffffef, 28), (0xffffff0, 28), (0xffffff1, 28), (0xffffff2, 28), (0x3ffffffe, 30), (0xffffff3, 28),
    (0xffffff4, 28), (0xffffff5, 28), (0xffffff6, 28), (0xffffff7, 28), (0xffffff8, 28), (0xffffff9, 28), (0xffffffa, 28), (0xffffffb, 28), (0x14, 6),
    (0x3f8, 10), (0x3f9, 10), (0xffa, 12), (0x1ff9, 13), (0x15, 6), (0xf8, 8), (0x7fa, 11), (0x3fa, 10), (0x3fb, 10), (0xf9, 8), (0x7fb, 11),
    (0xfa, 8), (0x16, 6), (0x17, 6), (0x18, 6), (0x0, 5), (0x1, 5), (0x2, 5), (0x19, 6), (0x1a, 6), (0x1b, 6), (0x1c, 6), (0x1d, 6), (0x1e, 6),
    (0x1f, 6), (0x5c, 7), (0xfb, 8), (0x7ffc, 15), (0x20, 6), (0xffb, 12), (0x3fc, 10), (0x1ffa, 13), (0x21, 6), (0x5d, 7), (0x5e, 7), (0x5f, 7),
    (0x60, 7), (0x61, 7), (0x62, 7), (0x63, 7), (0x64, 7), (0x65, 7), (0x66, 7), (0x67, 7), (0x68, 7), (0x69, 7), (0x6a, 7), (0x6b, 7), (0x6c, 7),
    (0x6d, 7), (0x6e, 7), (0x6f, 7), (0x70, 7), (0x71, 7), (0x72, 7), (0xfc, 8), (0x73, 7), (0xfd, 8), (0x1ffb, 13), (0x7fff0, 19), (0x1ffc, 13),
    (0x3ffc, 14), (0x22, 6), (0x7ffd, 15), (0x3, 5), (0x23, 6), (0x4, 5), (0x24, 6), (0x5, 5), (0x25, 6), (0x26, 6), (0x27, 6), (0x6, 5), (0x74, 7),
    (0x75, 7), (0x28, 6), (0x29, 6), (0x2a, 6), (0x7, 5), (0x2b, 6), (0x76, 7), (0x2c, 6), (0x8, 5), (0x9, 5), (0x2d, 6), (0x77, 7), (0x78, 7),
    (0x79, 7), (0x7a, 7), (0x7b, 7), (0x7ffe, 15), (0x7fc, 11), (0x3ffd, 14), (0x1ffd, 13), (0xffffffc, 28), (0xfffe6, 20), (0x3fffd2, 22),
    (0xfffe7, 20), (0xfffe8, 20), (0x3fffd3, 22), (0x3fffd4, 22), (0x3fffd5, 22), (0x7fffd9, 23), (0x3fffd6, 22), (0x7fffda, 23), (0x7fffdb, 23),
    (0x7fffdc, 23), (0x7fffdd, 23), (0x7fffde, 23), (0xffffeb, 24), (0x7fffdf, 23), (0xffffec, 24), (0xffffed, 24), (0x3fffd7, 22), (0x7fffe0, 23),
    (0xffffee, 24), (0x7fffe1, 23), (0x7fffe2, 23), (0x7fffe3, 23), (0x7fffe4, 23), (0x1fffdc, 21), (0x3fffd8, 22), (0x7fffe5, 23), (0x3fffd9, 22),
    (0x7fffe6, 23), (0x7fffe7, 23), (0xffffef, 24), (0x3fffda, 22), (0x1fffdd, 21), (0xfffe9, 20), (0x3fffdb, 22), (0x3fffdc, 22), (0x7fffe8, 23),
    (0x7fffe9, 23), (0x1fffde, 21), (0x7fffea, 23), (0x3fffdd, 22), (0x3fffde, 22), (0xfffff0, 24), (0x1fffdf, 21), (0x3fffdf, 22), (0x7fffeb, 23),
    (0x7fffec, 23), (0x1fffe0, 21), (0x1fffe1, 21), (0x3fffe0, 22), (0x1fffe2, 21), (0x7fffed, 23), (0x3fffe1, 22), (0x7fffee, 23), (0x7fffef, 23),
    (0xfffea, 20), (0x3fffe2, 22), (0x3fffe3, 22), (0x3fffe4, 22), (0x7ffff0, 23), (0x3fffe5, 22), (0x3fffe6, 22), (0x7ffff1, 23), (0x3ffffe0, 26),
    (0x3ffffe1, 26), (0xfffeb, 20), (0x7fff1, 19), (0x3fffe7, 22), (0x7ffff2, 23), (0x3fffe8, 22), (0x1ffffec, 25), (0x3ffffe2, 26), (0x3ffffe3, 26),
    (0x3ffffe4, 26), (0x7ffffde, 27), (0x7ffffdf, 27), (0x3ffffe5, 26), (0xfffff1, 24), (0x1ffffed, 25), (0x7fff2, 19), (0x1fffe3, 21),
    (0x3ffffe6, 26), (0x7ffffe0, 27), (0x7ffffe1, 27), (0x3ffffe7, 26), (0x7ffffe2, 27), (0xfffff2, 24), (0x1fffe4, 21), (0x1fffe5, 21),
    (0x3ffffe8, 26), (0x3ffffe9, 26), (0xffffffd, 28), (0x7ffffe3, 27), (0x7ffffe4, 27), (0x7ffffe5, 27), (0xfffec, 20), (0xfffff3, 24),
    (0xfffed, 20), (0x1fffe6, 21), (0x3fffe9, 22), (0x1fffe7, 21), (0x1fffe8, 21), (0x7ffff3, 23), (0x3fffea, 22), (0x3fffeb, 22), (0x1ffffee, 25),
    (0x1ffffef, 25), (0xfffff4, 24), (0xfffff5, 24), (0x3ffffea, 26), (0x7ffff4, 23), (0x3ffffeb, 26), (0x7ffffe6, 27), (0x3ffffec, 26),
    (0x3ffffed, 26), (0x7ffffe7, 27), (0x7ffffe8, 27), (0x7ffffe9, 27), (0x7ffffea, 27), (0x7ffffeb, 27), (0xffffffe, 28), (0x7ffffec, 27),
    (0x7ffffed, 27), (0x7ffffee, 27), (0x7ffffef, 27), (0x7fffff0, 27), (0x3ffffee, 26),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
        digits.chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap()).collect()
    }
    fn shown(block: Block) -> String {
        let all = block.unwrap().unwrap();
        all.iter().map(|(n, v)| format!("{}={}", String::from_utf8_lossy(n), String::from_utf8_lossy(v))).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn requests_of_the_rfc() {
        // C.4: with Huffman, and the table from one to the next
        let mut d = Decoder::new();
        let first = d.decode(&hex("8286 8441 8cf1 e3c2 e5f2 3a6b a0ab 90f4 ff"), 9999);
        assert_eq!(shown(first), ":method=GET|:scheme=http|:path=/|:authority=www.example.com");
        let second = d.decode(&hex("8286 84be 5886 a8eb 1064 9cbf"), 9999);
        assert_eq!(shown(second), ":method=GET|:scheme=http|:path=/|:authority=www.example.com|cache-control=no-cache");
        let third = d.decode(&hex("8287 85bf 4088 25a8 49e9 5ba9 7d7f 8925 a849 e95b b8e8 b4bf"), 9999);
        assert_eq!(shown(third), ":method=GET|:scheme=https|:path=/index.html|:authority=www.example.com|custom-key=custom-value");
        assert_eq!(d.size, 164);
    }

    #[test]
    fn the_table_forgets_the_oldest() {
        let mut d = Decoder::new();
        d.decode(&[0x3f, 0x21], 9999).unwrap(); // 64 bytes: one header
        for (name, value) in [("a", "1"), ("b", "2")] {
            let block = [&[0x40, 1][..], name.as_bytes(), &[1], value.as_bytes()].concat();
            d.decode(&block, 9999).unwrap();
        }
        assert_eq!(shown(d.decode(&[0xbe], 9999)), "b=2");
        assert!(d.decode(&[0xbf], 9999).is_err());
    }

    #[test]
    fn what_is_written_is_read() {
        let every: Vec<u8> = (0..=255).collect();
        let mut block = vec![NO_TABLE];
        let all: Vec<Header> = vec![
            (b":method".to_vec(), b"POST".to_vec()),
            (b":status".to_vec(), b"418".to_vec()),
            (b"cookie".to_vec(), b"a=1".to_vec()),
            (b"x-every".to_vec(), every),
            (b"x-long".to_vec(), vec![b'e'; 5000]),
            (b"x-empty".to_vec(), Vec::new()),
        ];
        for (name, value) in &all {
            encode(&mut block, name, value);
        }
        assert_eq!(Decoder::new().decode(&block, 1 << 20).unwrap().unwrap(), all);
    }

    #[test]
    fn what_is_not_valid() {
        for wrong in ["80", "ff", "ffffffffffff", "0085", "3fe21f", "8220", "00 81 00 00", "00 84 ffffffff 00", "be"] {
            assert!(Decoder::new().decode(&hex(wrong), 9999).is_err(), "{wrong}");
        }
        // too long, and the table goes on
        assert!(matches!(Decoder::new().decode(&hex("8286"), 50), Ok(None)));
        // no text makes it fail in another way
        let mut seed = 7u32;
        for _ in 0..20000 {
            let block: Vec<u8> = (0..seed % 40).map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 24) as u8 }).collect();
            let _ = Decoder::new().decode(&block, 9999);
            seed = seed.wrapping_add(1);
        }
    }
}
