//! `fogu:protobuf`: a schema in the language of `.proto`, and messages between `any` and bytes. What was read is a
//! tree of ours first, so that a message that is not valid leaves nothing behind.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::any::{self, Any, Value};
use crate::runtime::bytes::{new as new_bytes, view};
use crate::runtime::list::items;
use crate::runtime::map::fogu_map_new;
use crate::runtime::text::{bytes, Str};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

const DEEPEST: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Double,
    Float,
    Int32,
    Int64,
    Uint32,
    Uint64,
    Sint32,
    Sint64,
    Fixed32,
    Fixed64,
    Sfixed32,
    Sfixed64,
    Bool,
    Text,
    Bytes,
    Message(usize),
    Enum(usize),
}
const SCALARS: [(&str, Kind); 15] = [
    ("double", Kind::Double),
    ("float", Kind::Float),
    ("int32", Kind::Int32),
    ("int64", Kind::Int64),
    ("uint32", Kind::Uint32),
    ("uint64", Kind::Uint64),
    ("sint32", Kind::Sint32),
    ("sint64", Kind::Sint64),
    ("fixed32", Kind::Fixed32),
    ("fixed64", Kind::Fixed64),
    ("sfixed32", Kind::Sfixed32),
    ("sfixed64", Kind::Sfixed64),
    ("bool", Kind::Bool),
    ("string", Kind::Text),
    ("bytes", Kind::Bytes),
];

impl Kind {
    fn wire(self) -> u8 {
        match self {
            Kind::Double | Kind::Fixed64 | Kind::Sfixed64 => 1,
            Kind::Text | Kind::Bytes | Kind::Message(_) => 2,
            Kind::Float | Kind::Fixed32 | Kind::Sfixed32 => 5,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    One,
    Many,
    /// The kind of its keys: `kind` is that of its values.
    Map(Kind),
}

#[derive(Debug)]
struct Field {
    name: String,
    /// In a program: `customer_name` is `customerName`.
    short: String,
    number: u32,
    kind: Kind,
    shape: Shape,
    packed: bool,
    /// Without a value it is not there, and otherwise it is zero.
    optional: bool,
    required: bool,
    oneof: Option<usize>,
}
#[derive(Debug, Default)]
struct Message {
    name: String,
    fields: Vec<Field>,
    oneofs: Vec<String>,
}
#[derive(Debug, Default)]
struct Enum {
    name: String,
    values: Vec<(String, i32)>,
}
#[derive(Debug)]
struct Method {
    /// "demo.Greeter/SayHello"
    name: String,
    input: usize,
    output: usize,
    client_streams: bool,
    server_streams: bool,
}
#[derive(Debug, Default)]
struct Schema {
    messages: Vec<Message>,
    enums: Vec<Enum>,
    methods: Vec<Method>,
    names: HashMap<String, Kind>,
}

// ---- the language ----

type Done<T = ()> = Result<T, String>;

struct Tokens<'a> {
    text: &'a str,
    at: usize,
    line: usize,
    file: &'a str,
    token: &'a str,
}

impl<'a> Tokens<'a> {
    fn new(file: &'a str, text: &'a str) -> Done<Tokens<'a>> {
        let mut t = Tokens { text, at: 0, line: 1, file, token: "" };
        t.advance()?;
        Ok(t)
    }

    fn fail<T>(&self, why: impl std::fmt::Display) -> Done<T> {
        let file = if self.file.is_empty() { String::new() } else { format!("{}: ", self.file) };
        Err(format!("{file}line {}: {why}", self.line))
    }

    /// The next one is in `token`: a name (also with dots), a number, a text with its quotes, or a symbol; "" at the end.
    fn advance(&mut self) -> Done {
        let b = self.text.as_bytes();
        loop {
            match b.get(self.at..).unwrap_or_default() {
                [b'\n', ..] => {
                    self.line += 1;
                    self.at += 1;
                }
                [c, ..] if c.is_ascii_whitespace() => self.at += 1,
                [b'/', b'/', ..] => self.at += b[self.at..].iter().take_while(|c| **c != b'\n').count(),
                [b'/', b'*', ..] => {
                    let Some(n) = self.text[self.at + 2..].find("*/") else { return self.fail("a comment does not end") };
                    let end = self.at + n + 4;
                    self.line += b[self.at..end].iter().filter(|c| **c == b'\n').count();
                    self.at = end;
                }
                _ => break,
            }
        }
        let rest = &b[self.at..];
        let word = |c: &u8| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'.';
        let n = match rest.first() {
            None => 0,
            Some(q @ (b'"' | b'\'')) => {
                let mut n = 1;
                loop {
                    match rest.get(n) {
                        Some(c) if c == q => break n + 1,
                        Some(b'\\') => n += 2,
                        Some(b'\n') | None => return self.fail("a text does not end"),
                        Some(_) => n += 1,
                    }
                }
            }
            Some(c) if word(c) => rest.iter().take_while(|c| word(c)).count(),
            Some(_) => self.text[self.at..].chars().next().map_or(1, char::len_utf8),
        };
        self.token = &self.text[self.at..self.at + n];
        self.at += n;
        Ok(())
    }

