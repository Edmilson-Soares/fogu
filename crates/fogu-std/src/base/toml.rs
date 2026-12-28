//! `fogu:toml`: reads TOML 1.0 into a tree, which the program takes value by value, and writes keys and texts.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};
use std::collections::BTreeMap;

/// Levels of arrays and tables, one inside the other: as in `fogu:json`.
const DEEPEST: usize = 200;
/// The largest text that is read.
const LARGEST: usize = 16 << 20;

const LEVELS: &str = "too many levels";
const NUMBER: &str = "invalid number";
const ESCAPE: &str = "invalid escape";

type R<T> = Result<T, String>;

enum Value {
    Text(Vec<u8>),
    Int(i64),
    Float(f64),
    Bool(bool),
    /// `true` for the one that `[[name]]` makes, which may still grow.
    Array(Vec<Value>, bool),
    Table(Table),
}

/// Made by the path of a header, as `a` in `[a.b]`: `[a]` may still come.
const NOBODY: u32 = 0;
/// Made by `[name]`.
const HEADER: u32 = u32::MAX;

#[derive(Default)]
struct Table {
    /// In the order of the text.
    entries: Vec<(Vec<u8>, Value)>,
    index: BTreeMap<Vec<u8>, usize>,
    /// `NOBODY`, `HEADER`, or the section whose dotted keys made it: only that one adds to it.
    owner: u32,
    /// Written between `{` and `}`: nothing is added after.
    closed: bool,
}

impl Table {
    fn find(&self, key: &[u8]) -> Option<usize> {
        self.index.get(key).copied()
    }

    fn add(&mut self, key: Vec<u8>, value: Value) -> usize {
        self.index.insert(key.clone(), self.entries.len());
        self.entries.push((key, value));
        self.entries.len() - 1
    }

    fn owned(owner: u32) -> Value {
        Value::Table(Table { owner, ..Table::default() })
    }
}

fn shown(key: &[u8]) -> String {
    String::from_utf8_lossy(key).into_owned()
}

fn not_a_table(key: &[u8]) -> String {
    format!("'{}' already has a value, which is not a table", shown(key))
}

/// A table in the path of a header: the one that is there, the last of an array of tables, or a new one.
fn through<'t>(table: &'t mut Table, key: Vec<u8>, level: &mut usize) -> R<&'t mut Table> {
    let i = match table.find(&key) {
        Some(i) => i,
        None => table.add(key, Table::owned(NOBODY)),
    };
    let (key, value) = &mut table.entries[i];
    match value {
        Value::Table(t) if t.closed => Err(format!("the inline table '{}' cannot grow", shown(key))),
        Value::Table(t) => {
            *level += 1;
            Ok(t)
        }
        Value::Array(items, true) => match items.last_mut() {
            Some(Value::Table(t)) => {
                *level += 2;
                Ok(t)
            }
            _ => Err(not_a_table(key)),
        },
        _ => Err(not_a_table(key)),
    }
}

/// The table of `[a.b]`, or a new one at the end of the array of `[[a.b]]`; and its level.
fn open(root: &mut Table, mut keys: Vec<Vec<u8>>, array: bool) -> R<(&mut Table, usize)> {
    let Some(last) = keys.pop() else { return Err("expected a key".into()) };
    let (mut table, mut level) = (root, 0);
    for key in keys {
        table = through(table, key, &mut level)?;
    }
    level += if array { 2 } else { 1 };
    if level >= DEEPEST {
        return Err(LEVELS.into());
    }
    let i = match table.find(&last) {
        Some(i) => i,
        None if array => table.add(last, Value::Array(Vec::new(), true)),
        None => table.add(last, Table::owned(NOBODY)),
    };
    let (key, value) = &mut table.entries[i];
    match value {
        Value::Array(items, true) if array => {
            items.push(Table::owned(HEADER));
            match items.last_mut() {
                Some(Value::Table(t)) => Ok((t, level)),
                _ => Err(not_a_table(key)),
            }
        }
        Value::Table(t) if !array && t.owner == NOBODY && !t.closed => {
            t.owner = HEADER;
            Ok((t, level))
        }
        Value::Table(_) if !array => Err(format!("the table '{}' is defined twice", shown(key))),
        _ if array => Err(format!("'{}' already has a value, which is not an array of tables", shown(key))),
        _ => Err(not_a_table(key)),
    }
}

/// `a.b.c = value` in the table of a section: `a` and `b` are tables that only this section adds to.
fn insert(mut table: &mut Table, mut keys: Vec<Vec<u8>>, value: Value, section: u32) -> R<()> {
    let Some(last) = keys.pop() else { return Err("expected a key".into()) };
    for key in keys {
        let i = match table.find(&key) {
            Some(i) => i,
            None => table.add(key, Table::owned(section)),
        };
        let (key, value) = &mut table.entries[i];
        table = match value {
            Value::Table(t) if t.closed => return Err(format!("the inline table '{}' cannot grow", shown(key))),
            Value::Table(t) if t.owner == NOBODY || t.owner == section => {
                t.owner = section;
                t
            }
            Value::Table(_) => return Err(format!("the table '{}' is already defined: a key with '.' cannot add to it", shown(key))),
            _ => return Err(not_a_table(key)),
        };
    }
    if table.find(&last).is_some() {
        return Err(format!("the key '{}' is defined twice", shown(&last)));
    }
    table.add(last, value);
    Ok(())
}

struct Parser<'a> {
    source: &'a [u8],
    at: usize,
    sections: u32,
}

