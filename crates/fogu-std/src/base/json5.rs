//! `fogu:json5`: reads JSON5 (<https://spec.json5.org>) and writes its keys and texts.

use super::tree::{give, place, Token, DEEPEST, LEVELS, ZERO};
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};

type R<T> = Result<T, &'static str>;

const NUMBER: &str = "invalid number";
const ESCAPE: &str = "invalid escape";

struct Parser<'a> {
    source: &'a str,
    at: usize,
    out: Vec<Token>,
}

fn starts_name(c: char) -> bool {
    c == '$' || c == '_' || c.is_alphabetic()
}
fn in_name(c: char) -> bool {
    starts_name(c) || c.is_alphanumeric() || matches!(c, '\u{200C}' | '\u{200D}')
}
fn is_space(c: char) -> bool {
    c == '\u{FEFF}' || (c.is_whitespace() && c != '\u{85}')
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.source[self.at..].chars().next()
    }

    fn take(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn skip(&mut self) -> R<()> {
        loop {
            let rest = &self.source[self.at..];
            self.at += if rest.starts_with("//") {
                rest.find(['\n', '\r', '\u{2028}', '\u{2029}']).unwrap_or(rest.len())
            } else if rest.starts_with("/*") {
                2 + rest[2..].find("*/").ok_or("the comment has no end")? + 2
            } else {
                match rest.chars().next() {
                    Some(c) if is_space(c) => c.len_utf8(),
                    _ => return Ok(()),
                }
            };
        }
    }

    fn value(&mut self, depth: usize) -> R<()> {
        self.skip()?;
        let start = self.at;
        match self.peek() {
            Some('{' | '[') if depth >= DEEPEST => Err(LEVELS),
            Some('{') => self.object(depth),
            Some('[') => self.array(depth),
            Some('"' | '\'') => {
                let text = self.text()?;
                self.out.push(Token::Text(text));
                Ok(())
            }
            Some(c) if c.is_ascii_digit() || matches!(c, '.' | '+' | '-') => {
                let number = self.number().inspect_err(|_| self.at = start)?;
                self.out.push(number);
                Ok(())
            }
            Some(c) if starts_name(c) => {
                let name = self.name()?;
                self.out.push(match name.as_slice() {
                    b"null" => Token::Null,
                    b"true" => Token::Bool(true),
                    b"false" => Token::Bool(false),
                    b"Infinity" => Token::Float(f64::INFINITY),
                    b"NaN" => Token::Float(f64::NAN),
                    _ => {
                        self.at = start;
                        return Err("expected a value: a text goes between quotes");
                    }
                });
                Ok(())
            }
            None => Err("the text ends too soon"),
            _ => Err("expected a value"),
        }
    }

    fn array(&mut self, depth: usize) -> R<()> {
        self.at += 1;
        self.out.push(Token::List);
        loop {
            self.skip()?;
            if self.peek() == Some(']') {
                break;
            }
            self.value(depth + 1)?;
            self.skip()?;
            match self.peek() {
                Some(',') => self.at += 1,
                Some(']') => {}
                None => return Err("the text ends too soon"),
                _ => return Err("expected ',' or ']'"),
            }
        }
        self.at += 1;
        self.out.push(Token::End);
        Ok(())
    }

    fn object(&mut self, depth: usize) -> R<()> {
        self.at += 1;
        self.out.push(Token::Map);
        loop {
            self.skip()?;
            let key = match self.peek() {
                Some('}') => break,
                Some('"' | '\'') => self.text()?,
                Some(c) if starts_name(c) || c == '\\' => self.name()?,
                None => return Err("the text ends too soon"),
                _ => return Err("expected a key"),
            };
            self.out.push(Token::Key(key));
            self.skip()?;
            if self.peek() != Some(':') {
                return Err("expected ':'");
            }
            self.at += 1;
            self.value(depth + 1)?;
            self.skip()?;
            match self.peek() {
                Some(',') => self.at += 1,
                Some('}') => {}
                None => return Err("the text ends too soon"),
                _ => return Err("expected ',' or '}'"),
            }
        }
        self.at += 1;
        self.out.push(Token::End);
        Ok(())
    }

    /// A key without quotes, or a word.
    fn name(&mut self) -> R<Vec<u8>> {
        let mut name = String::new();
        while let Some(c) = self.peek() {
            let start = self.at;
            let c = if c == '\\' {
                self.at += 1;
                if self.take() != Some('u') {
                    self.at = start;
                    return Err(ESCAPE);
                }
                self.unicode().inspect_err(|_| self.at = start)?
            } else if in_name(c) {
                self.at += c.len_utf8();
                c
            } else {
                break;
            };
            if !(if name.is_empty() { starts_name(c) } else { in_name(c) }) {
                self.at = start;
                return Err("this character cannot be in a key without quotes");
            }
            name.push(c);
        }
        Ok(name.into_bytes())
    }

    fn hex(&mut self, digits: usize) -> R<u32> {
        let text = self.source.get(self.at..self.at + digits).filter(|t| t.bytes().all(|b| b.is_ascii_hexdigit())).ok_or(ESCAPE)?;
        self.at += digits;
        u32::from_str_radix(text, 16).map_err(|_| ESCAPE)
    }

    /// After `\u`: with the other half, if it is one of a pair.
    fn unicode(&mut self) -> R<char> {
        let mut code = self.hex(4)?;
        if (0xD800..0xDC00).contains(&code) && self.source[self.at..].starts_with("\\u") {
            self.at += 2;
            let low = self.hex(4)?;
            if !(0xDC00..0xE000).contains(&low) {
                return Err(ESCAPE);
            }
            code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
        }
        char::from_u32(code).ok_or(ESCAPE)
    }

    fn text(&mut self) -> R<Vec<u8>> {
        let quote = self.take();
        let mut out = String::new();
        loop {
            let start = self.at;
            match self.take() {
                None => return Err("the text has no end"),
                c if c == quote => return Ok(out.into_bytes()),
                Some('\n' | '\r') => {
                    self.at = start;
                    return Err("a line ends inside a text: write \\n, or \\ at its end");
                }
                Some('\\') => {
                    if let Some(c) = self.escape().inspect_err(|_| self.at = start)? {
                        out.push(c);
                    }
                }
                Some('\0') => {
                    self.at = start;
                    return Err(ZERO);
                }
                Some(c) => out.push(c),
            }
        }
    }

    fn escape(&mut self) -> R<Option<char>> {
        let c = match self.take().ok_or("the text has no end")? {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{C}',
            'v' => '\u{B}',
            'x' => char::from_u32(self.hex(2)?).ok_or(ESCAPE)?,
            'u' => self.unicode()?,
            '0' if !self.peek().is_some_and(|c| c.is_ascii_digit()) => '\0',
            '0'..='9' => return Err(ESCAPE),
            '\r' => {
                if self.peek() == Some('\n') {
                    self.at += 1;
                }
                return Ok(None);
            }
            '\n' | '\u{2028}' | '\u{2029}' => return Ok(None),
            c => c,
        };
        if c == '\0' { Err(ZERO) } else { Ok(Some(c)) }
    }

    fn digits(&mut self) -> usize {
        let run = self.source[self.at..].bytes().take_while(u8::is_ascii_digit).count();
        self.at += run;
        run
    }

    fn number(&mut self) -> R<Token> {
        let negative = self.peek() == Some('-');
        if matches!(self.peek(), Some('+' | '-')) {
            self.at += 1;
        }
        let sign = if negative { -1.0 } else { 1.0 };
        let rest = &self.source[self.at..];
        for (word, value) in [("Infinity", f64::INFINITY), ("NaN", f64::NAN)] {
            if rest.starts_with(word) {
                self.at += word.len();
                return self.ended(Token::Float(sign * value));
            }
        }
        let start = self.at;
        if rest.starts_with("0x") || rest.starts_with("0X") {
            let run = rest[2..].bytes().take_while(u8::is_ascii_hexdigit).count();
            let digits = &rest[2..2 + run];
            self.at += 2 + run;
            if run == 0 {
                return Err(NUMBER);
            }
            let whole = i128::from_str_radix(digits, 16).ok().and_then(|n| i64::try_from(if negative { -n } else { n }).ok());
            let float = || digits.bytes().fold(0.0, |v: f64, d| v * 16.0 + f64::from(char::from(d).to_digit(16).unwrap_or(0)));
            return self.finite(whole, float() * sign);
        }
        let whole = self.digits();
        if whole > 1 && rest.starts_with('0') {
            return Err(NUMBER);
        }
        let mut is_int = true;
        if self.peek() == Some('.') {
            is_int = false;
            self.at += 1;
            if whole + self.digits() == 0 {
                return Err(NUMBER);
            }
        } else if whole == 0 {
            return Err(NUMBER);
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            is_int = false;
            self.at += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.at += 1;
            }
            if self.digits() == 0 {
                return Err(NUMBER);
            }
        }
        let text = &self.source[start..self.at];
        let int = if is_int { text.parse::<i128>().ok().and_then(|n| i64::try_from(if negative { -n } else { n }).ok()) } else { None };
        // Rust reads `5.` and `.5` too
        let float: f64 = text.parse().map_err(|_| NUMBER)?;
        self.finite(int, float * sign)
    }

    /// An int that does not fit is a float, as in `fogu:json`.
    fn finite(&self, int: Option<i64>, float: f64) -> R<Token> {
        match int {
            Some(int) => self.ended(Token::Int(int)),
            None if float.is_finite() => self.ended(Token::Float(float)),
            None => Err("the number is too large"),
        }
    }

    fn ended(&self, token: Token) -> R<Token> {
        if self.peek().is_some_and(in_name) { Err(NUMBER) } else { Ok(token) }
    }
}