    fn take(&mut self) -> Done<&'a str> {
        let token = self.token;
        self.advance()?;
        Ok(token)
    }
    fn is(&mut self, token: &str) -> Done<bool> {
        let same = self.token == token;
        if same {
            self.advance()?;
        }
        Ok(same)
    }
    fn expect(&mut self, token: &str) -> Done {
        if self.is(token)? { Ok(()) } else { self.fail(format!("expected '{token}', and there is {}", self.shown())) }
    }
    fn shown(&self) -> String {
        if self.token.is_empty() { "the end".into() } else { format!("'{}'", self.token) }
    }
    fn name(&mut self) -> Done<&'a str> {
        let good = |n: &str| n.split('.').all(|p| p.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'));
        if good(self.token.strip_prefix('.').unwrap_or(self.token)) { self.take() } else { self.fail(format!("expected a name, and there is {}", self.shown())) }
    }
    fn simple(&mut self) -> Done<&'a str> {
        if self.token.contains('.') { self.fail(format!("expected a name, and there is {}", self.shown())) } else { self.name() }
    }
    fn quoted(&mut self) -> Done<&'a str> {
        let t = self.token;
        if t.len() < 2 || !t.starts_with(['"', '\'']) {
            return self.fail(format!("expected a text, and there is {}", self.shown()));
        }
        self.advance()?;
        Ok(&t[1..t.len() - 1])
    }
    fn number(&mut self) -> Done<i64> {
        let negative = self.is("-")?;
        let t = self.token;
        let n = match t.strip_prefix("0x").or(t.strip_prefix("0X")) {
            Some(hex) => i64::from_str_radix(hex, 16),
            None if t.len() > 1 && t.starts_with('0') => i64::from_str_radix(t, 8),
            None => t.parse(),
        };
        let Ok(n) = n else { return self.fail(format!("expected a number, and there is {}", self.shown())) };
        self.advance()?;
        Ok(if negative { -n } else { n })
    }
    /// Up to the `;`, also with what is between braces.
    fn skip(&mut self) -> Done {
        let mut depth = 0;
        loop {
            match self.take()? {
                "{" | "[" | "(" => depth += 1,
                "}" | "]" | ")" if depth > 0 => {
                    depth -= 1;
                }
                ";" if depth == 0 => return Ok(()),
                "" => return self.fail("expected ';'"),
                _ => {}
            }
        }
    }
    /// The options between brackets, by name; those that are not ours are left out.
    fn options(&mut self) -> Done<Vec<(String, String)>> {
        let mut all = Vec::new();
        if !self.is("[")? {
            return Ok(all);
        }
        loop {
            let mut name = String::new();
            while self.token != "=" {
                if matches!(self.token, "" | ";" | "]") {
                    return self.fail("expected '='");
                }
                name += self.take()?;
            }
            self.advance()?;
            let mut value = String::new();
            let mut depth = 0;
            loop {
                match self.token {
                    "" => return self.fail("expected ']'"),
                    "{" | "[" => depth += 1,
                    "}" | "]" if depth > 0 => depth -= 1,
                    "," | "]" if depth == 0 => break,
                    _ => {}
                }
                value += self.take()?;
            }
            all.push((name, value));
            if self.take()? == "]" {
                return Ok(all);
            }
        }
    }
}

/// A type that is only a name until every file was read: the name, the scope where it was said, and where.
struct Pending {
    message: usize,
    field: usize,
    name: String,
    scope: String,
    place: String,
}
struct PendingMethod {
    name: String,
    types: [(String, bool); 2],
    scope: String,
    place: String,
}

struct Reader<'l> {
    schema: Schema,
    pending: Vec<Pending>,
    methods: Vec<PendingMethod>,
    read: Vec<String>,
    /// The text of an import.
    find: &'l dyn Fn(&str) -> Done<String>,
}

fn joined(scope: &str, name: &str) -> String {
    if scope.is_empty() { name.into() } else { format!("{scope}.{name}") }
}

/// As in the JSON of protobuf: without `_`, and with a capital after it.
fn short(name: &str) -> String {
    let mut out = String::new();
    let mut capital = false;
    for c in name.chars() {
        if c == '_' {
            capital = true;
        } else {
            out.push(if capital { c.to_ascii_uppercase() } else { c });
            capital = false;
        }
    }
    out
}