fn bare(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

/// Not allowed as they are, in a text or a comment; a tab is.
fn control(c: u8) -> bool {
    matches!(c, 0..=8 | 10..=31 | 127)
}

impl Parser<'_> {
    /// The character `n` places ahead; 0 at the end.
    fn peek(&self, n: usize) -> u8 {
        self.source.get(self.at + n).copied().unwrap_or(0)
    }

    fn ended(&self) -> bool {
        self.at >= self.source.len()
    }

    fn section(&mut self) -> u32 {
        self.sections += 1;
        self.sections
    }

    fn space(&mut self) {
        while matches!(self.peek(0), b' ' | b'\t') {
            self.at += 1;
        }
    }

    /// From `#` to the end of the line.
    fn comment(&mut self) -> R<()> {
        while !self.ended() && self.peek(0) != b'\n' && (self.peek(0), self.peek(1)) != (b'\r', b'\n') {
            if control(self.peek(0)) {
                return Err("a control character in a comment".into());
            }
            self.at += 1;
        }
        Ok(())
    }

    /// Spaces, lines and comments, between the values of an array.
    fn blank(&mut self) -> R<()> {
        loop {
            match self.peek(0) {
                b' ' | b'\t' | b'\n' => self.at += 1,
                b'\r' if self.peek(1) == b'\n' => self.at += 2,
                b'#' => self.comment()?,
                _ => return Ok(()),
            }
        }
    }

    /// After a key and its value, or a header: nothing else in the line.
    fn line_end(&mut self) -> R<()> {
        self.space();
        if self.peek(0) == b'#' {
            self.comment()?;
        }
        match self.peek(0) {
            _ if self.ended() => {}
            b'\n' => self.at += 1,
            b'\r' if self.peek(1) == b'\n' => self.at += 2,
            _ => return Err("expected the end of the line".into()),
        }
        Ok(())
    }

    fn document(&mut self) -> R<Table> {
        if let Err(e) = std::str::from_utf8(self.source) {
            self.at = e.valid_up_to();
            return Err("the text is not UTF-8".into());
        }
        if self.source.starts_with(&[0xEF, 0xBB, 0xBF]) {
            self.at = 3;
        }
        let mut root = Table { owner: HEADER, ..Table::default() };
        let mut section = self.section();
        let (mut table, mut level) = (&mut root, 0);
        loop {
            self.space();
            let start = self.at;
            match self.peek(0) {
                _ if self.ended() => return Ok(root),
                b'\n' | b'\r' | b'#' => {}
                b'[' => {
                    let array = self.peek(1) == b'[';
                    self.at += if array { 2 } else { 1 };
                    let keys = self.keys()?;
                    if self.peek(0) != b']' || (array && self.peek(1) != b']') {
                        return Err(if array { "expected ']]'" } else { "expected ']'" }.into());
                    }
                    self.at += if array { 2 } else { 1 };
                    section = self.section();
                    (table, level) = open(&mut root, keys, array).inspect_err(|_| self.at = start)?;
                }
                _ => {
                    let (keys, value) = self.pair(level)?;
                    insert(table, keys, value, section).inspect_err(|_| self.at = start)?;
                }
            }
            self.line_end()?;
        }
    }

    /// `key = value`, in a table at this level.
    fn pair(&mut self, level: usize) -> R<(Vec<Vec<u8>>, Value)> {
        let start = self.at;
        let keys = self.keys()?;
        if level + keys.len() > DEEPEST {
            self.at = start;
            return Err(LEVELS.into());
        }
        if self.peek(0) != b'=' {
            return Err("expected '='".into());
        }
        self.at += 1;
        self.space();
        let value = self.value(level + keys.len())?;
        Ok((keys, value))
    }

    /// `a.b."c d"`, with the spaces around it.
    fn keys(&mut self) -> R<Vec<Vec<u8>>> {
        let mut keys = Vec::new();
        loop {
            self.space();
            if keys.len() >= DEEPEST {
                return Err(LEVELS.into());
            }
            keys.push(self.key()?);
            self.space();
            if self.peek(0) != b'.' {
                return Ok(keys);
            }
            self.at += 1;
        }
    }

    fn key(&mut self) -> R<Vec<u8>> {
        match self.peek(0) {
            quote @ (b'"' | b'\'') => {
                self.at += 1;
                self.string(quote, false)
            }
            c if bare(c) => {
                let run = self.source[self.at..].iter().take_while(|c| bare(**c)).count();
                self.at += run;
                Ok(self.source[self.at - run..self.at].to_vec())
            }
            _ => Err("expected a key".into()),
        }
    }

    fn value(&mut self, level: usize) -> R<Value> {
        match self.peek(0) {
            quote @ (b'"' | b'\'') => {
                let long = self.peek(1) == quote && self.peek(2) == quote;
                self.at += if long { 3 } else { 1 };
                if long {
                    // the line that starts right after the quotes is not in the text
                    match (self.peek(0), self.peek(1)) {
                        (b'\n', _) => self.at += 1,
                        (b'\r', b'\n') => self.at += 2,
                        _ => {}
                    }
                }
                Ok(Value::Text(self.string(quote, long)?))
            }
            b'[' | b'{' if level >= DEEPEST => Err(LEVELS.into()),
            b'[' => self.array(level),
            b'{' => self.inline(level),
            _ => self.scalar(),
        }
    }

    /// The text after its first quotes; `long` if they are three.
    fn string(&mut self, quote: u8, long: bool) -> R<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let run = self.source[self.at..].iter().take_while(|c| !matches!(**c, b'"' | b'\'' | b'\\' | 0..=31 | 127)).count();
            out.extend_from_slice(&self.source[self.at..self.at + run]);
            self.at += run;
            let c = self.peek(0);
            match c {
                _ if self.ended() => return Err("the text has no end".into()),
                _ if c == quote && !long => {
                    self.at += 1;
                    return Ok(out);
                }
                _ if c == quote => {
                    // one or two are text; so are those before the three that end it
                    let quotes = self.source[self.at..].iter().take(5).take_while(|c| **c == quote).count();
                    self.at += quotes;
                    out.resize(out.len() + if quotes < 3 { quotes } else { quotes - 3 }, quote);
                    if quotes >= 3 {
                        return Ok(out);
                    }
                }
                b'\\' if quote == b'"' => self.escape(&mut out, long)?,
                b'"' | b'\'' | b'\\' | b'\t' => {
                    out.push(c);
                    self.at += 1;
                }
                b'\n' if long => {
                    out.push(c);
                    self.at += 1;
                }
                b'\r' if long && self.peek(1) == b'\n' => {
                    out.extend_from_slice(b"\r\n");
                    self.at += 2;
                }
                b'\n' | b'\r' if !long => return Err("the text has no end".into()),
                _ => return Err("a control character in a text".into()),
            }
        }
    }

    fn escape(&mut self, out: &mut Vec<u8>, long: bool) -> R<()> {
        let plain = match self.peek(1) {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'b' => 8,
            b'f' => 12,
            c @ (b'"' | b'\\') => c,
            b'u' => return self.unicode(out, 4),
            b'U' => return self.unicode(out, 8),
            b' ' | b'\t' | b'\n' | b'\r' if long => return self.join_lines(),
            _ => return Err(ESCAPE.into()),
        };
        out.push(plain);
        self.at += 2;
        Ok(())
    }

    /// `\uXXXX` and `\UXXXXXXXX`: any character but half of a surrogate pair.
    fn unicode(&mut self, out: &mut Vec<u8>, digits: usize) -> R<()> {
        let code = (2..2 + digits).try_fold(0, |v, i| Some(v * 16 + char::from(self.peek(i)).to_digit(16)?)).ok_or(ESCAPE)?;
        if code == 0 {
            return Err("text cannot have a zero character".into());
        }
        let c = char::from_u32(code).ok_or(ESCAPE)?;
        out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        self.at += 2 + digits;
        Ok(())
    }

    /// A `\` at the end of a line: the text goes on at what is written next.
    fn join_lines(&mut self) -> R<()> {
        self.at += 1;
        self.space();
        if self.peek(0) != b'\n' && (self.peek(0), self.peek(1)) != (b'\r', b'\n') {
            return Err(ESCAPE.into());
        }
        loop {
            match self.peek(0) {
                b' ' | b'\t' | b'\n' => self.at += 1,
                b'\r' if self.peek(1) == b'\n' => self.at += 2,
                _ => return Ok(()),
            }
        }
    }

    fn array(&mut self, level: usize) -> R<Value> {
        self.at += 1;
        let mut items = Vec::new();
        loop {
            self.blank()?;
            if self.peek(0) == b']' {
                break;
            }
            if self.ended() {
                return Err("the array has no end".into());
            }
            items.push(self.value(level + 1)?);
            self.blank()?;
            match self.peek(0) {
                b',' => self.at += 1,
                b']' => break,
                _ if self.ended() => return Err("the array has no end".into()),
                _ => return Err("expected ',' or ']'".into()),
            }
        }
        self.at += 1;
        Ok(Value::Array(items, false))
    }

    /// `{ a = 1, b.c = 2 }`, in one line.
    fn inline(&mut self, level: usize) -> R<Value> {
        let section = self.section();
        let mut table = Table { closed: true, ..Table::default() };
        self.at += 1;
        self.space();
        if self.peek(0) == b'}' {
            self.at += 1;
            return Ok(Value::Table(table));
        }
        loop {
            self.space();
            let start = self.at;
            let (keys, value) = self.pair(level)?;
            insert(&mut table, keys, value, section).inspect_err(|_| self.at = start)?;
            self.space();
            match self.peek(0) {
                b',' => self.at += 1,
                b'}' => break,
                _ => return Err("expected ',' or '}'".into()),
            }
        }
        self.at += 1;
        Ok(Value::Table(table))
    }

    /// A number, `true`, `false`, a date or a time: what is written up to the next space or comma.
    fn scalar(&mut self) -> R<Value> {
        let word = |from: usize| self.source[from.min(self.source.len())..].iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(**c, b'_' | b'+' | b'-' | b'.' | b':')).count();
        let mut end = self.at + word(self.at);
        let next = |i: usize| self.source.get(end + i).copied().unwrap_or(0);
        // a date and a time may have a space between them
        if end - self.at == 10 && next(0) == b' ' && next(1).is_ascii_digit() && next(2).is_ascii_digit() && next(3) == b':' {
            end += 1 + word(end + 1);
        }
        let token = &self.source[self.at..end];
        let value = match token {
            b"" => return Err(if self.ended() { "the text ends too soon" } else { "expected a value" }.into()),
            b"true" => Value::Bool(true),
            b"false" => Value::Bool(false),
            b"inf" | b"+inf" => Value::Float(f64::INFINITY),
            b"-inf" => Value::Float(f64::NEG_INFINITY),
            b"nan" | b"+nan" | b"-nan" => Value::Float(f64::NAN),
            _ if token.get(2) == Some(&b':') || (token.get(4) == Some(&b'-') && token[..4].iter().all(u8::is_ascii_digit)) => {
                if !date_time(token) {
                    return Err("invalid date or time".into());
                }
                Value::Text(token.to_vec())
            }
            _ => number(token)?,
        };
        self.at = end;
        Ok(value)
    }
}

