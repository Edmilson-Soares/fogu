//! `fogu:json`: reads the tokens, splits the paths and writes the text.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::output::die;
use crate::runtime::text::{bytes, Str};

// ---- tokens ----

pub(super) struct Reader {
    source: Vec<u8>,
    pub at: usize,
    pub token: Buffer,
    pub problem: Buffer,
    pub integer: i64,
    pub number: f64,
}
per_thread! { static READER: Reader = Reader { source: Vec::new(), at: 0, token: Buffer::new(), problem: Buffer::new(), integer: 0, number: 0.0 }; }

type Read = Result<u8, &'static str>;

impl Reader {
    pub fn new(source: &[u8]) -> Reader {
        Reader { source: source.to_vec(), at: 0, token: Buffer::new(), problem: Buffer::new(), integer: 0, number: 0.0 }
    }

    /// The character `n` places ahead; 0 at the end, which no text has inside.
    fn peek(&self, n: usize) -> u8 {
        self.source.get(self.at + n).copied().unwrap_or(0)
    }

    /// Remembers the first problem, with its line and column.
    pub fn fail(&mut self, why: &[u8]) {
        if !self.problem.0.is_empty() {
            return;
        }
        let (mut line, mut column) = (1, 1);
        for c in &self.source[..self.at] {
            match c {
                b'\n' => (line, column) = (line + 1, 1),
                c if c & 0xC0 != 0x80 => column += 1,
                _ => {}
            }
        }
        self.problem.set(format!("invalid JSON at line {line}, column {column}: "));
        self.problem.add(why);
    }

    fn hex(&self, from: usize) -> Option<u32> {
        (from..from + 4).try_fold(0, |v, i| Some(v * 16 + char::from(self.peek(i)).to_digit(16)?))
    }

    fn text(&mut self) -> Read {
        self.token.0.clear();
        self.at += 1;
        loop {
            let run = self.source[self.at..].iter().take_while(|c| !matches!(c, b'"' | b'\\' | 0..0x20)).count();
            self.token.add(&self.source[self.at..self.at + run]);
            self.at += run;
            match self.peek(0) {
                b'"' => {
                    self.at += 1;
                    return Ok(b's');
                }
                0 => return Err("the text has no end"),
                b'\\' => self.escape()?,
                _ => return Err("a control character must be written with \\"),
            }
        }
    }