impl Reader<'_> {
    fn file(&mut self, file: &str, text: &str, depth: usize) -> Done {
        if depth > DEEPEST {
            return Err(format!("{file}: too many imports, one inside the other"));
        }
        let mut t = Tokens::new(file, text)?;
        let mut proto3 = false;
        let mut package = String::new();
        if t.is("syntax")? {
            t.expect("=")?;
            proto3 = match t.quoted()? {
                "proto2" => false,
                "proto3" => true,
                other => return t.fail(format!("'{other}' is not a syntax: proto2 or proto3")),
            };
            t.expect(";")?;
        }
        while !t.token.is_empty() {
            match t.token {
                "edition" => return t.fail("editions are not supported: use proto3 or proto2"),
                "package" => {
                    t.advance()?;
                    package = t.name()?.into();
                    t.expect(";")?;
                }
                "import" => {
                    t.advance()?;
                    let _ = t.is("public")? || t.is("weak")?;
                    let name = t.quoted()?;
                    t.expect(";")?;
                    if !self.read.iter().any(|r| r == name) {
                        self.read.push(name.into());
                        let text = match known(name) {
                            Some(text) => text.into(),
                            None => (self.find)(name).or_else(|why| t.fail(why))?,
                        };
                        self.file(name, &text, depth + 1)?;
                    }
                }
                "option" | "extend" => {
                    let block = t.take()? == "extend";
                    if block { self.skip_block(&mut t)? } else { t.skip()? }
                }
                "message" => {
                    t.advance()?;
                    self.message(&mut t, &package, proto3, 0)?;
                }
                "enum" => {
                    t.advance()?;
                    self.an_enum(&mut t, &package, proto3)?;
                }
                "service" => {
                    t.advance()?;
                    self.service(&mut t, &package)?;
                }
                ";" => t.advance()?,
                _ => return t.fail(format!("{} is not expected here", t.shown())),
            }
        }
        Ok(())
    }

    fn skip_block(&mut self, t: &mut Tokens) -> Done {
        t.name()?;
        t.expect("{")?;
        let mut depth = 1;
        while depth > 0 {
            match t.take()? {
                "{" => depth += 1,
                "}" => depth -= 1,
                "" => return t.fail("expected '}'"),
                _ => {}
            }
        }
        Ok(())
    }

    fn declare(&mut self, t: &Tokens, name: &str, kind: Kind) -> Done {
        if self.schema.names.insert(name.into(), kind).is_some() {
            return t.fail(format!("there are two '{name}'"));
        }
        Ok(())
    }

    fn message(&mut self, t: &mut Tokens, scope: &str, proto3: bool, depth: usize) -> Done {
        if depth > DEEPEST {
            return t.fail("too many messages, one inside the other");
        }
        let name = joined(scope, t.simple()?);
        let id = self.schema.messages.len();
        self.declare(t, &name, Kind::Message(id))?;
        self.schema.messages.push(Message { name: name.clone(), ..Message::default() });
        t.expect("{")?;
        while !t.is("}")? {
            match t.token {
                "message" => {
                    t.advance()?;
                    self.message(t, &name, proto3, depth + 1)?;
                }
                "enum" => {
                    t.advance()?;
                    self.an_enum(t, &name, proto3)?;
                }
                "option" | "reserved" | "extensions" => t.skip()?,
                "extend" => {
                    t.advance()?;
                    self.skip_block(t)?;
                }
                "oneof" => {
                    t.advance()?;
                    let oneof = t.simple()?.to_string();
                    t.expect("{")?;
                    let n = self.schema.messages[id].oneofs.len();
                    self.schema.messages[id].oneofs.push(oneof);
                    while !t.is("}")? {
                        if t.token == "option" {
                            t.skip()?;
                        } else {
                            self.field(t, id, proto3, Some(n))?;
                        }
                    }
                }
                ";" => t.advance()?,
                _ => self.field(t, id, proto3, None)?,
            }
        }
        self.schema.messages[id].fields.sort_by_key(|f| f.number);
        // the types that are still names say the place of their field
        Ok(())
    }

    fn field(&mut self, t: &mut Tokens, message: usize, proto3: bool, oneof: Option<usize>) -> Done {
        let (mut many, mut optional, mut required) = (false, !proto3 || oneof.is_some(), false);
        if oneof.is_none() {
            match t.token {
                "repeated" => many = true,
                "optional" => optional = true,
                "required" if proto3 => return t.fail("proto3 has no required fields"),
                "required" => required = true,
                _ => {}
            }
            if matches!(t.token, "repeated" | "optional" | "required") {
                t.advance()?;
            }
        }
        let place = |t: &Tokens| if t.file.is_empty() { format!("line {}", t.line) } else { format!("{}: line {}", t.file, t.line) };
        let scalar = |name: &str| SCALARS.iter().find(|s| s.0 == name).map(|s| s.1);
        let said = place(t);
        let mut shape = if many { Shape::Many } else { Shape::One };
        let mut type_name = t.name()?.to_string();
        if type_name == "group" {
            return t.fail("groups are not supported: use a message");
        }
        if type_name == "map" && t.token == "<" {
            if many || oneof.is_some() {
                return t.fail("a map cannot be repeated, nor in a oneof");
            }
            t.advance()?;
            let key = scalar(t.name()?).filter(|k| !matches!(k, Kind::Double | Kind::Float | Kind::Bytes));
            let Some(key) = key else { return t.fail("the key of a map is an integer, a bool or a string") };
            t.expect(",")?;
            type_name = t.name()?.to_string();
            t.expect(">")?;
            shape = Shape::Map(key);
        }
        let name = t.simple()?.to_string();
        t.expect("=")?;
        let number = t.number()?;
        if !(1..=0x1FFF_FFFF).contains(&number) || (19000..20000).contains(&number) {
            return t.fail(format!("{number} is not a number for a field"));
        }
        let options = t.options()?;
        t.expect(";")?;
        let option = |name: &str| options.iter().find(|o| o.0 == name).map(|o| &o.1[..]);
        let m = &mut self.schema.messages[message];
        let short = option("json_name").map_or_else(|| short(&name), |n| n.trim_matches(['"', '\'']).into());
        if m.fields.iter().any(|f| f.number == number as u32 || f.name == name || f.short == short) {
            return t.fail(format!("two fields of '{}' have the same name or number: '{name}'", m.name));
        }
        let kind = scalar(&type_name);
        let packed = option("packed").map_or(proto3, |v| v == "true");
        if kind.is_none() {
            self.pending.push(Pending { message, field: number as usize, name: type_name, scope: m.name.clone(), place: said });
        }
        m.fields.push(Field { name, short, number: number as u32, kind: kind.unwrap_or(Kind::Bool), shape, packed, optional, required, oneof });
        Ok(())
    }

    fn an_enum(&mut self, t: &mut Tokens, scope: &str, proto3: bool) -> Done {
        let name = joined(scope, t.simple()?);
        self.declare(t, &name, Kind::Enum(self.schema.enums.len()))?;
        t.expect("{")?;
        let mut values: Vec<(String, i32)> = Vec::new();
        while !t.is("}")? {
            if matches!(t.token, "option" | "reserved") {
                t.skip()?;
                continue;
            }
            if t.is(";")? {
                continue;
            }
            let value = t.simple()?.to_string();
            t.expect("=")?;
            let Ok(number) = i32::try_from(t.number()?) else { return t.fail("the number of a value has 32 bits") };
            t.options()?;
            t.expect(";")?;
            if values.iter().any(|v| v.0 == value) {
                return t.fail(format!("there are two '{value}'"));
            }
            values.push((value, number));
        }
        match values.first() {
            None => return t.fail(format!("'{name}' has no values")),
            Some((_, n)) if *n != 0 && proto3 => return t.fail(format!("the first value of '{name}' has to be 0")),
            _ => {}
        }
        self.schema.enums.push(Enum { name, values });
        Ok(())
    }

    fn service(&mut self, t: &mut Tokens, scope: &str) -> Done {
        let name = joined(scope, t.simple()?);
        t.expect("{")?;
        while !t.is("}")? {
            if t.token == "option" {
                t.skip()?;
                continue;
            }
            if t.is(";")? {
                continue;
            }
            let place = if t.file.is_empty() { format!("line {}", t.line) } else { format!("{}: line {}", t.file, t.line) };
            t.expect("rpc")?;
            let method = format!("{name}/{}", t.simple()?);
            let mut one = || -> Done<(String, bool)> {
                t.expect("(")?;
                // `stream` can also be the name of a type
                let mut type_name = t.name()?;
                let streams = type_name == "stream" && t.token != ")";
                if streams {
                    type_name = t.name()?;
                }
                t.expect(")")?;
                Ok((type_name.to_string(), streams))
            };
            let input = one()?;
            let returns = |t: &mut Tokens| t.expect("returns");
            returns(t)?;
            let mut one = || -> Done<(String, bool)> {
                t.expect("(")?;
                let mut type_name = t.name()?;
                let streams = type_name == "stream" && t.token != ")";
                if streams {
                    type_name = t.name()?;
                }
                t.expect(")")?;
                Ok((type_name.to_string(), streams))
            };
            let output = one()?;
            if t.is("{")? {
                while !t.is("}")? {
                    if !t.is(";")? {
                        t.skip()?;
                    }
                }
            } else {
                t.expect(";")?;
            }
            if self.methods.iter().any(|m| m.name == method) {
                return t.fail(format!("there are two '{method}'"));
            }
            self.methods.push(PendingMethod { name: method, types: [input, output], scope: name.clone(), place });
        }
        Ok(())
    }

    /// From the scope where it was said to the outside.
    fn resolve(names: &HashMap<String, Kind>, name: &str, scope: &str, place: &str) -> Done<Kind> {
        if let Some(whole) = name.strip_prefix('.') {
            return names.get(whole).copied().ok_or_else(|| format!("{place}: there is no type '{name}'"));
        }
        let mut scope = scope;
        loop {
            if let Some(kind) = names.get(&joined(scope, name)) {
                return Ok(*kind);
            }
            if scope.is_empty() {
                return Err(format!("{place}: there is no type '{name}'"));
            }
            scope = scope.rfind('.').map_or("", |n| &scope[..n]);
        }
    }

    fn done(mut self) -> Done<Schema> {
        for p in &self.pending {
            let kind = Self::resolve(&self.schema.names, &p.name, &p.scope, &p.place)?;
            if let Some(f) = self.schema.messages[p.message].fields.iter_mut().find(|f| f.number as usize == p.field) {
                f.kind = kind;
            }
        }
        for m in &mut self.schema.messages {
            for f in &mut m.fields {
                // a message is there or not, also in proto3
                f.optional |= matches!(f.kind, Kind::Message(_));
                f.packed &= f.kind.wire() != 2;
            }
        }
        for m in self.methods {
            let one = |i: usize| match Self::resolve(&self.schema.names, &m.types[i].0, &m.scope, &m.place)? {
                Kind::Message(id) => Ok(id),
                _ => Err(format!("{}: '{}' is not a message", m.place, m.types[i].0)),
            };
            let (input, output) = (one(0)?, one(1)?);
            self.schema.methods.push(Method { name: m.name, input, output, client_streams: m.types[0].1, server_streams: m.types[1].1 });
        }
        Ok(self.schema)
    }
}