/// How many characters are digits, with a `_` only between two of them.
fn grouped(s: &[u8], digit: impl Fn(u8) -> bool) -> usize {
    let mut i = 0;
    while i < s.len() && (digit(s[i]) || (s[i] == b'_' && i > 0 && s[i - 1] != b'_' && s.get(i + 1).is_some_and(|c| digit(*c)))) {
        i += 1;
    }
    i
}

fn number(token: &[u8]) -> R<Value> {
    const LARGE: &str = "the number does not fit in an int";
    let (negative, digits) = match token[0] {
        b'-' => (true, &token[1..]),
        b'+' => (false, &token[1..]),
        _ => (false, token),
    };
    let radix = match digits {
        [b'0', b'x', _, ..] => 16,
        [b'0', b'o', _, ..] => 8,
        [b'0', b'b', _, ..] => 2,
        _ => 10,
    };
    if radix != 10 {
        let body = &digits[2..];
        if digits.len() != token.len() || grouped(body, |c| char::from(c).is_digit(radix)) != body.len() {
            return Err(NUMBER.into());
        }
        let mut v: i64 = 0;
        for d in body.iter().filter_map(|c| char::from(*c).to_digit(radix)) {
            v = v.checked_mul(i64::from(radix)).and_then(|v| v.checked_add(i64::from(d))).ok_or(LARGE)?;
        }
        return Ok(Value::Int(v));
    }
    let decimal = |c: u8| c.is_ascii_digit();
    let whole = grouped(digits, decimal);
    if whole == 0 || (digits[0] == b'0' && whole > 1) {
        return Err(NUMBER.into());
    }
    if whole == digits.len() {
        let mut v: i64 = 0;
        for d in digits.iter().filter(|c| **c != b'_').map(|c| i64::from(c - b'0')) {
            v = v.checked_mul(10).and_then(|v| if negative { v.checked_sub(d) } else { v.checked_add(d) }).ok_or(LARGE)?;
        }
        return Ok(Value::Int(v));
    }
    let mut i = whole;
    if digits[i] == b'.' {
        let n = grouped(&digits[i + 1..], decimal);
        if n == 0 {
            return Err(NUMBER.into());
        }
        i += 1 + n;
    }
    if i < digits.len() && digits[i] | 32 == b'e' {
        i += 1 + usize::from(matches!(digits.get(i + 1), Some(b'+' | b'-')));
        let n = grouped(&digits[i..], decimal);
        if n == 0 {
            return Err(NUMBER.into());
        }
        i += n;
    }
    if i != digits.len() {
        return Err(NUMBER.into());
    }
    let text: String = token.iter().filter(|c| **c != b'_').map(|c| char::from(*c)).collect();
    let v: f64 = text.parse().map_err(|_| NUMBER)?;
    if !v.is_finite() {
        return Err("the number is too large".into());
    }
    Ok(Value::Float(v))
}

/// Two digits at `i`, up to `most`.
fn two(s: &[u8], i: usize, most: u32) -> Option<u32> {
    let (a, b) = (char::from(*s.get(i)?).to_digit(10)?, char::from(*s.get(i + 1)?).to_digit(10)?);
    Some(a * 10 + b).filter(|v| *v <= most)
}

fn is(s: &[u8], i: usize, c: u8) -> Option<()> {
    (s.get(i) == Some(&c)).then_some(())
}

/// `1979-05-27`, a day that exists.
fn date(s: &[u8]) -> Option<()> {
    let year = s.get(..4)?.iter().try_fold(0, |v, c| Some(v * 10 + char::from(*c).to_digit(10)?))?;
    is(s, 4, b'-')?;
    let month = two(s, 5, 12).filter(|m| *m > 0)?;
    is(s, 7, b'-')?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    two(s, 8, days).filter(|d| *d > 0).map(|_| ())
}

/// `07:32:00` or `07:32:00.5`, and how long it is.
fn time(s: &[u8]) -> Option<usize> {
    two(s, 0, 23)?;
    is(s, 2, b':')?;
    two(s, 3, 59)?;
    is(s, 5, b':')?;
    two(s, 6, 60)?;
    if s.get(8) != Some(&b'.') {
        return Some(8);
    }
    let fraction = s[9..].iter().take_while(|c| c.is_ascii_digit()).count();
    (fraction > 0).then_some(9 + fraction)
}