    fn escape(&mut self) -> Result<(), &'static str> {
        const INVALID: &str = "invalid escape";
        let plain = match self.peek(1) {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'b' => 8,
            b'f' => 12,
            c @ (b'"' | b'\\' | b'/') => c,
            b'u' => 0,
            _ => return Err(INVALID),
        };
        if plain != 0 {
            self.token.add([plain]);
            self.at += 2;
            return Ok(());
        }
        let mut code = self.hex(2).ok_or(INVALID)?;
        if code == 0 {
            return Err("text cannot have a zero character");
        }
        let mut used = 6;
        if (0xD800..0xDC00).contains(&code) && (self.peek(6), self.peek(7)) == (b'\\', b'u') {
            let low = self.hex(8).filter(|l| (0xDC00..0xE000).contains(l)).ok_or(INVALID)?;
            code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
            used = 12;
        }
        let c = char::from_u32(code).ok_or(INVALID)?;
        self.token.add(c.encode_utf8(&mut [0; 4]));
        self.at += used;
        Ok(())
    }

    fn number(&mut self) -> Read {
        const INVALID: &str = "invalid number";
        let digits = |from: usize| self.source[from.min(self.source.len())..].iter().take_while(|c| c.is_ascii_digit()).count();
        let next = |i: usize| self.source.get(i).copied().unwrap_or(0);
        let mut i = self.at + usize::from(self.peek(0) == b'-');
        let whole_part = if next(i) == b'0' { 1 } else { digits(i) };
        i += whole_part;
        if whole_part == 0 {
            return Err(INVALID);
        }
        let mut whole = true;
        if next(i) == b'.' {
            whole = false;
            let n = digits(i + 1);
            if n == 0 {
                return Err(INVALID);
            }
            i += 1 + n;
        }
        if next(i) | 32 == b'e' {
            whole = false;
            i += 1 + usize::from(matches!(next(i + 1), b'+' | b'-'));
            let n = digits(i);
            if n == 0 {
                return Err(INVALID);
            }
            i += n;
        }
        if next(i).is_ascii_digit() || next(i) | 32 == b'x' {
            return Err(INVALID);
        }
        let text = std::str::from_utf8(&self.source[self.at..i]).map_err(|_| INVALID)?;
        let integer = if whole { text.parse().ok() } else { None };
        self.number = text.parse().map_err(|_| INVALID)?;
        if !self.number.is_finite() {
            return Err("the number is too large");
        }
        self.at = i;
        self.integer = integer.unwrap_or(self.integer);
        Ok(if integer.is_some() { b'i' } else { b'f' })
    }

    /// The character of the token; `s` text, `i` int, `f` float, `t` true, `n` null, `z` the end.
    pub fn next(&mut self) -> Read {
        while matches!(self.peek(0), b' ' | b'\n' | b'\t' | b'\r') {
            self.at += 1;
        }
        for (word, token, value) in [("true", b't', 1), ("false", b't', 0), ("null", b'n', 0)] {
            if self.source[self.at..].starts_with(word.as_bytes()) {
                self.at += word.len();
                self.integer = value;
                return Ok(token);
            }
        }
        match self.peek(0) {
            0 => Ok(b'z'),
            c @ (b'{' | b'}' | b'[' | b']' | b',' | b':') => {
                self.at += 1;
                Ok(c)
            }
            b'"' => self.text(),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err("unexpected character"),
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_json_start(text: Str) {
    let r = READER.get();
    r.source.clear();
    r.source.extend(bytes(text));
    r.at = 0;
    r.token.0.clear();
    r.problem.0.clear();
}
/// 0 is an error.
#[no_mangle]
pub unsafe extern "C" fn fogu_json_next() -> i64 {
    let r = READER.get();
    match r.next() {
        Ok(token) => i64::from(token),
        Err(why) => {
            r.fail(why.as_bytes());
            0
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_fail(why: Str) -> i64 {
    READER.get().fail(bytes(why));
    0
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_token() -> Str {
    READER.get().token.pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_problem() -> Str {
    READER.get().problem.pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_integer() -> i64 {
    READER.get().integer
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_number() -> f64 {
    READER.get().number
}

// ---- paths: user.tags[0]["a key"] ----

pub(super) enum Step {
    Index(i64),
    Name(Buffer),
}
per_thread! { static STEPS: Vec<Step> = Vec::new(); }

pub(super) fn steps(mut p: &[u8]) -> Option<Vec<Step>> {
    let mut steps = Vec::new();
    while !p.is_empty() {
        if let Some(key) = p.strip_prefix(b"[\"") {
            let end = key.windows(2).position(|w| w == b"\"]")?;
            steps.push(Step::Name(Buffer(key[..end].to_vec())));
            p = &key[end + 2..];
        } else if let Some(index) = p.strip_prefix(b"[") {
            let end = index.iter().position(|c| *c == b']')?;
            let text = std::str::from_utf8(&index[..end]).ok()?;
            if text.starts_with('+') {
                return None;
            }
            steps.push(Step::Index(text.parse().ok()?));
            p = &index[end + 1..];
        } else {
            if !steps.is_empty() {
                p = p.strip_prefix(b".")?;
            }
            let end = p.iter().position(|c| matches!(c, b'.' | b'[')).unwrap_or(p.len());
            if end == 0 {
                return None;
            }
            steps.push(Step::Name(Buffer(p[..end].to_vec())));
            p = &p[end..];
        }
    }
    Some(steps)
}

/// How many steps, or -1.
#[no_mangle]
pub unsafe extern "C" fn fogu_json_path(path: Str) -> i64 {
    let Some(steps) = steps(bytes(path)) else { return -1 };
    *STEPS.get() = steps;
    STEPS.get().len() as i64
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_step_is_index(i: i64) -> i64 {
    matches!(STEPS.get()[i as usize], Step::Index(_)).into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_step_index(i: i64) -> i64 {
    if let Step::Index(n) = STEPS.get()[i as usize] { n } else { 0 }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_step_name(i: i64) -> Str {
    if let Step::Name(name) = &mut STEPS.get()[i as usize] { name.pointer() } else { c"".as_ptr() }
}

// ---- the text that is written ----

per_thread! { static OUT: Buffer = Buffer::new(); }

#[no_mangle]
pub unsafe extern "C" fn fogu_json_out_start() {
    OUT.get().0.clear();
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_out() -> Str {
    OUT.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_out_raw(text: Str) {
    OUT.get().add(bytes(text));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_out_line(depth: i64) {
    let out = OUT.get();
    out.add("\n");
    for _ in 0..depth {
        out.add("  ");
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_out_text(text: Str) {
    quote(OUT.get(), bytes(text));
}

/// Text as JSON writes it.
pub(crate) fn quote(out: &mut Buffer, text: &[u8]) {
    out.add("\"");
    for run in text.split_inclusive(|c| matches!(c, b'"' | b'\\' | 0..0x20)) {
        let (last, plain) = run.split_last().unwrap_or((&b' ', &[]));
        let name = match last {
            b'\n' => b'n',
            b'\t' => b't',
            b'\r' => b'r',
            8 => b'b',
            12 => b'f',
            b'"' | b'\\' => *last,
            0..0x20 => {
                out.add(plain);
                out.add(format!("\\u{last:04x}"));
                continue;
            }
            _ => {
                out.add(run);
                continue;
            }
        };
        out.add(plain);
        out.add([b'\\', name]);
    }
    out.add("\"");
}

#[no_mangle]
pub unsafe extern "C" fn fogu_json_stop(message: Str) {
    die(bytes(message))
}