/// The files that every compiler of protobuf has.
fn known(name: &str) -> Option<&'static str> {
    Some(match name.strip_prefix("google/protobuf/")? {
        "timestamp.proto" => "syntax = \"proto3\"; package google.protobuf; message Timestamp { int64 seconds = 1; int32 nanos = 2; }",
        "duration.proto" => "syntax = \"proto3\"; package google.protobuf; message Duration { int64 seconds = 1; int32 nanos = 2; }",
        "empty.proto" => "syntax = \"proto3\"; package google.protobuf; message Empty {}",
        "any.proto" => "syntax = \"proto3\"; package google.protobuf; message Any { string type_url = 1; bytes value = 2; }",
        "field_mask.proto" => "syntax = \"proto3\"; package google.protobuf; message FieldMask { repeated string paths = 1; }",
        "struct.proto" => {
            "syntax = \"proto3\"; package google.protobuf; message Struct { map<string, Value> fields = 1; }
            message Value { oneof kind { NullValue null_value = 1; double number_value = 2; string string_value = 3; bool bool_value = 4;
            Struct struct_value = 5; ListValue list_value = 6; } } enum NullValue { NULL_VALUE = 0; } message ListValue { repeated Value values = 1; }"
        }
        "wrappers.proto" => {
            "syntax = \"proto3\"; package google.protobuf; message DoubleValue { double value = 1; } message FloatValue { float value = 1; }
            message Int64Value { int64 value = 1; } message UInt64Value { uint64 value = 1; } message Int32Value { int32 value = 1; }
            message UInt32Value { uint32 value = 1; } message BoolValue { bool value = 1; } message StringValue { string value = 1; }
            message BytesValue { bytes value = 1; }"
        }
        _ => return None,
    })
}

fn read_schema(file: &str, text: &str, find: &dyn Fn(&str) -> Done<String>) -> Done<Schema> {
    let mut r = Reader { schema: Schema::default(), pending: Vec::new(), methods: Vec::new(), read: Vec::new(), find };
    r.file(file, text, 0)?;
    r.done()
}

// ---- values ----

#[derive(Clone, Debug, PartialEq)]
enum Item {
    Int(i64),
    Uint(u64),
    Float(f64),
    Bool(bool),
    Text(Vec<u8>),
    Bytes(Vec<u8>),
    /// By number of field.
    Message(usize, Vec<(u32, Item)>),
    Many(Vec<Item>),
    Map(Vec<(String, Item)>),
}

struct Input<'a> {
    b: &'a [u8],
}
const CUT: &str = "the message ends before its time";
impl<'a> Input<'a> {
    fn varint(&mut self) -> Done<u64> {
        let mut n = 0u64;
        for i in 0..10 {
            let (&c, rest) = self.b.split_first().ok_or(CUT)?;
            self.b = rest;
            n |= u64::from(c & 0x7F) << (7 * i);
            if c & 0x80 == 0 {
                return if i == 9 && c > 1 { Err("a number is too long".into()) } else { Ok(n) };
            }
        }
        Err("a number is too long".into())
    }
    fn take(&mut self, n: u64) -> Done<&'a [u8]> {
        if n > self.b.len() as u64 {
            return Err(CUT.into());
        }
        let (own, rest) = self.b.split_at(n as usize);
        self.b = rest;
        Ok(own)
    }
    fn sized(&mut self) -> Done<&'a [u8]> {
        let n = self.varint()?;
        self.take(n)
    }
    fn four(&mut self) -> Done<[u8; 4]> {
        Ok(self.take(4)?.try_into().unwrap_or_default())
    }
    fn eight(&mut self) -> Done<[u8; 8]> {
        Ok(self.take(8)?.try_into().unwrap_or_default())
    }
    /// A field that the schema does not have.
    fn skip(&mut self, number: u32, wire: u8, depth: usize) -> Done {
        match wire {
            0 => self.varint().map(|_| ()),
            1 => self.eight().map(|_| ()),
            2 => self.sized().map(|_| ()),
            5 => self.four().map(|_| ()),
            3 if depth > DEEPEST => Err("too many levels".into()),
            3 => loop {
                let (inner, wire) = self.key()?;
                if wire == 4 {
                    return if inner == number { Ok(()) } else { Err("a group ends in another one".into()) };
                }
                self.skip(inner, wire, depth + 1)?;
            },
            _ => Err("a field has a kind that does not exist".into()),
        }
    }
    fn key(&mut self) -> Done<(u32, u8)> {
        let key = self.varint()?;
        let number = u32::try_from(key >> 3).ok().filter(|n| (1..=0x1FFF_FFFF).contains(n)).ok_or("the number of a field is not valid")?;
        Ok((number, (key & 7) as u8))
    }
}

fn zigzag(n: u64) -> i64 {
    (n >> 1) as i64 ^ -((n & 1) as i64)
}

impl Schema {
    fn find(&self, name: &str) -> Done<usize> {
        match self.names.get(name) {
            Some(Kind::Message(id)) => Ok(*id),
            _ => {
                // the last part is enough, if only one has it
                let end = format!(".{name}");
                let mut all = self.messages.iter().enumerate().filter(|(_, m)| m.name.ends_with(&end));
                match (all.next(), all.next()) {
                    (Some((id, _)), None) => Ok(id),
                    (Some(_), _) => Err(format!("there is more than one '{name}': say the package too")),
                    _ => Err(format!("there is no message '{name}'")),
                }
            }
        }
    }

    fn decode(&self, id: usize, b: &[u8], depth: usize) -> Done<Vec<(u32, Item)>> {
        let mut all = Vec::new();
        self.decode_into(id, b, depth, &mut all)?;
        Ok(all)
    }