fn date_time(s: &[u8]) -> bool {
    if s.get(2) == Some(&b':') {
        return time(s) == Some(s.len());
    }
    if date(s).is_none() {
        return false;
    }
    let rest = &s[10..];
    if rest.is_empty() {
        return true;
    }
    if !matches!(rest[0], b'T' | b't' | b' ') {
        return false;
    }
    let Some(used) = time(&rest[1..]) else { return false };
    match &rest[1 + used..] {
        b"" | b"Z" | b"z" => true,
        zone => zone.len() == 6 && matches!(zone[0], b'+' | b'-') && two(zone, 1, 23).is_some() && zone[3] == b':' && two(zone, 4, 59).is_some(),
    }
}

/// The whole text, or the problem with its line and column.
fn parse(source: &[u8]) -> R<Table> {
    let mut parser = Parser { source, at: 0, sections: 0 };
    if source.len() > LARGEST {
        return Err("invalid TOML: the text has more than 16 MiB".into());
    }
    parser.document().map_err(|why| {
        let (mut line, mut column) = (1, 1);
        for c in &source[..parser.at.min(source.len())] {
            match c {
                b'\n' => (line, column) = (line + 1, 1),
                c if c & 0xC0 != 0x80 => column += 1,
                _ => {}
            }
        }
        format!("invalid TOML at line {line}, column {column}: {why}")
    })
}

// ---- what the program takes: each value, in the order of the text ----

enum Event {
    Key(Buffer),
    Text(Buffer),
    Int(i64),
    Float(f64),
    Bool(bool),
    Open(u8),
    Close(u8),
}

fn flatten(value: Value, events: &mut Vec<Event>) {
    match value {
        Value::Text(text) => events.push(Event::Text(Buffer(text))),
        Value::Int(v) => events.push(Event::Int(v)),
        Value::Float(v) => events.push(Event::Float(v)),
        Value::Bool(v) => events.push(Event::Bool(v)),
        Value::Array(items, _) => {
            events.push(Event::Open(b'['));
            for item in items {
                flatten(item, events);
            }
            events.push(Event::Close(b']'));
        }
        Value::Table(table) => {
            events.push(Event::Open(b'{'));
            for (key, value) in table.entries {
                events.push(Event::Key(Buffer(key)));
                flatten(value, events);
            }
            events.push(Event::Close(b'}'));
        }
    }
}

struct Reader {
    events: Vec<Event>,
    at: usize,
    problem: Buffer,
}
per_thread! { static READER: Reader = Reader { events: Vec::new(), at: 0, problem: Buffer::new() }; }

