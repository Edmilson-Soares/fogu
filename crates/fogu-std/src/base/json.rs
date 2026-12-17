//! `fogu:json`: from text to `any`, and back. And the methods that take the path to a value:
//! `d.text("user.tags[0]")`.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::any::*;
use crate::runtime::bytes::view;
use crate::runtime::list::items;
use crate::runtime::map::{entries, fogu_map_find, fogu_map_new};
use crate::runtime::output::die;
use crate::runtime::number::{self, Digits};
use crate::runtime::text::{bytes, string, Str};

// ---- reading ----

struct Reader<'a> {
    source: &'a [u8],
    at: usize,
    token: Buffer,
    integer: i64,
    number: f64,
}

type Read<T = u8> = Result<T, &'static str>;

const DEEPEST: usize = 200;

impl Reader<'_> {
    /// The character `n` places ahead; 0 at the end, which no text has inside.
    fn peek(&self, n: usize) -> u8 {
        self.source.get(self.at + n).copied().unwrap_or(0)
    }

    /// What is wrong, with its line and column.
    fn problem(&self, why: &str) -> String {
        let (mut line, mut column) = (1, 1);
        for c in &self.source[..self.at] {
            match c {
                b'\n' => (line, column) = (line + 1, 1),
                c if c & 0xC0 != 0x80 => column += 1,
                _ => {}
            }
        }
        format!("invalid JSON at line {line}, column {column}: {why}")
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
    fn next(&mut self) -> Read {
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

    /// `token` is already read. A key that is repeated keeps the last value.
    unsafe fn value(&mut self, token: u8, depth: usize) -> Read<Any> {
        match token {
            b's' => Ok(new_text(&self.token.0)),
            b'i' => Ok(make(Value::Int(self.integer))),
            b'f' => Ok(make(Value::Float(self.number))),
            b't' => Ok(make(Value::Bool(self.integer != 0))),
            b'n' => Ok(NIL),
            b'[' | b'{' if depth >= DEEPEST => Err("too many levels"),
            b'[' => {
                let list = new_list(&[]);
                self.fill(list, b']', depth).inspect_err(|_| fogu_any_release(list))?;
                Ok(list)
            }
            b'{' => {
                let map = make(Value::Map(fogu_map_new(1)));
                self.fill(map, b'}', depth).inspect_err(|_| fogu_any_release(map))?;
                Ok(map)
            }
            b'z' => Err("the text ends too soon"),
            _ => Err("expected a value"),
        }
    }

    /// The elements of a list or map, up to `end`.
    unsafe fn fill(&mut self, whole: Any, end: u8, depth: usize) -> Read<()> {
        let mut token = self.next()?;
        if token == end {
            return Ok(());
        }
        loop {
            match read(whole) {
                Value::Map(m) => {
                    if token != b's' {
                        return Err("expected a key, between quotes");
                    }
                    let mut key = Buffer(std::mem::take(&mut self.token.0));
                    if self.next()? != b':' {
                        return Err("expected ':'");
                    }
                    let token = self.next()?;
                    let v = self.value(token, depth + 1)?;
                    put(m, key.pointer(), v);
                }
                Value::List(l) => add(l, self.value(token, depth + 1)?),
                _ => {}
            }
            match self.next()? {
                b',' => token = self.next()?,
                c if c == end => return Ok(()),
                _ => return Err(if end == b']' { "expected ',' or ']'" } else { "expected ',' or '}'" }),
            }
        }
    }

    /// The whole text must be one value.
    unsafe fn whole(&mut self) -> Read<Any> {
        let token = self.next()?;
        let v = self.value(token, 0)?;
        match self.next() {
            Ok(b'z') => Ok(v),
            after => {
                fogu_any_release(v);
                Err(after.err().unwrap_or("there is something after the value"))
            }
        }
    }
}

per_thread! { static PROBLEM: Buffer = Buffer::new(); }

/// 0 if it is not JSON (`fogu_json_problem`).
#[no_mangle]
pub unsafe extern "C" fn fogu_json_parse(text: Str) -> Any {
    let mut r = Reader { source: bytes(text), at: 0, token: Buffer::new(), integer: 0, number: 0.0 };
    // JSON is UTF-8 (RFC 8259)
    if let Err(e) = std::str::from_utf8(r.source) {
        r.at = e.valid_up_to();
        PROBLEM.get().set(r.problem("the text is not valid UTF-8"));
        return 0;
    }
    r.whole().unwrap_or_else(|why| {
        PROBLEM.get().set(r.problem(why));
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_problem() -> Str {
    PROBLEM.get().pointer()
}

// ---- paths: user.tags[0]["a key"] ----

enum Step {
    Index(i64),
    Name(Buffer),
}

fn steps(mut p: &[u8]) -> Option<Vec<Step>> {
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

/// What is there, which is still of `v`; "" is the value itself.
unsafe fn at(mut v: Any, path: &[u8]) -> Result<Any, String> {
    let shown = String::from_utf8_lossy(path);
    for step in steps(path).ok_or_else(|| format!("JSON: '{shown}' is not a path"))? {
        let found = match (read(v), step) {
            (Value::List(l), Step::Index(i)) => {
                let i = if i < 0 { i + items(l).len() as i64 } else { i };
                usize::try_from(i).ok().and_then(|i| items(l).get(i)).copied()
            }
            (Value::Map(m), Step::Name(mut name)) => (fogu_map_find(m, name.pointer() as i64) as *const Any).as_ref().copied(),
            _ => None,
        };
        v = found.ok_or_else(|| format!("JSON: there is no '{shown}'"))?;
    }
    Ok(v)
}

unsafe fn kind(v: Any) -> &'static str {
    match read(v) {
        Value::Nil => "null",
        Value::Text(_) => "text",
        Value::List(_) | Value::Pair(_) => "array",
        Value::Map(_) => "object",
        other => other.name(),
    }
}

/// The methods of a value of JSON: they give it and an error, if it is not there or is of another kind.
pub unsafe fn method(v: Any, name: &str, args: &[Any]) -> Option<Any> {
    let set = |value: Any| {
        if let Value::Text(key) = read(args[0]) {
            fogu_any_set_field(v, key, value);
        }
        NIL
    };
    let path = match (name, args) {
        ("stringify", []) => return Some(new_text(written(v, None))),
        ("pretty", []) => return Some(new_text(written(v, Some(0)))),
        ("setText" | "setInt" | "setFloat" | "setBool", [_, value]) => return Some(set(*value)),
        ("setNull", [_]) => return Some(set(NIL)),
        ("kind" | "text" | "int" | "float" | "bool" | "size" | "keys", [path]) => match read(*path) {
            Value::Text(path) => bytes(path),
            _ => return None,
        },
        _ => return None,
    };
    let found = at(v, path);
    if name == "kind" {
        return Some(new_text(found.map_or("", |v| kind(v))));
    }
    let result = found.and_then(|found| {
        Ok(match (name, read(found)) {
            ("text", Value::Text(_)) | ("int", Value::Int(_)) | ("float", Value::Float(_)) | ("bool", Value::Bool(_)) => retain(found),
            ("float", Value::Int(i)) => make(Value::Float(i as f64)),
            ("size", Value::List(_) | Value::Map(_)) => make(Value::Int(fogu_any_len(found))),
            ("keys", Value::Map(_)) => make(Value::List(fogu_any_items(found))),
            _ => {
                let wanted = match name {
                    "size" => "array",
                    "keys" => "object",
                    other => other,
                };
                return Err(format!("JSON: '{}' is {}, not {wanted}", String::from_utf8_lossy(path), kind(found)));
            }
        })
    });
    let (value, error) = match result {
        Ok(value) => (value, NIL),
        Err(why) => (NIL, make(Value::Error(string([why.as_bytes()])))),
    };
    let pair = fogu_any_pair(value, error);
    fogu_any_release(value);
    fogu_any_release(error);
    Some(pair)
}

// ---- writing ----

per_thread! { static OUT: Buffer = Buffer::new(); }

/// With two spaces for each level if it is `pretty`.
#[no_mangle]
pub unsafe extern "C" fn fogu_json_text(v: Any, pretty: i64) -> Str {
    OUT.get().0 = written(v, (pretty != 0).then_some(0));
    OUT.get().pointer()
}

unsafe fn written(v: Any, depth: Option<usize>) -> Vec<u8> {
    let mut out = Vec::new();
    write_value(v, depth, 0, &mut out);
    out
}

/// `depth`: the level of the lines, if it is not written in one. `level`: that of the value.
unsafe fn write_value(v: Any, depth: Option<usize>, level: usize, out: &mut Vec<u8>) {
    if level > DEEPEST {
        die("json.stringify: the value contains itself (a cycle) or is nested too deeply");
    }
    let line = |out: &mut Vec<u8>, depth: Option<usize>| {
        if let Some(depth) = depth {
            out.push(b'\n');
            out.extend(std::iter::repeat_n(b' ', depth * 2));
        }
    };
    let inner = depth.map(|d| d + 1);
    let next = |out: &mut Vec<u8>, i: usize| {
        if i > 0 {
            out.push(b',');
        }
        line(out, inner);
    };
    let last = |out: &mut Vec<u8>, length: usize, end: u8| {
        if length > 0 {
            line(out, depth);
        }
        out.push(end);
    };
    match read(v) {
        Value::Nil => out.extend_from_slice(b"null"),
        Value::Bool(b) => out.extend_from_slice(if b { b"true" } else { b"false" }),
        Value::Int(i) => out.extend_from_slice(Digits::of(i).as_ref()),
        // JSON has no NaN nor infinity
        Value::Float(f) if !f.is_finite() => out.extend_from_slice(b"null"),
        Value::Float(f) => out.extend_from_slice(number::float(f).as_ref()),
        Value::Text(s) => write_text(bytes(s), out),
        Value::Error(_) => write_text(b"<error>", out),
        Value::Function(_) => write_text(b"<fn>", out),
        Value::Struct(_) => write_text(b"<struct>", out),
        Value::Channel(_) => write_text(b"<chan>", out),
        Value::Bytes(b) => {
            let all: Vec<String> = view(b).iter().map(u8::to_string).collect();
            out.extend_from_slice(format!("[{}]", all.join(",")).as_bytes());
        }
        Value::List(l) | Value::Pair(l) => {
            out.push(b'[');
            for (i, v) in items(l).iter().enumerate() {
                next(out, i);
                write_value(*v, inner, level + 1, out);
            }
            last(out, items(l).len(), b']');
        }
        Value::Map(m) => {
            out.push(b'{');
            for (i, (key, v)) in sorted(m).into_iter().enumerate() {
                next(out, i);
                write_text(bytes(key), out);
                out.extend_from_slice(if depth.is_some() { b": " } else { b":" });
                write_value(*v, inner, level + 1, out);
            }
            last(out, entries(m).len(), b'}');
        }
    }
}

fn write_text(text: &[u8], out: &mut Vec<u8>) {
    out.push(b'"');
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
                out.extend_from_slice(plain);
                out.extend_from_slice(format!("\\u{last:04x}").as_bytes());
                continue;
            }
            _ => {
                out.extend_from_slice(run);
                continue;
            }
        };
        out.extend_from_slice(plain);
        out.extend_from_slice(&[b'\\', name]);
    }
    out.push(b'"');
}