    fn decode_into(&self, id: usize, b: &[u8], depth: usize, all: &mut Vec<(u32, Item)>) -> Done {
        if depth > DEEPEST {
            return Err("too many levels".into());
        }
        let m = &self.messages[id];
        let mut input = Input { b };
        while !input.b.is_empty() {
            let (number, wire) = input.key()?;
            let Ok(i) = m.fields.binary_search_by_key(&number, |f| f.number) else {
                input.skip(number, wire, 0)?;
                continue;
            };
            let f = &m.fields[i];
            let inside = |why: String| format!("{}: {why}", f.short);
            let place = all.iter().position(|a| a.0 == number);
            if f.shape == Shape::Many && wire == 2 && f.kind.wire() != 2 {
                let mut inner = Input { b: input.sized().map_err(inside)? };
                let mut new = Vec::new();
                while !inner.b.is_empty() {
                    new.push(self.item(f.kind, &mut inner, depth).map_err(inside)?);
                }
                match place {
                    Some(p) => if let Item::Many(old) = &mut all[p].1 { old.extend(new) },
                    None => all.push((number, Item::Many(new))),
                }
                continue;
            }
            if wire != if matches!(f.shape, Shape::Map(_)) { 2 } else { f.kind.wire() } {
                // another program can have another idea of the field
                input.skip(number, wire, 0)?;
                continue;
            }
            match f.shape {
                Shape::One => {
                    if let (Kind::Message(inner), Some(p)) = (f.kind, place) {
                        // the parts of a message that comes twice are of the same one
                        let b = input.sized().map_err(inside)?;
                        if let Item::Message(_, old) = &mut all[p].1 {
                            self.decode_into(inner, b, depth + 1, old).map_err(inside)?;
                        }
                        continue;
                    }
                    let item = self.item(f.kind, &mut input, depth).map_err(inside)?;
                    if let Some(oneof) = f.oneof {
                        all.retain(|a| m.fields.iter().find(|f| f.number == a.0).is_none_or(|f| f.oneof != Some(oneof)));
                        all.push((number, item));
                    } else {
                        match place {
                            Some(p) => all[p].1 = item,
                            None => all.push((number, item)),
                        }
                    }
                }
                Shape::Many => {
                    let item = self.item(f.kind, &mut input, depth).map_err(inside)?;
                    match place {
                        Some(p) => if let Item::Many(old) = &mut all[p].1 { old.push(item) },
                        None => all.push((number, Item::Many(vec![item]))),
                    }
                }
                Shape::Map(key) => {
                    let mut entry = Input { b: input.sized().map_err(inside)? };
                    let (mut k, mut v) = (self.zero(key), self.zero(f.kind));
                    while !entry.b.is_empty() {
                        match entry.key().map_err(inside)? {
                            (1, w) if w == key.wire() => k = self.item(key, &mut entry, depth).map_err(inside)?,
                            (2, w) if w == f.kind.wire() => v = self.item(f.kind, &mut entry, depth).map_err(inside)?,
                            (n, w) => entry.skip(n, w, 0).map_err(inside)?,
                        }
                    }
                    let k = match k {
                        Item::Int(n) => n.to_string(),
                        Item::Uint(n) => n.to_string(),
                        Item::Bool(b) => b.to_string(),
                        Item::Text(t) => String::from_utf8_lossy(&t).into_owned(),
                        _ => String::new(),
                    };
                    if place.is_none() {
                        all.push((number, Item::Map(Vec::new())));
                    }
                    let at = place.unwrap_or(all.len() - 1);
                    if let Item::Map(old) = &mut all[at].1 {
                        old.push((k, v));
                    }
                }
            }
        }
        if let Some(f) = m.fields.iter().find(|f| f.required && !all.iter().any(|a| a.0 == f.number)) {
            return Err(format!("{}: it is required, and it is not there", f.short));
        }
        Ok(())
    }

    fn zero(&self, kind: Kind) -> Item {
        match kind {
            Kind::Double | Kind::Float => Item::Float(0.0),
            Kind::Bool => Item::Bool(false),
            Kind::Text => Item::Text(Vec::new()),
            Kind::Bytes => Item::Bytes(Vec::new()),
            Kind::Message(id) => Item::Message(id, Vec::new()),
            Kind::Enum(id) => self.enums[id].values.first().map_or(Item::Int(0), |v| Item::Text(v.0.clone().into())),
            _ => Item::Int(0),
        }
    }

    fn item(&self, kind: Kind, input: &mut Input, depth: usize) -> Done<Item> {
        Ok(match kind {
            Kind::Double => Item::Float(f64::from_le_bytes(input.eight()?)),
            Kind::Float => Item::Float(f32::from_le_bytes(input.four()?).into()),
            Kind::Int32 => Item::Int((input.varint()? as i32).into()),
            Kind::Int64 => Item::Int(input.varint()? as i64),
            Kind::Uint32 => Item::Int((input.varint()? as u32).into()),
            Kind::Uint64 => Item::Uint(input.varint()?),
            Kind::Sint32 => Item::Int(zigzag((input.varint()? as u32).into())),
            Kind::Sint64 => Item::Int(zigzag(input.varint()?)),
            Kind::Fixed32 => Item::Int(u32::from_le_bytes(input.four()?).into()),
            Kind::Fixed64 => Item::Uint(u64::from_le_bytes(input.eight()?)),
            Kind::Sfixed32 => Item::Int(i32::from_le_bytes(input.four()?).into()),
            Kind::Sfixed64 => Item::Int(i64::from_le_bytes(input.eight()?)),
            Kind::Bool => Item::Bool(input.varint()? != 0),
            Kind::Text => {
                let t = input.sized()?;
                if std::str::from_utf8(t).is_err() {
                    return Err("the text is not UTF-8".into());
                }
                if t.contains(&0) {
                    return Err("the text has a zero byte, which a text of Fogu cannot have".into());
                }
                Item::Text(t.to_vec())
            }
            Kind::Bytes => Item::Bytes(input.sized()?.to_vec()),
            Kind::Message(id) => Item::Message(id, self.decode(id, input.sized()?, depth + 1)?),
            Kind::Enum(id) => {
                let n = input.varint()? as i32;
                match self.enums[id].values.iter().find(|v| v.1 == n) {
                    Some((name, _)) => Item::Text(name.clone().into()),
                    None => Item::Int(n.into()),
                }
            }
        })
    }