/// 1 if the text is TOML: its values are then taken with `fogu_toml_next`. 0 with a problem.
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_start(text: Str) -> i64 {
    let r = READER.get();
    r.events = Vec::new();
    r.at = 0;
    match parse(bytes(text)) {
        Ok(root) => {
            flatten(Value::Table(root), &mut r.events);
            1
        }
        Err(why) => {
            r.problem.set(why);
            0
        }
    }
}
/// The character of the next value: `k` a key, `s` text, `i` int, `f` float, `t` bool, `[` `]` `{` `}`, `z` the end.
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_next() -> i64 {
    let r = READER.get();
    r.at += 1;
    let token = match r.events.get(r.at - 1) {
        Some(Event::Key(_)) => b'k',
        Some(Event::Text(_)) => b's',
        Some(Event::Int(_)) => b'i',
        Some(Event::Float(_)) => b'f',
        Some(Event::Bool(_)) => b't',
        Some(Event::Open(c) | Event::Close(c)) => *c,
        None => b'z',
    };
    // the last one is the end of the table of the whole text: nothing is kept after it
    if r.at >= r.events.len() {
        r.events = Vec::new();
        r.at = 0;
    }
    i64::from(token)
}
/// Of the key or the text that `fogu_toml_next` has just given.
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_token() -> Str {
    let r = READER.get();
    match r.at.checked_sub(1).and_then(|i| r.events.get_mut(i)) {
        Some(Event::Key(text) | Event::Text(text)) => text.pointer(),
        _ => c"".as_ptr(),
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_integer() -> i64 {
    let r = READER.get();
    match r.at.checked_sub(1).and_then(|i| r.events.get(i)) {
        Some(Event::Int(v)) => *v,
        Some(Event::Bool(v)) => i64::from(*v),
        _ => 0,
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_number() -> f64 {
    let r = READER.get();
    match r.at.checked_sub(1).and_then(|i| r.events.get(i)) {
        Some(Event::Float(v)) => *v,
        _ => 0.0,
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_problem() -> Str {
    READER.get().problem.pointer()
}

// ---- the text that is written ----

/// Between quotes, with `\` where TOML asks for it.
fn quoted(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'"');
    for c in String::from_utf8_lossy(text).bytes() {
        match c {
            b'"' | b'\\' => out.extend_from_slice(&[b'\\', c]),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b'\r' => out.extend_from_slice(b"\\r"),
            8 => out.extend_from_slice(b"\\b"),
            12 => out.extend_from_slice(b"\\f"),
            0..=31 | 127 => out.extend_from_slice(format!("\\u{c:04X}").as_bytes()),
            _ => out.push(c),
        }
    }
    out.push(b'"');
}

/// As it is if it only has letters, digits, `_` and `-`.
fn key(out: &mut Vec<u8>, name: &[u8]) {
    if !name.is_empty() && name.iter().all(|c| bare(*c)) {
        out.extend_from_slice(name);
    } else {
        quoted(out, name);
    }
}

per_thread! {
    static OUT: Buffer = Buffer::new();
    static KEY: Buffer = Buffer::new();
}

#[no_mangle]
pub unsafe extern "C" fn fogu_toml_out_start() {
    OUT.get().0 = Vec::new();
}
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_out() -> Str {
    OUT.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_out_raw(text: Str) {
    OUT.get().add(bytes(text));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_out_text(text: Str) {
    quoted(&mut OUT.get().0, bytes(text));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_out_key(name: Str) {
    key(&mut OUT.get().0, bytes(name));
}
/// `[name]`, or `[[name]]` for one more of an array, after an empty line if it is not the first thing.
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_out_header(name: Str, array: i64) {
    let out = OUT.get();
    if !out.0.is_empty() {
        out.add("\n");
    }
    let (open, close) = if array != 0 { ("[[", "]]\n") } else { ("[", "]\n") };
    out.add(open);
    out.add(bytes(name));
    out.add(close);
}
/// The key as it is written in a header.
#[no_mangle]
pub unsafe extern "C" fn fogu_toml_key(name: Str) -> Str {
    let k = KEY.get();
    k.0.clear();
    key(&mut k.0, bytes(name));
    k.pointer()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tree as JSON, to compare.
    fn show(value: &Value, out: &mut String) {
        match value {
            Value::Text(t) => *out += &format!("{:?}", String::from_utf8_lossy(t)),
            Value::Int(v) => *out += &v.to_string(),
            Value::Float(v) => *out += &format!("{v:?}"),
            Value::Bool(v) => *out += &v.to_string(),
            Value::Array(items, _) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    *out += if i > 0 { "," } else { "" };
                    show(item, out);
                }
                out.push(']');
            }
            Value::Table(table) => {
                out.push('{');
                for (i, (key, value)) in table.entries.iter().enumerate() {
                    *out += if i > 0 { "," } else { "" };
                    *out += &format!("{:?}:", String::from_utf8_lossy(key));
                    show(value, out);
                }
                out.push('}');
            }
        }
    }

    fn read(text: &str) -> String {
        match parse(text.as_bytes()) {
            Ok(root) => {
                let mut out = String::new();
                show(&Value::Table(root), &mut out);
                out
            }
            Err(why) => why,
        }
    }

    #[test]
    fn valid() {
        for (text, wanted) in [
            ("", "{}"),
            ("\u{feff}a = 1", r#"{"a":1}"#),
            ("# only a comment", "{}"),
            ("a = 1 # after\r\nb = 2\r\n", r#"{"a":1,"b":2}"#),
            ("a=1\n\n\n  b  =  2  ", r#"{"a":1,"b":2}"#),
            // keys
            ("bare_key-1 = 1\n1234 = 2\n\"a b\" = 3\n'c.d' = 4\n\"\" = 5\n'z' . x = 6", r#"{"bare_key-1":1,"1234":2,"a b":3,"c.d":4,"":5,"z":{"x":6}}"#),
            ("a.b.c = 1\na.b.d = 2\na.e = 3", r#"{"a":{"b":{"c":1,"d":2},"e":3}}"#),
            ("a . \"b c\" . 'd' = 1", r#"{"a":{"b c":{"d":1}}}"#),
            ("3.14159 = \"pi\"", r#"{"3":{"14159":"pi"}}"#),
            ("true = 1\nfalse = 2\ninf = 3\nnan = 4", r#"{"true":1,"false":2,"inf":3,"nan":4}"#),
            ("\"\\u00e9\" = 1", r#"{"é":1}"#),
            // texts
            (r#"a = "tab\t nl\n q\" bs\\ \b\f\r \u00E9 \U0001F600""#, "{\"a\":\"tab\\t nl\\n q\\\" bs\\\\ \\u{8}\\u{c}\\r é 😀\"}"),
            ("a = 'C:\\Users\\x' # c", r#"{"a":"C:\\Users\\x"}"#),
            ("a = \"\"\nb = ''\nc = \"\"\"\"\"\"\nd = ''''''", r#"{"a":"","b":"","c":"","d":""}"#),
            ("a = \"\"\"\none\ntwo\"\"\"", r#"{"a":"one\ntwo"}"#),
            ("a = \"\"\"\r\none\r\ntwo\"\"\"", r#"{"a":"one\r\ntwo"}"#),
            ("a = \"\"\"\n\none\"\"\"", r#"{"a":"\none"}"#),
            ("a = \"\"\"one \\\n    two \\  \n\n  three\"\"\"", r#"{"a":"one two three"}"#),
            ("a = \"\"\"a\"b\"\"c\"\"\"", r#"{"a":"a\"b\"\"c"}"#),
            ("a = \"\"\"x\"\"\"\"\"", r#"{"a":"x\"\""}"#),
            ("a = \"\"\"\"x\"\"\"\"", r#"{"a":"\"x\""}"#),
            ("a = '''x'''''", r#"{"a":"x''"}"#),
            ("a = '''\nraw \\n 'it' \"\"\"\n'''", "{\"a\":\"raw \\\\n 'it' \\\"\\\"\\\"\\n\"}"),
            ("a = \"\"\"\\\"\"\"\"\"\"", r#"{"a":"\"\"\""}"#),
            ("a = \"it's\"\nb = 'say \"hi\"'", r#"{"a":"it's","b":"say \"hi\""}"#),
            ("a = \"tab\there\"", r#"{"a":"tab\there"}"#),
            // integers
            ("a = 0\nb = +0\nc = -0\nd = +99\ne = -17\nf = 1_000\ng = 5_3_4", r#"{"a":0,"b":0,"c":0,"d":99,"e":-17,"f":1000,"g":534}"#),
            ("a = 0xDEADBEEF\nb = 0xdead_beef\nc = 0o755\nd = 0b1101_0110\ne = 0x0\nf = 0o0_1\ng = 0b0", r#"{"a":3735928559,"b":3735928559,"c":493,"d":214,"e":0,"f":1,"g":0}"#),
            ("a = 9223372036854775807\nb = -9223372036854775808\nc = 0x7fffffffffffffff", r#"{"a":9223372036854775807,"b":-9223372036854775808,"c":9223372036854775807}"#),
            // floats
            ("a = 1.0\nb = +1.5\nc = -0.01\nd = 5e+22\ne = 1e06\nf = -2E-2\ng = 6.626e-34\nh = 224_617.445_991_228", r#"{"a":1.0,"b":1.5,"c":-0.01,"d":5e22,"e":1000000.0,"f":-0.02,"g":6.626e-34,"h":224617.445991228}"#),
            ("a = inf\nb = +inf\nc = -inf\nd = nan\ne = 0.0\nf = -0.0\ng = 0e0", r#"{"a":inf,"b":inf,"c":-inf,"d":NaN,"e":0.0,"f":-0.0,"g":0.0}"#),
            ("a = true\nb = false", r#"{"a":true,"b":false}"#),
            // dates and times: the text as it is written
            ("a = 1979-05-27T07:32:00Z\nb = 1979-05-27T00:32:00-07:00\nc = 1979-05-27T00:32:00.999999+01:30", r#"{"a":"1979-05-27T07:32:00Z","b":"1979-05-27T00:32:00-07:00","c":"1979-05-27T00:32:00.999999+01:30"}"#),
            ("a = 1979-05-27 07:32:00Z # c\nb = 1979-05-27t07:32:00z\nc = 1979-05-27T07:32:00\nd = 1979-05-27\ne = 07:32:00\nf = 00:32:00.5", r#"{"a":"1979-05-27 07:32:00Z","b":"1979-05-27t07:32:00z","c":"1979-05-27T07:32:00","d":"1979-05-27","e":"07:32:00","f":"00:32:00.5"}"#),
            ("a = 2000-02-29\nb = 2024-02-29\nc = 1990-12-31T23:59:60Z\nd = [1979-05-27 , 07:32:00]\ne = 1979-05-27 ", r#"{"a":"2000-02-29","b":"2024-02-29","c":"1990-12-31T23:59:60Z","d":["1979-05-27","07:32:00"],"e":"1979-05-27"}"#),
            // arrays
            ("a = []\nb = [1, 2, 3]\nc = [ [1, 2], ['a', \"b\"] ]\nd = [1, 'x', 2.5, true, [], {}]", r#"{"a":[],"b":[1,2,3],"c":[[1,2],["a","b"]],"d":[1,"x",2.5,true,[],{}]}"#),
            ("a = [\n  1, # one\n  2,\n  # more\n]\nb = [1,]\nc = [\n]", r#"{"a":[1,2],"b":[1],"c":[]}"#),
            // inline tables
            ("a = {}\nb = { x = 1, y = 'z' }\nc = {x.y = 1, x.z = 2, w = {v = [ {u = 1} ]}}", r#"{"a":{},"b":{"x":1,"y":"z"},"c":{"x":{"y":1,"z":2},"w":{"v":[{"u":1}]}}}"#),
            ("a = { b = [\n 1,\n 2 ] }", r#"{"a":{"b":[1,2]}}"#),
            // tables
            ("[a]\nx = 1\n[b]\nx = 2\n[a.c]\nx = 3", r#"{"a":{"x":1,"c":{"x":3}},"b":{"x":2}}"#),
            ("[a.b.c]\nx = 1\n[a]\ny = 2\n[a.b]\nz = 3", r#"{"a":{"b":{"c":{"x":1},"z":3},"y":2}}"#),
            ("[ a . \"b.c\" . 'd' ] # c\nx = 1", r#"{"a":{"b.c":{"d":{"x":1}}}}"#),
            ("[a]\n[b]\n", r#"{"a":{},"b":{}}"#),
            ("[fruit]\napple.color = 'red'\napple.taste.sweet = true\n[fruit.apple.texture]\nsmooth = true", r#"{"fruit":{"apple":{"color":"red","taste":{"sweet":true},"texture":{"smooth":true}}}}"#),
            ("[a.b.c]\nz = 9\n[a]\nb.x = 1", r#"{"a":{"b":{"c":{"z":9},"x":1}}}"#),
            ("a.b = 1\n[a.c]\nd = 2", r#"{"a":{"b":1,"c":{"d":2}}}"#),
            ("[a]\nb.c = 1\nb.d = 2\n[a.b.e]\nf = 3", r#"{"a":{"b":{"c":1,"d":2,"e":{"f":3}}}}"#),
            ("[\"\"]\nx = 1\n[a.\"\"]\ny = 2", r#"{"":{"x":1},"a":{"":{"y":2}}}"#),
            // arrays of tables
            ("[[p]]\nn = 1\n\n[[p]]\n\n[[p]]\nn = 3", r#"{"p":[{"n":1},{},{"n":3}]}"#),
            (
                "[[fruits]]\nname = 'apple'\n[fruits.physical]\ncolor = 'red'\n[[fruits.varieties]]\nname = 'red delicious'\n[[fruits.varieties]]\nname = 'granny smith'\n[[fruits]]\nname = 'banana'\n[[fruits.varieties]]\nname = 'plantain'\n[fruits.physical]\ncolor = 'yellow'",
                r#"{"fruits":[{"name":"apple","physical":{"color":"red"},"varieties":[{"name":"red delicious"},{"name":"granny smith"}]},{"name":"banana","varieties":[{"name":"plantain"}],"physical":{"color":"yellow"}}]}"#,
            ),
            ("[[a.b]]\nx = 1\n[a]\ny = 2\n[[a.b]]\nx = 3", r#"{"a":{"b":[{"x":1},{"x":3}],"y":2}}"#),
            ("[[a]]\n[[a.b]]\n[a.b.c]\nd = 1\n[[a.b]]\n[a.b.c]\nd = 2", r#"{"a":[{"b":[{"c":{"d":1}},{"c":{"d":2}}]}]}"#),
            ("[[a]]\nb.c = 1\n[[a]]\nb.c = 2", r#"{"a":[{"b":{"c":1}},{"b":{"c":2}}]}"#),
        ] {
            assert_eq!(read(text), wanted, "{text}");
        }
    }

    #[test]
    fn invalid() {
        for (text, wanted) in [
            // lines
            ("a = 1 b = 2", "1:7: expected the end of the line"),
            ("a = 1\rb = 2", "1:6: expected the end of the line"),
            ("a", "1:2: expected '='"),
            ("a b = 1", "1:3: expected '='"),
            ("= 1", "1:1: expected a key"),
            ("a = ", "1:5: the text ends too soon"),
            ("a = \n", "1:5: expected a value"),
            ("a = # c", "1:5: expected a value"),
            ("a = 1\nb = @", "2:5: expected a value"),
            ("a = 1 # bell \u{7}", "1:14: a control character in a comment"),
            ("# del \u{7f}", "1:7: a control character in a comment"),
            ("# cr \r x", "1:6: a control character in a comment"),
            ("é = 1", "1:1: expected a key"),
            ("a.= 1", "1:3: expected a key"),
            ("a..b = 1", "1:3: expected a key"),
            (".a = 1", "1:1: expected a key"),
            ("\"a\nb\" = 1", "1:3: the text has no end"),
            ("\"\"\"a\"\"\" = 1", "1:3: expected '='"),
            ("a = 1, b = 2", "1:6: expected the end of the line"),
            // keys twice
            ("a = 1\na = 2", "2:1: the key 'a' is defined twice"),
            ("a = 1\n\"a\" = 2", "2:1: the key 'a' is defined twice"),
            ("a.b = 1\na.b = 2", "2:1: the key 'b' is defined twice"),
            ("a = 1\na.b = 2", "2:1: 'a' already has a value, which is not a table"),
            ("a.b = 1\na = 2", "2:1: the key 'a' is defined twice"),
            ("a = {x = 1}\na.y = 2", "2:1: the inline table 'a' cannot grow"),
            ("a = {x = {}}\n[a.x.y]", "2:1: the inline table 'a' cannot grow"),
            ("a = {x = 1}\n[a]", "2:1: the table 'a' is defined twice"),
            ("a = {x = 1, x = 2}", "1:13: the key 'x' is defined twice"),
            ("a = {x = 1, x.y = 2}", "1:13: 'x' already has a value, which is not a table"),
            ("a = {x = {y = 1}, x.z = 2}", "1:19: the inline table 'x' cannot grow"),
            ("a = [1]\n[[a]]", "2:1: 'a' already has a value, which is not an array of tables"),
            ("a = []\n[[a]]", "2:1: 'a' already has a value, which is not an array of tables"),
            ("a = [{}]\n[a.b]", "2:1: 'a' already has a value, which is not a table"),
            // tables twice
            ("[a]\n[a]", "2:1: the table 'a' is defined twice"),
            ("[a]\nb = 1\n[a.b]", "3:1: 'b' already has a value, which is not a table"),
            ("[a]\nb = 1\n[a.b.c]", "3:1: 'b' already has a value, which is not a table"),
            ("[a.b]\n[a]\n[a.b]", "3:1: the table 'b' is defined twice"),
            ("[fruit]\napple.color = 'red'\n[fruit.apple]", "3:1: the table 'apple' is defined twice"),
            ("[fruit]\napple.taste.sweet = true\n[fruit.apple.taste]", "3:1: the table 'taste' is defined twice"),
            ("a.b = 1\n[a]", "2:1: the table 'a' is defined twice"),
            ("[a.b.c]\nz = 9\n[a]\nb.c.t = 1", "4:1: the table 'c' is already defined: a key with '.' cannot add to it"),
            ("[a.b]\n[a]\nb.x = 1", "3:1: the table 'b' is already defined: a key with '.' cannot add to it"),
            ("[a]\nb.c = 1\n[x]\n[a.b.d]\n[a.b]", "5:1: the table 'b' is defined twice"),
            ("[[a]]\n[a]", "2:1: 'a' already has a value, which is not a table"),
            ("[a]\n[[a]]", "2:1: 'a' already has a value, which is not an array of tables"),
            ("[[a]]\nb = 1\n[[a.b]]", "3:1: 'b' already has a value, which is not an array of tables"),
            ("[[a.b]]\n[a.b]", "2:1: 'b' already has a value, which is not a table"),
            ("[a]\n[[a.b]]\n[a]\nb.c = 1", "3:1: the table 'a' is defined twice"),
            // headers
            ("[a", "1:3: expected ']'"),
            ("[a]]", "1:4: expected the end of the line"),
            ("[[a]", "1:4: expected ']]'"),
            ("[[a] ]", "1:4: expected ']]'"),
            ("[ [a]]", "1:3: expected a key"),
            ("[]", "1:2: expected a key"),
            ("[[]]", "1:3: expected a key"),
            ("[a.]", "1:4: expected a key"),
            ("[a] b = 1", "1:5: expected the end of the line"),
            ("[a\n]", "1:3: expected ']'"),
            // texts
            ("a = \"abc", "1:9: the text has no end"),
            ("a = 'abc\n'", "1:9: the text has no end"),
            ("a = \"\"\"abc\"\"", "1:13: the text has no end"),
            ("a = '''abc", "1:11: the text has no end"),
            ("a = \"\\x41\"", "1:6: invalid escape"),
            ("a = \"\\e\"", "1:6: invalid escape"),
            ("a = \"\\u12\"", "1:6: invalid escape"),
            ("a = \"\\ud800\"", "1:6: invalid escape"),
            ("a = \"\\U00110000\"", "1:6: invalid escape"),
            ("a = \"\\U0001F60\"", "1:6: invalid escape"),
            ("a = \"\\u0000\"", "1:6: text cannot have a zero character"),
            ("a = \"\\ \"", "1:6: invalid escape"),
            ("a = \"\"\"x \\ y\"\"\"", "1:12: invalid escape"),
            ("a = \"bell\u{7}\"", "1:10: a control character in a text"),
            ("a = 'del\u{7f}'", "1:9: a control character in a text"),
            ("a = '''cr\rx'''", "1:10: a control character in a text"),
            ("a = \"\"\"x\"\"\"\"\"\"", "1:14: expected the end of the line"),
            ("a = '''x''''''", "1:14: expected the end of the line"),
            ("a = \"x\"y", "1:8: expected the end of the line"),
            // numbers
            ("a = 01", "1:5: invalid number"),
            ("a = -01", "1:5: invalid number"),
            ("a = 00", "1:5: invalid number"),
            ("a = 1_", "1:5: invalid number"),
            ("a = _1", "1:5: invalid number"),
            ("a = 1__0", "1:5: invalid number"),
            ("a = +", "1:5: invalid number"),
            ("a = --1", "1:5: invalid number"),
            ("a = 0x", "1:5: invalid number"),
            ("a = 0xG", "1:5: invalid number"),
            ("a = 0x_1", "1:5: invalid number"),
            ("a = 0x1_", "1:5: invalid number"),
            ("a = +0x1", "1:5: invalid number"),
            ("a = -0b1", "1:5: invalid number"),
            ("a = 0X1", "1:5: invalid number"),
            ("a = 0o8", "1:5: invalid number"),
            ("a = 0b2", "1:5: invalid number"),
            ("a = 1.", "1:5: invalid number"),
            ("a = .5", "1:5: invalid number"),
            ("a = 1.e5", "1:5: invalid number"),
            ("a = 1e", "1:5: invalid number"),
            ("a = 1e+", "1:5: invalid number"),
            ("a = 1._5", "1:5: invalid number"),
            ("a = 1_.5", "1:5: invalid number"),
            ("a = 1.5_", "1:5: invalid number"),
            ("a = 1e_5", "1:5: invalid number"),
            ("a = 1.2.3", "1:5: invalid number"),
            ("a = 01.5", "1:5: invalid number"),
            ("a = 1e5.5", "1:5: invalid number"),
            ("a = 9223372036854775808", "1:5: the number does not fit in an int"),
            ("a = -9223372036854775809", "1:5: the number does not fit in an int"),
            ("a = 0x8000000000000000", "1:5: the number does not fit in an int"),
            ("a = 0o1000000000000000000000", "1:5: the number does not fit in an int"),
            ("a = 1e999", "1:5: the number is too large"),
            ("a = Inf", "1:5: invalid number"),
            ("a = NaN", "1:5: invalid number"),
            ("a = infinity", "1:5: invalid number"),
            ("a = True", "1:5: invalid number"),
            ("a = tru", "1:5: invalid number"),
            ("a = null", "1:5: invalid number"),
            // dates and times
            ("a = 1979-13-01", "1:5: invalid date or time"),
            ("a = 1979-00-10", "1:5: invalid date or time"),
            ("a = 1979-02-30", "1:5: invalid date or time"),
            ("a = 1900-02-29", "1:5: invalid date or time"),
            ("a = 2023-02-29", "1:5: invalid date or time"),
            ("a = 1979-04-31", "1:5: invalid date or time"),
            ("a = 1979-05-00", "1:5: invalid date or time"),
            ("a = 1979-5-27", "1:5: invalid date or time"),
            ("a = 1979-05-27T", "1:5: invalid date or time"),
            ("a = 1979-05-27T07:32", "1:5: invalid date or time"),
            ("a = 1979-05-27T24:00:00", "1:5: invalid date or time"),
            ("a = 1979-05-27T07:60:00", "1:5: invalid date or time"),
            ("a = 1979-05-27T07:32:61", "1:5: invalid date or time"),
            ("a = 1979-05-27T07:32:00.", "1:5: invalid date or time"),
            ("a = 1979-05-27T07:32:00+7:00", "1:5: invalid date or time"),
            ("a = 1979-05-27T07:32:00+24:00", "1:5: invalid date or time"),
            ("a = 1979-05-27T07:32:00+07", "1:5: invalid date or time"),
            ("a = 1979-05-27T07:32:00X", "1:5: invalid date or time"),
            ("a = 1979-05-27 07:32", "1:5: invalid date or time"),
            ("a = 07:32", "1:5: invalid date or time"),
            ("a = 7:32:00", "1:5: invalid number"),
            ("a = 07:32:00Z", "1:5: invalid date or time"),
            ("a = 1979-05-27 1", "1:16: expected the end of the line"),
            // arrays and inline tables
            ("a = [1, 2", "1:10: the array has no end"),
            ("a = [1 2]", "1:8: expected ',' or ']'"),
            ("a = [,]", "1:6: expected a value"),
            ("a = [1,,]", "1:8: expected a value"),
            ("a = [1]]", "1:8: expected the end of the line"),
            ("a = [\n1,\n# \u{1}\n]", "3:3: a control character in a comment"),
            ("a = {", "1:6: expected a key"),
            ("a = {x = 1", "1:11: expected ',' or '}'"),
            ("a = {x = 1,}", "1:12: expected a key"),
            ("a = {,}", "1:6: expected a key"),
            ("a = {x = 1\n}", "1:11: expected ',' or '}'"),
            ("a = {x = 1,\ny = 2}", "1:12: expected a key"),
            ("a = {x}", "1:7: expected '='"),
            ("a = {x = }", "1:10: expected a value"),
        ] {
            let got = read(text);
            let (place, why) = wanted.split_once(": ").unwrap();
            let (line, column) = place.split_once(':').unwrap();
            assert_eq!(got, format!("invalid TOML at line {line}, column {column}: {why}"), "{text:?}");
        }
        let got = parse(b"a = 1\nb = \"\xff\"").map(|_| ()).unwrap_err();
        assert_eq!(got, "invalid TOML at line 2, column 6: the text is not UTF-8");
    }

    #[test]
    fn limits() {
        // as many levels as `fogu:json` takes, and one more
        let nested = |n: usize| format!("a = {}1{}", "[".repeat(n), "]".repeat(n));
        assert!(parse(nested(DEEPEST - 1).as_bytes()).is_ok());
        assert_eq!(read(&nested(DEEPEST)), format!("invalid TOML at line 1, column {}: too many levels", 5 + DEEPEST - 1));
        let inline = |n: usize| format!("a = {}1{}", "{a = ".repeat(n), "}".repeat(n));
        assert!(parse(inline(DEEPEST - 1).as_bytes()).is_ok());
        assert!(read(&inline(DEEPEST)).ends_with(LEVELS));
        let dotted = |n: usize| format!("{} = 1", vec!["a"; n].join("."));
        assert!(parse(dotted(DEEPEST).as_bytes()).is_ok());
        assert_eq!(read(&dotted(DEEPEST + 1)), format!("invalid TOML at line 1, column {}: too many levels", 2 * DEEPEST + 1));
        assert!(read(&format!("{} = []", dotted(DEEPEST).trim_end_matches(" = 1"))).ends_with(LEVELS));
        let header = |n: usize, key: &str| format!("[{}]\n{key} = 1", vec!["a"; n].join("."));
        assert!(parse(header(DEEPEST - 1, "b").as_bytes()).is_ok());
        assert_eq!(read(&header(DEEPEST, "b")), "invalid TOML at line 1, column 1: too many levels");
        assert_eq!(read(&header(DEEPEST - 1, "b.c")), "invalid TOML at line 2, column 1: too many levels");
        // each line is one more array with a table inside it: two levels
        let tables = |n: usize| (1..=n).map(|i| format!("[[{}]]\n", vec!["a"; i].join("."))).collect::<String>();
        assert!(parse(tables(DEEPEST / 2 - 1).as_bytes()).is_ok());
        assert_eq!(read(&tables(DEEPEST / 2)), format!("invalid TOML at line {}, column 1: too many levels", DEEPEST / 2));
        // a text that is too long is not read
        let long = format!("a = \"{}\"", "x".repeat(LARGEST));
        assert_eq!(read(&long), "invalid TOML: the text has more than 16 MiB");
        // many keys, each one looked for only once
        let many: String = (0..200_000).map(|i| format!("k{i} = {i}\n")).collect();
        assert_eq!(parse(many.as_bytes()).map(|t| t.entries.len()), Ok(200_000));
        assert!(read(&format!("{many}k777 = 1")).ends_with("line 200001, column 1: the key 'k777' is defined twice"));
    }

    /// Texts made of pieces of TOML in any order: each is read or refused, and none stops the program.
    #[test]
    fn any_text() {
        let pieces: [&[u8]; 40] = [
            b"a", b"b", b".", b" = ", b"=", b"\n", b"\r\n", b"[", b"]", b"[[", b"]]", b"{", b"}", b",", b"\"", b"'", b"\"\"\"", b"'''", b"\\", b"\\u00e9",
            b"1", b"0x", b"_", b"-", b"+", b"e", b"1979-05-27", b"T07:32:00", b"Z", b":", b"inf", b"nan", b"true", b"#", b" ", b"\t", b"\xc3\xa9", b"\xff", b"\x01", b"\r",
        ];
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut read, mut refused) = (0, 0);
        for _ in 0..40_000 {
            let mut text = Vec::new();
            for _ in 0..next() % 24 {
                text.extend_from_slice(pieces[(next() % 40) as usize]);
            }
            match parse(&text) {
                Ok(root) => {
                    flatten(Value::Table(root), &mut Vec::new());
                    read += 1;
                }
                Err(why) => {
                    assert!(why.starts_with("invalid TOML at line "), "{why}");
                    refused += 1;
                }
            }
        }
        assert!(read > 1000 && refused > 1000, "{read} read, {refused} refused");
    }

    #[test]
    fn written() {
        let text = |t: &[u8]| {
            let mut out = Vec::new();
            quoted(&mut out, t);
            String::from_utf8(out).unwrap()
        };
        assert_eq!(text(b"a \"b\" \\ \n\t\r\x08\x0c\x01\x7f \xc3\xa9"), "\"a \\\"b\\\" \\\\ \\n\\t\\r\\b\\f\\u0001\\u007F é\"");
        assert_eq!(text(b"\xff"), "\"\u{fffd}\"");
        let name = |t: &[u8]| {
            let mut out = Vec::new();
            key(&mut out, t);
            String::from_utf8(out).unwrap()
        };
        assert_eq!(name(b"a-b_C9"), "a-b_C9");
        assert_eq!(name(b""), "\"\"");
        assert_eq!(name(b"a.b"), "\"a.b\"");
        assert_eq!(name(b"a b"), "\"a b\"");
        assert_eq!(name("é".as_bytes()), "\"é\"");
        // what is written is read back as the same
        for t in [&b"a \"b\" \\ \n\t\r\x08\x0c\x01\x7f \xc3\xa9"[..], b"", b"'''", b"\"\"\""] {
            let source = format!("{} = {}", name(t), text(t));
            let root = parse(source.as_bytes()).unwrap();
            assert_eq!(root.entries[0].0, t);
            assert!(matches!(&root.entries[0].1, Value::Text(v) if v == t));
        }
    }
}
