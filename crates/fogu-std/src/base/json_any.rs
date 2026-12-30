//! JSON of unknown shape, for objects: from text to `any`, and back. And the methods that take the path to a value:
//! `d.text("user.tags[0]")`. The text is read, and the paths are split, by `json.rs`.

use super::json::{quote, steps, Reader, Step};
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::any::*;
use crate::runtime::bytes::view;
use crate::runtime::list::items;
use crate::runtime::map::{entries, fogu_map_find, fogu_map_new};
use crate::runtime::number::{self, Digits};
use crate::runtime::output::die;
use crate::runtime::text::{bytes, string, Str};

type Read<T> = Result<T, &'static str>;

const DEEPEST: usize = 200;

impl Reader {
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
per_thread! { static OUT: Buffer = Buffer::new(); }

/// 0 if it is not JSON (`fogu_json_any_problem`).
#[no_mangle]
pub unsafe extern "C" fn fogu_json_parse(text: Str) -> Any {
    let mut r = Reader::new(bytes(text));
    // JSON is UTF-8 (RFC 8259)
    let result = match std::str::from_utf8(bytes(text)) {
        Ok(_) => r.whole(),
        Err(e) => {
            r.at = e.valid_up_to();
            Err("the text is not valid UTF-8")
        }
    };
    result.unwrap_or_else(|why| {
        r.fail(why.as_bytes());
        PROBLEM.get().set(&r.problem.0);
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_any_problem() -> Str {
    PROBLEM.get().pointer()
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
        Value::Duration(ns) => write_text(number::duration(ns).as_ref(), out),
        Value::Error(_) => write_text(b"<error>", out),
        Value::Function(_) => write_text(b"<fn>", out),
        Value::Struct(_) => write_text(b"<struct>", out),
        Value::Channel(_) => write_text(b"<chan>", out),
        // what it leads to is written where it is kept
        Value::Weak(_) => out.extend_from_slice(b"null"),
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
    let mut all = Buffer(std::mem::take(out));
    quote(&mut all, text);
    *out = all.0;
}