    unsafe fn give(&self, item: &Item) -> Any {
        match item {
            Item::Int(n) => any::make(Value::Int(*n)),
            // an int is of 64 bits with sign: what does not fit is its digits
            Item::Uint(n) => i64::try_from(*n).map_or_else(|_| any::new_text(n.to_string()), |n| any::make(Value::Int(n))),
            Item::Float(n) => any::make(Value::Float(*n)),
            Item::Bool(b) => any::make(Value::Bool(*b)),
            Item::Text(t) => any::new_text(t),
            Item::Bytes(b) => any::make(Value::Bytes(new_bytes(b))),
            Item::Many(all) => any::new_list(&all.iter().map(|i| self.give(i)).collect::<Vec<_>>()),
            Item::Map(all) => {
                let map = fogu_map_new(1);
                for (key, item) in all {
                    any::put(map, Buffer::from_text(key).pointer(), self.give(item));
                }
                any::make(Value::Map(map))
            }
            Item::Message(id, all) => {
                let map = fogu_map_new(1);
                for f in &self.messages[*id].fields {
                    let found = all.iter().find(|a| a.0 == f.number);
                    let v = match (found, f.shape) {
                        (Some((_, item)), _) => self.give(item),
                        (None, Shape::Many) => any::new_list(&[]),
                        (None, Shape::Map(_)) => any::make(Value::Map(fogu_map_new(1))),
                        (None, Shape::One) if f.optional || f.required => continue,
                        (None, Shape::One) => self.give(&self.zero(f.kind)),
                    };
                    any::put(map, Buffer::from_text(&f.short).pointer(), v);
                }
                any::make(Value::Map(map))
            }
        }
    }

    // ---- writing ----

    unsafe fn encode(&self, id: usize, v: Any, depth: usize, out: &mut Vec<u8>) -> Done {
        if depth > DEEPEST {
            return Err("too many levels, or it is inside itself".into());
        }
        let m = &self.messages[id];
        let mut all: Vec<Option<Any>> = vec![None; m.fields.len()];
        let mut own = Vec::new();
        let mut result = Ok(());
        let mut keep = |name: &[u8], v: Any| {
            let Some(i) = m.fields.iter().position(|f| f.short.as_bytes() == name || f.name.as_bytes() == name) else {
                return Err(format!("'{}' has no field '{}'", m.name, String::from_utf8_lossy(name)));
            };
            if v != any::NIL {
                all[i] = Some(v);
            }
            Ok(())
        };
        match any::read(v) {
            Value::Map(map) => {
                for (key, place) in any::sorted(map) {
                    result = result.and_then(|()| keep(bytes(key), *place));
                }
            }
            Value::Struct(_) => {
                own = any::struct_fields(v);
                for (name, v) in &own {
                    result = result.and_then(|()| keep(name, *v));
                }
            }
            _ => result = Err(format!("expects an object for '{}', and it is {}", m.name, any::read(v).name())),
        }
        let result = result.and_then(|()| self.encode_fields(m, &all, depth, out));
        own.iter().for_each(|(_, v)| any::fogu_any_release(*v));
        result
    }

    unsafe fn encode_fields(&self, m: &Message, all: &[Option<Any>], depth: usize, out: &mut Vec<u8>) -> Done {
        for (n, name) in m.oneofs.iter().enumerate() {
            if m.fields.iter().zip(all).filter(|(f, v)| f.oneof == Some(n) && v.is_some()).count() > 1 {
                return Err(format!("only one of the fields of '{name}' can have a value"));
            }
        }
        for (f, v) in m.fields.iter().zip(all) {
            let inside = |why: String| {
                let dot = if why.starts_with('[') || why.contains(": ") && !why.contains(' ') { "" } else { ": " };
                format!("{}{dot}{why}", f.short)
            };
            let Some(v) = *v else {
                if f.required {
                    return Err(format!("{}: it is required, and it is not there", f.short));
                }
                continue;
            };
            let key = |out: &mut Vec<u8>, wire: u8| varint(out, u64::from(f.number) << 3 | u64::from(wire));
            match f.shape {
                Shape::One => {
                    let mut value = Vec::new();
                    let zero = self.put(f.kind, v, depth, &mut value).map_err(inside)?;
                    if zero && !f.optional && !f.required {
                        continue;
                    }
                    key(out, f.kind.wire());
                    out.extend(value);
                }
                Shape::Many => {
                    let (Value::List(list) | Value::Pair(list)) = any::read(v) else {
                        return Err(inside(format!("expects a list, and it is {}", any::read(v).name())));
                    };
                    let mut packed = Vec::new();
                    for (i, v) in items(list).iter().enumerate() {
                        if !f.packed {
                            key(out, f.kind.wire());
                        }
                        self.put(f.kind, *v, depth, if f.packed { &mut packed } else { out }).map_err(|why| format!("{}[{i}]: {why}", f.short))?;
                    }
                    if !packed.is_empty() {
                        key(out, 2);
                        varint(out, packed.len() as u64);
                        out.extend(packed);
                    }
                }
                Shape::Map(kind) => {
                    let Value::Map(map) = any::read(v) else {
                        return Err(inside(format!("expects an object, and it is {}", any::read(v).name())));
                    };
                    for (name, place) in any::sorted(map) {
                        let name = String::from_utf8_lossy(bytes(name));
                        let inside = |why: String| format!("{}[\"{name}\"]: {why}", f.short);
                        let mut entry = vec![8 | kind.wire()];
                        self.put_key(kind, &name, &mut entry).map_err(inside)?;
                        entry.push(16 | f.kind.wire());
                        self.put(f.kind, *place, depth, &mut entry).map_err(inside)?;
                        key(out, 2);
                        varint(out, entry.len() as u64);
                        out.extend(entry);
                    }
                }
            }
        }
        Ok(())
    }

    fn put_key(&self, kind: Kind, name: &str, out: &mut Vec<u8>) -> Done {
        match kind {
            Kind::Text => {
                varint(out, name.len() as u64);
                out.extend_from_slice(name.as_bytes());
                Ok(())
            }
            Kind::Bool => match name {
                "true" | "false" => {
                    out.push(u8::from(name == "true"));
                    Ok(())
                }
                _ => Err("the key is not a bool".into()),
            },
            _ => put_integer(kind, name.parse().map_err(|_| "the key is not a number")?, out),
        }
    }

