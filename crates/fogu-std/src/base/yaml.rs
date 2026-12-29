//! `fogu:yaml`: YAML 1.2 with its core schema. `saphyr-parser` gives the events of the text; here they become values.

use super::tree::{give, Token, DEEPEST, LEVELS, ZERO};
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};
use saphyr_parser::{Event, Parser, ScalarStyle, Tag};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// The most values that the aliases of a text may add: each one copies what its anchor has, and a few lines of
/// aliases of aliases would fill the memory.
const COPIED: usize = 1_000_000;

type Tagged<'a> = Option<Cow<'a, Tag>>;

/// What a plain text is, in the core schema.
fn plain(s: &str) -> Token {
    match s {
        "" | "~" | "null" | "Null" | "NULL" => return Token::Null,
        "true" | "True" | "TRUE" => return Token::Bool(true),
        "false" | "False" | "FALSE" => return Token::Bool(false),
        ".nan" | ".NaN" | ".NAN" => return Token::Float(f64::NAN),
        _ => {}
    }
    let text = || Token::Text(s.as_bytes().to_vec());
    let based = |digits: &str, base: u32| {
        // an int that does not fit is a text: a float would lose digits of what may be an identifier
        if digits.bytes().all(|b| char::from(b).is_digit(base)) { i64::from_str_radix(digits, base).map_or_else(|_| text(), Token::Int) } else { text() }
    };
    if let Some(digits) = s.strip_prefix("0x") {
        return based(digits, 16);
    }
    if let Some(digits) = s.strip_prefix("0o") {
        return based(digits, 8);
    }
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    if matches!(body, ".inf" | ".Inf" | ".INF") {
        return Token::Float(if s.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if !body.is_empty() && body.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse().map_or_else(|_| text(), Token::Int);
    }
    // [-+]? ( \. [0-9]+ | [0-9]+ ( \. [0-9]* )? ) ( [eE] [-+]? [0-9]+ )?
    let (number, power) = body.split_once(['e', 'E']).map_or((body, None), |(n, p)| (n, Some(p)));
    let (whole, part) = number.split_once('.').map_or((number, None), |(w, p)| (w, Some(p)));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let right = digits(whole)
        && part.is_none_or(digits)
        && !(whole.is_empty() && part.is_none_or(str::is_empty))
        && power.is_none_or(|p| { let p = p.strip_prefix(['+', '-']).unwrap_or(p); !p.is_empty() && digits(p) });
    match s.parse::<f64>() {
        Ok(f) if right && f.is_finite() => Token::Float(f),
        _ => text(),
    }
}

fn scalar(value: &str, style: ScalarStyle, tag: &Tagged) -> Result<Token, String> {
    if value.contains('\0') {
        return Err(ZERO.into());
    }
    let text = || Token::Text(value.as_bytes().to_vec());
    let Some(tag) = tag else {
        return Ok(if style == ScalarStyle::Plain { plain(value) } else { text() });
    };
    if tag.handle == "!" && tag.suffix.is_empty() || tag.handle.is_empty() && tag.suffix == "!" {
        return Ok(text());
    }
    let kind = if tag.is_yaml_core_schema() { tag.suffix.as_str() } else { "" };
    match (kind, plain(value)) {
        ("str", _) => Ok(text()),
        ("null", t @ Token::Null) | ("bool", t @ Token::Bool(_)) | ("int", t @ Token::Int(_)) | ("float", t @ Token::Float(_)) => Ok(t),
        ("float", Token::Int(i)) => Ok(Token::Float(i as f64)),
        ("null" | "bool" | "int" | "float", _) => Err(format!("'{value}' is not of the type !!{kind}")),
        _ => Err(unknown(tag)),
    }
}

fn unknown(tag: &Tag) -> String {
    let handle = if tag.is_yaml_core_schema() { "!!" } else { &tag.handle };
    format!("the tag '{handle}{}' is not supported", tag.suffix)
}

fn only(tag: &Tagged, kind: &str) -> Result<(), String> {
    match tag {
        Some(t) if !(t.is_yaml_core_schema() && t.suffix == kind) => Err(unknown(t)),
        _ => Ok(()),
    }
}

/// A list or map that has not ended.
struct Open {
    /// The keys of a map, and if the next value is one.
    map: Option<(HashSet<Vec<u8>>, bool)>,
    anchor: usize,
    start: usize,
}

#[derive(Default)]
struct Reader {
    out: Vec<Token>,
    open: Vec<Open>,
    anchors: HashMap<usize, Range<usize>>,
    copied: usize,
}

impl Reader {
    /// The next thing is a key: `written` is its text, if it can be one. False if it is a value.
    fn key(&mut self, written: Option<&str>) -> Result<bool, String> {
        let Some(Open { map: Some((keys, expected)), .. }) = self.open.last_mut() else { return Ok(false) };
        *expected = !*expected;
        if *expected {
            return Ok(false); // it was the value of the last key
        }
        let written = written.ok_or("a key must be a text, a number or another simple value")?;
        if written.contains('\0') {
            return Err(ZERO.into());
        }
        if !keys.insert(written.into()) {
            return Err(format!("the key '{written}' is there twice"));
        }
        self.out.push(Token::Key(written.into()));
        Ok(true)
    }

    fn begin(&mut self, map: bool, anchor: usize) -> Result<(), String> {
        self.key(None)?;
        if self.open.len() >= DEEPEST {
            return Err(LEVELS.into());
        }
        self.open.push(Open { map: map.then(|| (HashSet::new(), true)), anchor, start: self.out.len() });
        self.out.push(if map { Token::Map } else { Token::List });
        Ok(())
    }

    fn take(&mut self, event: Event) -> Result<(), String> {
        match event {
            Event::Scalar(value, style, anchor, tag) => {
                // the key is as it is written, also a number
                if self.key(Some(&value))? {
                    return if anchor == 0 { Ok(()) } else { Err("a key with an anchor is not supported".into()) };
                }
                let token = scalar(&value, style, &tag)?;
                let start = self.out.len();
                self.out.push(token);
                if anchor != 0 {
                    self.anchors.insert(anchor, start..start + 1);
                }
            }
            Event::SequenceStart(anchor, tag) => {
                only(&tag, "seq")?;
                self.begin(false, anchor)?;
            }
            Event::MappingStart(anchor, tag) => {
                only(&tag, "map")?;
                self.begin(true, anchor)?;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                self.out.push(Token::End);
                if let Some(ended) = self.open.pop() {
                    if ended.anchor != 0 {
                        self.anchors.insert(ended.anchor, ended.start..self.out.len());
                    }
                }
            }
            Event::Alias(anchor) => {
                self.key(None)?;
                let range = self.anchors.get(&anchor).cloned().ok_or("an alias inside what it repeats")?;
                self.copied += range.len();
                if self.copied > COPIED {
                    return Err(format!("the aliases repeat more than {COPIED} values"));
                }
                let deepest = self.out[range.clone()].iter().scan(0usize, |level, t| {
                    match t {
                        Token::Map | Token::List => *level += 1,
                        Token::End => *level -= 1,
                        _ => {}
                    }
                    Some(*level)
                });
                if self.open.len() + deepest.max().unwrap_or(0) > DEEPEST {
                    return Err(LEVELS.into());
                }
                self.out.extend_from_within(range);
            }
            _ => {}
        }
        Ok(())
    }
}

/// `all`: a list with each document. Otherwise there is one at most, and a text without any is null.
pub fn read(source: &[u8], all: bool) -> Result<Vec<Token>, String> {
    let text = std::str::from_utf8(source).map_err(|e| format!("invalid YAML at {}: the text is not UTF-8", super::tree::place(source, e.valid_up_to())))?;
    let mut r = Reader::default();
    let mut documents = 0;
    if all {
        r.out.push(Token::List);
    }
    for event in Parser::new_from_str(text) {
        let (event, span) = event.map_err(|e| said(e.marker().line(), e.marker().col(), e.info()))?;
        if matches!(event, Event::DocumentStart(_)) {
            documents += 1;
            r.anchors.clear();
        }
        let result = if documents > 1 && !all { Err("there is more than one document: use parseAll".into()) } else { r.take(event) };
        result.map_err(|why| said(span.start.line(), span.start.col(), &why))?;
    }
    if all {
        r.out.push(Token::End);
    } else if r.out.is_empty() {
        r.out.push(Token::Null);
    }
    Ok(r.out)
}

fn said(line: usize, column: usize, why: &str) -> String {
    format!("invalid YAML at line {line}, column {}: {why}", column + 1)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_yaml_read(text: Str, all: i64) -> i64 {
    give(read(bytes(text), all != 0))
}

// ---- the text that is written ----

per_thread! { static OUT: Buffer = Buffer::new(); }

#[no_mangle]
pub unsafe extern "C" fn fogu_yaml_out_start() {
    OUT.get().0.clear();
}
#[no_mangle]
pub unsafe extern "C" fn fogu_yaml_out() -> Str {
    OUT.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_yaml_out_raw(text: Str) {
    OUT.get().add(bytes(text));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_yaml_out_line(depth: i64) {
    OUT.get().add("\n");
    OUT.get().add("  ".repeat(depth.max(0) as usize));
}

/// Can it be without quotes, and be read as the same text by YAML 1.2 and by the older 1.1?
fn bare(s: &str) -> bool {
    let first = s.chars().next().is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '/' | '.' | '+'));
    let number = |c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | '_' | ':' | 'e' | 'E' | 'x' | 'o' | 'T' | 'Z' | ' ');
    first
        && !s.ends_with([' ', ':'])
        && !s.contains(": ")
        && !s.contains(" #")
        && !s.chars().any(|c| c.is_control() || matches!(c, '\u{FEFF}' | '\u{2028}' | '\u{2029}'))
        && matches!(plain(s), Token::Text(_))
        && !(s.starts_with(|c: char| c.is_ascii_digit() || c == '+' || c == '.') && s.chars().all(number))
        && !matches!(s.to_ascii_lowercase().as_str(), "y" | "n" | "yes" | "no" | "on" | "off" | "true" | "false" | "null")
}

#[no_mangle]
pub unsafe extern "C" fn fogu_yaml_out_text(text: Str) {
    let s = String::from_utf8_lossy(bytes(text));
    let out = OUT.get();
    if bare(&s) {
        return out.add(s.as_bytes());
    }
    out.add("\"");
    for c in s.chars() {
        match c {
            '"' => out.add("\\\""),
            '\\' => out.add("\\\\"),
            '\n' => out.add("\\n"),
            '\t' => out.add("\\t"),
            '\r' => out.add("\\r"),
            c if c.is_control() || matches!(c, '\u{FEFF}' | '\u{2028}' | '\u{2029}') => out.add(format!("\\u{:04x}", u32::from(c))),
            c => out.add(c.encode_utf8(&mut [0; 4])),
        }
    }
    out.add("\"");
}