pub fn read(source: &[u8]) -> Result<Vec<Token>, String> {
    let said = |at: usize, why: &str| format!("invalid JSON5 at {}: {why}", place(source, at));
    let text = std::str::from_utf8(source).map_err(|e| said(e.valid_up_to(), "the text is not UTF-8"))?;
    let mut p = Parser { source: text, at: 0, out: Vec::new() };
    let result = p.value(0).and_then(|()| p.skip()).and_then(|()| if p.at == text.len() { Ok(()) } else { Err("there is something after the value") });
    match result {
        Ok(()) => Ok(p.out),
        Err(why) => Err(said(p.at, why)),
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_json5_read(text: Str) -> i64 {
    give(read(bytes(text)))
}

// ---- the text that is written ----

per_thread! { static OUT: Buffer = Buffer::new(); }

#[no_mangle]
pub unsafe extern "C" fn fogu_json5_out_start() {
    OUT.get().0.clear();
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json5_out() -> Str {
    OUT.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json5_out_raw(text: Str) {
    OUT.get().add(bytes(text));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json5_out_line(depth: i64) {
    OUT.get().add("\n");
    OUT.get().add("  ".repeat(depth.max(0) as usize));
}

/// Between double quotes, or single ones where that needs fewer `\`.
#[no_mangle]
pub unsafe extern "C" fn fogu_json5_out_text(text: Str) {
    let text = String::from_utf8_lossy(bytes(text));
    let quote = if text.matches('"').count() > text.matches('\'').count() { '\'' } else { '"' };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{C}' => out.push_str("\\f"),
            '\u{B}' => out.push_str("\\v"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\x{:02x}", u32::from(c))),
            c if c == quote => out.extend(['\\', c]),
            c => out.push(c),
        }
    }
    out.push(quote);
    OUT.get().add(out);
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json5_out_key(name: Str) {
    let name = bytes(name);
    let plain = std::str::from_utf8(name).is_ok_and(|n| n.starts_with(starts_name) && n.chars().all(in_name));
    if plain { OUT.get().add(name) } else { fogu_json5_out_text(name.as_ptr().cast()) }
}