    /// Gives whether it is the value of a field that is not there.
    unsafe fn put(&self, kind: Kind, v: Any, depth: usize, out: &mut Vec<u8>) -> Done<bool> {
        let value = any::read(v);
        let wrong = |what: &str| Err(format!("expects {what}, and it is {}", value.name()));
        match (kind, value) {
            (Kind::Double | Kind::Float, Value::Float(_) | Value::Int(_)) => {
                let n = match value {
                    Value::Float(n) => n,
                    Value::Int(n) => n as f64,
                    _ => 0.0,
                };
                if kind == Kind::Float {
                    out.extend_from_slice(&(n as f32).to_le_bytes());
                } else {
                    out.extend_from_slice(&n.to_le_bytes());
                }
                // -0.0 is another number
                Ok(n.to_bits() == 0)
            }
            (Kind::Double | Kind::Float, _) => wrong("a number"),
            (Kind::Bool, Value::Bool(b)) => {
                out.push(b.into());
                Ok(!b)
            }
            (Kind::Bool, _) => wrong("a bool"),
            (Kind::Text, Value::Text(t)) => {
                varint(out, bytes(t).len() as u64);
                out.extend_from_slice(bytes(t));
                Ok(bytes(t).is_empty())
            }
            (Kind::Text, _) => wrong("a text"),
            (Kind::Bytes, Value::Bytes(b)) => {
                varint(out, view(b).len() as u64);
                out.extend_from_slice(view(b));
                Ok(view(b).is_empty())
            }
            (Kind::Bytes, _) => wrong("bytes"),
            (Kind::Message(id), _) => {
                let mut inner = Vec::new();
                self.encode(id, v, depth + 1, &mut inner)?;
                varint(out, inner.len() as u64);
                out.extend(inner);
                Ok(false)
            }
            (Kind::Enum(id), Value::Text(t)) => {
                let name = String::from_utf8_lossy(bytes(t));
                let e = &self.enums[id];
                let Some((_, n)) = e.values.iter().find(|v| v.0 == name) else { return Err(format!("'{}' has no value '{name}'", e.name)) };
                varint(out, i64::from(*n) as u64);
                Ok(*n == 0)
            }
            (Kind::Enum(_), Value::Int(n)) => {
                let n = i32::try_from(n).map_err(|_| format!("{n} does not fit"))?;
                varint(out, i64::from(n) as u64);
                Ok(n == 0)
            }
            (Kind::Enum(_), _) => wrong("the name of a value"),
            (_, Value::Int(n)) => {
                put_integer(kind, n.into(), out)?;
                Ok(n == 0)
            }
            // a number that is too long for an int is its digits
            (Kind::Uint64 | Kind::Fixed64, Value::Text(t)) => {
                let n: u64 = String::from_utf8_lossy(bytes(t)).parse().map_err(|_| "expects an int, and it is a text")?;
                put_integer(kind, n.into(), out)?;
                Ok(n == 0)
            }
            _ => wrong("an int"),
        }
    }
}

fn put_integer(kind: Kind, n: i128, out: &mut Vec<u8>) -> Done {
    let range = match kind {
        Kind::Int32 | Kind::Sint32 | Kind::Sfixed32 => i32::MIN.into()..=i32::MAX.into(),
        Kind::Uint32 | Kind::Fixed32 => 0..=u32::MAX.into(),
        Kind::Uint64 | Kind::Fixed64 => 0..=u64::MAX.into(),
        _ => i64::MIN.into()..=i128::from(i64::MAX),
    };
    if !range.contains(&n) {
        return Err(format!("{n} does not fit in {}", SCALARS.iter().find(|s| s.1 == kind).map_or("", |s| s.0)));
    }
    match kind {
        Kind::Sint32 | Kind::Sint64 => {
            let n = n as i64;
            varint(out, (n << 1 ^ n >> 63) as u64);
        }
        Kind::Fixed32 | Kind::Sfixed32 => out.extend_from_slice(&(n as u32).to_le_bytes()),
        Kind::Fixed64 | Kind::Sfixed64 => out.extend_from_slice(&(n as u64).to_le_bytes()),
        _ => varint(out, n as i64 as u64),
    }
    Ok(())
}

fn varint(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

// ---- for the module ----

/// Those of the program: they are never taken away, so any task can use one.
static SCHEMAS: RwLock<Vec<Arc<Schema>>> = RwLock::new(Vec::new());
per_thread! { static TEXT: Buffer = Buffer::new(); }

fn schema(id: i64) -> Arc<Schema> {
    SCHEMAS.read().unwrap_or_else(|e| e.into_inner())[id as usize - 1].clone()
}
unsafe fn tell(why: &str) -> i64 {
    TEXT.get().set(why);
    0
}
unsafe fn string(s: Str) -> String {
    String::from_utf8_lossy(bytes(s)).into_owned()
}
/// The last problem, or what a function says that it leaves here.
#[no_mangle]
pub unsafe extern "C" fn fogu_pb_text() -> Str {
    TEXT.get().pointer()
}

/// The number of a schema, or 0 and a problem. `file`: `text` is the name of a file, whose imports are beside it.
#[no_mangle]
pub unsafe extern "C" fn fogu_pb_schema(text: Str, file: i64) -> i64 {
    let text = string(text);
    let result = if file == 0 {
        read_schema("", &text, &|name| Err(format!("'{name}' is not here: protobuf.load reads a file with its imports")))
    } else {
        let path = std::path::Path::new(&text);
        let read = |p: &std::path::Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {}", p.display(), crate::system::reason(&e)));
        let folder = path.parent().unwrap_or(std::path::Path::new(""));
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        read(path).and_then(|t| read_schema(&name, &t, &|name| read(&folder.join(name))))
    };
    match result {
        Err(why) => tell(&why),
        Ok(s) => {
            let mut all = SCHEMAS.write().unwrap_or_else(|e| e.into_inner());
            all.push(Arc::new(s));
            all.len() as i64
        }
    }
}

/// The names, one in each line: 0 the messages, 1 the enums, 2 the methods.
#[no_mangle]
pub unsafe extern "C" fn fogu_pb_names(id: i64, what: i64) -> Str {
    let s = schema(id);
    let all: Vec<&str> = match what {
        0 => s.messages.iter().map(|m| &m.name[..]).collect(),
        1 => s.enums.iter().map(|m| &m.name[..]).collect(),
        _ => s.methods.iter().map(|m| &m.name[..]).collect(),
    };
    TEXT.get().set(all.join("\n"));
    TEXT.get().pointer()
}

/// 1 and the bytes in `fogu_pb_data`, or 0 and a problem.
#[no_mangle]
pub unsafe extern "C" fn fogu_pb_encode(id: i64, name: Str, v: Any) -> i64 {
    let (s, name) = (schema(id), string(name));
    let mut out = Vec::new();
    match s.find(&name).and_then(|m| s.encode(m, v, 0, &mut out)) {
        Err(why) => tell(&format!("{name}: {why}")),
        Ok(()) => {
            TEXT.get().set(out);
            1
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_pb_data() -> i64 {
    new_bytes(&TEXT.get().0)
}
/// A new value, or 0 and a problem.
#[no_mangle]
pub unsafe extern "C" fn fogu_pb_decode(id: i64, name: Str, data: i64) -> Any {
    let (s, name) = (schema(id), string(name));
    match s.find(&name).and_then(|m| Ok(Item::Message(m, s.decode(m, view(data), 0)?))) {
        Err(why) => tell(&format!("{name}: {why}")),
        Ok(item) => s.give(&item),
    }
}
/// Of a method, by "Service/Method", with or without the package, or only by its name: the whole name, the names of
/// what it receives and gives, and "1" if each of them is a stream, one in each line. 0 and a problem without it.
#[no_mangle]
pub unsafe extern "C" fn fogu_pb_method(id: i64, name: Str) -> i64 {
    let (s, name) = (schema(id), string(name));
    let ends = |m: &&Method| m.name == name || m.name.strip_suffix(&name[..]).is_some_and(|before| before.ends_with(['.', '/']));
    let mut all = s.methods.iter().filter(ends);
    match (all.next(), all.next()) {
        (None, _) => tell(&format!("there is no method '{name}'")),
        (Some(_), Some(_)) => tell(&format!("there is more than one method '{name}': say the service too")),
        (Some(m), None) => {
            let bit = |b: bool| if b { "1" } else { "0" };
            let (input, output) = (&s.messages[m.input].name, &s.messages[m.output].name);
            TEXT.get().set([&m.name, input, output, bit(m.client_streams), bit(m.server_streams)].join("\n"));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Done<Schema> {
        read_schema("", text, &|n| Err(format!("no {n}")))
    }

    #[test]
    fn the_language() {
        let s = read("syntax = \"proto3\"; /* a */ package a.b; import \"google/protobuf/timestamp.proto\";
            option java_package = \"x\"; // c
            message M { reserved 4, 6 to 8; reserved \"old\"; int32 one_two = 1 [deprecated = true, (x.y) = { a: 1, b: [2] }]; Inner in = 2;
              repeated N n = 3; map<string, N> by = 5; oneof o { string s = 9; google.protobuf.Timestamp t = 10; } optional bool b = 11;
              message Inner { M up = 1; enum E { Z = 0; ONE = 0x1; MINUS = -1; } E e = 2; } }
            message N { M.Inner.E e = 1; .a.b.M m = 2; repeated int32 packed = 3; repeated int32 loose = 4 [packed=false]; }
            service S { option x = 1; rpc A (M) returns (stream N) { option (http) = { get: \"/x\" }; } rpc B (stream N) returns (M); }").unwrap();
        let names: Vec<_> = s.messages.iter().map(|m| &m.name[..]).collect();
        assert_eq!(names, ["google.protobuf.Timestamp", "a.b.M", "a.b.M.Inner", "a.b.N"]);
        let m = &s.messages[1];
        assert_eq!(m.fields.iter().map(|f| &f.short[..]).collect::<Vec<_>>(), ["oneTwo", "in", "n", "by", "s", "t", "b"]);
        assert_eq!((m.fields[1].kind, m.fields[2].kind), (Kind::Message(2), Kind::Message(3)));
        assert_eq!((s.messages[3].fields[2].packed, s.messages[3].fields[3].packed), (true, false));
        assert_eq!((s.methods[0].server_streams, s.methods[1].client_streams, &s.methods[0].name[..]), (true, true, "a.b.S/A"));
    }

    #[test]
    fn what_is_not_a_schema() {
        for (text, why) in [
            ("message {", "expected a name"),
            ("message A { int32 a = 1; string a = 2; }", "the same name or number"),
            ("message A { int32 a = 1; string b = 1; }", "the same name or number"),
            ("message A { int32 a = 0; }", "not a number for a field"),
            ("message A { int32 a = 19500; }", "not a number for a field"),
            ("message A { B b = 1; }", "line 1: there is no type 'B'"),
            ("message A {} message A {}", "there are two 'A'"),
            ("syntax = \"proto3\"; message A { required int32 a = 1; }", "no required"),
            ("syntax = \"proto3\"; enum E { A = 1; }", "has to be 0"),
            ("message A { map<double, int32> a = 1; }", "the key of a map"),
            ("message A { /* }", "a comment does not end"),
            ("message A { int32 a = 1 [x", "expected '='"),
            ("import \"other.proto\";", "no other.proto"),
            ("service S { rpc A (int32) returns (B); }", "there is no type 'int32'"),
            ("message A { int32 a = 1;", "expected a name, and there is the end"),
        ] {
            let e = read(text).map(|_| ()).unwrap_err();
            assert!(e.contains(why), "{text}: {e}");
        }
    }

    #[test]
    fn what_is_read() {
        let s = read("syntax = \"proto3\"; message A { int32 n = 1; sint64 z = 2; A a = 3; repeated int32 many = 4; map<int32, string> m = 5; uint64 u = 6; oneof o { int32 x = 7; string y = 8; } }").unwrap();
        let get = |b: &[u8]| s.decode(0, b, 0);
        assert_eq!(get(&[8, 0x96, 1]).unwrap(), [(1, Item::Int(150))]);
        assert_eq!(get(&[8, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1]).unwrap(), [(1, Item::Int(-1))]);
        assert_eq!(get(&[16, 3]).unwrap(), [(2, Item::Int(-2))]);
        // in one part and in several, and what is not known
        assert_eq!(get(&[0x22, 2, 1, 2, 0x20, 3, 0x7a, 1, 0]).unwrap(), [(4, Item::Many(vec![Item::Int(1), Item::Int(2), Item::Int(3)]))]);
        // the same message twice is one
        assert_eq!(get(&[0x1a, 2, 8, 1, 0x1a, 2, 16, 2]).unwrap(), [(3, Item::Message(0, vec![(1, Item::Int(1)), (2, Item::Int(1))]))]);
        assert_eq!(get(&[0x2a, 5, 8, 7, 0x12, 1, b'a']).unwrap(), [(5, Item::Map(vec![("7".into(), Item::Text(b"a".to_vec()))]))]);
        // the last one of a oneof
        assert_eq!(get(&[0x38, 1, 0x42, 1, b'y']).unwrap(), [(8, Item::Text(b"y".to_vec()))]);
        for bad in [&[8][..], &[0], &[8, 0x80], &[0x1a, 5, 8], &[0x42, 1, 0xff], &[0x42, 1, 0], &[0x7b, 8, 1], &[0x7f], &[8, 255, 255, 255, 255, 255, 255, 255, 255, 255, 2]] {
            assert!(get(bad).is_err(), "{bad:?}");
        }
        let mut deep = Vec::new();
        for _ in 0..200 {
            let mut next = vec![0x1a];
            varint(&mut next, deep.len() as u64);
            next.extend(deep);
            deep = next;
        }
        assert!(get(&deep).unwrap_err().contains("too many levels"));
    }

    #[test]
    fn no_bytes_break_it() {
        let s = read("syntax = \"proto2\"; message A { required int32 n = 1; repeated A a = 2; map<string, A> m = 3; repeated sint32 p = 4 [packed=true]; optional string s = 5; optional group_ g = 6; } message group_ {}").unwrap();
        let mut seed = 11u32;
        for n in 0..100_000 {
            let b: Vec<u8> = (0..n % 30).map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 24) as u8 & if n % 2 == 0 { 0x3F } else { 0xFF } }).collect();
            let _ = s.decode(0, &b, 0);
        }
    }
}
