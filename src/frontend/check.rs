//! Type checking with inference.
//!
//! A function without annotations is instantiated for each combination of types it is
//! called with (monomorphization). The return type is inferred from the body; with recursion,
//! the program is checked repeatedly until the return types stabilize.

mod any;

use super::ast::*;
use crate::diag::{Diagnostic, Span};
use std::rc::Rc;
use std::collections::{HashMap, HashSet};

mod shared;

/// Integer widths besides `int` (= `i64`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntKind {
    I8,
    I16,
    I32,
    U8,
    U16,
    U32,
    U64,
    /// `size_t` and `ssize_t` of C: as wide as a pointer of the target in memory and in C, and 64 bits here.
    Usize,
    Isize,
}

impl IntKind {
    pub fn name(self) -> &'static str {
        use IntKind::*;
        match self {
            I8 => "i8",
            I16 => "i16",
            I32 => "i32",
            U8 => "u8",
            U16 => "u16",
            U32 => "u32",
            U64 => "u64",
            Usize => "usize",
            Isize => "isize",
        }
    }

    /// Smallest and largest value.
    pub fn range(self) -> (i128, i128) {
        use IntKind::*;
        match self {
            I8 => (i8::MIN as i128, i8::MAX as i128),
            I16 => (i16::MIN as i128, i16::MAX as i128),
            I32 => (i32::MIN as i128, i32::MAX as i128),
            U8 => (0, u8::MAX as i128),
            U16 => (0, u16::MAX as i128),
            U32 => (0, u32::MAX as i128),
            U64 | Usize => (0, u64::MAX as i128),
            Isize => (i64::MIN as i128, i64::MAX as i128),
        }
    }

    /// Every value of the 64 bits is one of its own.
    pub fn is_whole(self) -> bool {
        matches!(self, IntKind::U64 | IntKind::Usize | IntKind::Isize)
    }

    pub fn is_signed(self) -> bool {
        matches!(self, IntKind::I8 | IntKind::I16 | IntKind::I32 | IntKind::Isize)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Type {
    /// `int` / `i64`.
    Int,
    Sized(IntKind),
    /// `float` / `float64`.
    Float,
    F32,
    /// In nanoseconds.
    Duration,
    /// Unicode scalar value.
    Char,
    Bool,
    /// View of text; never freed by whoever uses it.
    Str,
    /// Owned text (`String`): has one owner and is freed at the end of the scope.
    String,
    /// Struct (index in the table and name); the value has one owner, like `String`.
    Struct(u32, &'static str),
    /// `list<T>`: grows; has one owner.
    List(&'static Type),
    /// `bytes`: a compact list of bytes, read and written as `int`; has one owner.
    Bytes,
    /// `[T; N]`: fixed length; has one owner.
    Array(&'static Type, u32),
    /// `map<K, V>`: has one owner; keeps insertion order.
    Map(&'static Type, &'static Type),
    /// `error`: the message (with one owner) or `nil`.
    Error,
    /// `chan<T>`: shared between tasks, with reference counting.
    Chan(&'static Type),
    /// `task<T>`: the handle of a task, with one owner. `T` is what the function returns: also `Unit` and `Fallible`.
    Task(&'static Type),
    /// A `shared struct` with values of this type in its channel: only as the element of a `Chan`.
    Named(u32, &'static str, &'static Type),
    /// `fn(A): B`: a function and what it keeps, shared with reference counting.
    Fn(&'static FnType),
    /// `any`: its type is known only when the program runs; shared with reference counting.
    Any,
    /// `T?`: a `T` or `nil`; `any` already may be `nil`.
    Optional(&'static Type),
    /// `A|B`: one of the members, which are in order, without repeats, at least two, and neither `T?` nor
    /// unions (`union_of` makes them). The value has one owner: a cell with the tag of the member and its value.
    Union(&'static [Type]),
    /// `(T, error)`: only exists as the result of a function.
    Fallible(&'static Type),
    /// `&T` / `&mut T`: checked reference.
    Ref(bool, &'static Type),
    /// `*T` / `*mut T`: unchecked pointer.
    Ptr(bool, &'static Type),
    /// Function without a return value.
    Unit,
    /// Not inferred yet (only during recursion).
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FnType {
    pub params: Vec<Type>,
    pub ret: Type,
}

impl Type {
    /// Shared with reference counting: each read is one more reference.
    pub fn is_shared(self) -> bool {
        matches!(self, Type::Chan(_) | Type::Fn(_) | Type::Any)
    }
    pub fn name(self) -> String {
        let m = |mutable: bool| if mutable { "mut " } else { "" };
        match self {
            Type::Ref(mutable, t) => return format!("&{}{}", m(mutable), t.name()),
            Type::Ptr(mutable, t) => return format!("*{}{}", m(mutable), t.name()),
            Type::List(t) => return format!("list<{}>", t.name()),
            Type::Map(k, v) => {
                let k = if *k == Type::String { "str".to_string() } else { k.name() };
                return format!("map<{k}, {}>", v.name());
            }
            Type::Array(t, n) => return format!("[{}; {n}]", t.name()),
            Type::Fallible(t) => return format!("({}, error)", t.name()),
            Type::Optional(Type::Union(_)) => return format!("{}|nil", self.inner().name()),
            Type::Optional(t) => return format!("{}?", t.name()),
            Type::Chan(Type::Named(_, n, _)) => return n.to_string(),
            Type::Union(members) => return members.iter().map(|m| member_name(*m)).collect::<Vec<_>>().join("|"),
            Type::Chan(t) => return format!("chan<{}>", t.name()),
            Type::Task(Type::Unit) => return "task".into(),
            Type::Task(t) => return format!("task<{}>", t.name()),
            Type::Fn(f) => {
                let params: Vec<String> = f.params.iter().map(|t| t.name()).collect();
                let ret = if f.ret == Type::Unit { String::new() } else { format!(": {}", f.ret.name()) };
                return format!("fn({}){ret}", params.join(", "));
            }
            _ => {}
        }
        match self {
            Type::Ref(..) | Type::Ptr(..) | Type::List(_) | Type::Array(..) | Type::Map(..) | Type::Fallible(_) | Type::Optional(_) | Type::Chan(_) | Type::Task(_) | Type::Fn(_) | Type::Union(_) => unreachable!(),
            Type::Error => "error",
            Type::Struct(_, n) | Type::Named(_, n, _) => n,
            Type::Int => "int",
            Type::Sized(k) => k.name(),
            Type::Float => "float",
            Type::F32 => "float32",
            Type::Duration => "duration",
            Type::Char => "char",
            Type::Bool => "bool",
            Type::Str => "str",
            Type::String => "String",
            Type::Bytes => "bytes",
            Type::Any => "any",
            Type::Unit => "nothing",
            Type::Unknown => "unknown",
        }
        .to_string()
    }
    /// Has an owner, which frees it.
    pub fn is_owned(self) -> bool {
        matches!(self, Type::String | Type::Error | Type::Optional(_) | Type::Chan(_) | Type::Task(_) | Type::Fn(_) | Type::Any | Type::Union(_)) || self.is_compound()
    }
    /// The handle of a task whose error would be lost with it.
    pub fn is_fallible_task(self) -> bool {
        matches!(self, Type::Task(Type::Fallible(_) | Type::Error | Type::Optional(Type::Error)))
    }
    /// Has the handle of a task in a place where it cannot be: the program could make tasks that wait for each other.
    fn keeps_task(self) -> bool {
        match self {
            Type::Optional(t) | Type::List(t) | Type::Array(t, _) | Type::Map(_, t) | Type::Chan(t) | Type::Ref(_, t) | Type::Ptr(_, t) => {
                matches!(t, Type::Task(_)) || t.keeps_task()
            }
            Type::Fallible(t) | Type::Task(t) => t.keeps_task(),
            Type::Union(members) => members.iter().any(|t| t.keeps_task()),
            _ => false,
        }
    }
    /// Structs, lists and arrays.
    pub fn is_compound(self) -> bool {
        matches!(self.inner(), Type::Struct(..) | Type::List(_) | Type::Array(..) | Type::Map(..) | Type::Bytes)
    }
    /// The type, or the target if it is a reference.
    pub fn inner_ref(self) -> Type {
        match self {
            Type::Ref(_, t) => *t,
            t => t,
        }
    }
    /// The `T` of `T?`; other types stay the same.
    pub fn inner(self) -> Type {
        match self {
            Type::Optional(t) => *t,
            t => t,
        }
    }
    /// `T?` of a value that is copied: lives in its own cell.
    pub fn is_boxed_optional(self) -> bool {
        matches!(self, Type::Optional(t) if !t.is_owned())
    }
    pub fn element(self) -> Option<Type> {
        match self {
            Type::List(t) | Type::Array(t, _) => Some(*t),
            Type::Bytes => Some(Type::Int),
            _ => None,
        }
    }
    pub fn is_text(self) -> bool {
        matches!(self, Type::Str | Type::String)
    }
    pub fn is_int(self) -> bool {
        matches!(self, Type::Int | Type::Sized(_))
    }
    pub fn is_float(self) -> bool {
        matches!(self, Type::Float | Type::F32)
    }
    /// The members of a union, also of `(A|B)?`.
    pub fn members(self) -> Option<&'static [Type]> {
        match self.inner() {
            Type::Union(m) => Some(m),
            _ => None,
        }
    }
    pub fn is_number(self) -> bool {
        self.is_int() || self.is_float()
    }
}

/// Type name, with Fogu 0.8's names as synonyms.
fn type_from_name(n: &str) -> Option<Type> {
    named_type(n, &[])
}

fn named_type(n: &str, structs: &[TypeName]) -> Option<Type> {
    use IntKind::*;
    let parts = outer_parts(n);
    if parts.len() > 1 {
        let nil = parts.contains(&"nil");
        let members = parts.iter().filter(|p| **p != "nil").map(|p| named_type(p, structs)).collect::<Option<Vec<_>>>()?;
        return union_of(&members, nil).ok();
    }
    // an element has to be a value: neither a view nor a reference
    // in a container, `str` is owned text
    let element = |t: &str| {
        let t = named_type(t, structs).filter(|t| !matches!(t, Type::Ref(..) | Type::Error | Type::Task(_)))?;
        Some(intern(if t == Type::Str { Type::String } else { t }))
    };
    if let Some(inner) = n.strip_prefix("fn(") {
        let mut depth = 1;
        let mut params = Vec::new();
        let mut from = 0;
        for (i, c) in inner.char_indices() {
            match c {
                '(' | '<' | '[' => depth += 1,
                ')' | '>' | ']' => depth -= 1,
                _ => {}
            }
            if (depth == 1 && c == ',') || depth == 0 {
                if i > from {
                    params.push(named_type(&inner[from..i], structs)?);
                }
                from = i + 1;
            }
            if depth == 0 {
                break;
            }
        }
        let optional = &inner[from..] == "?";
        let rest = if optional { "" } else { &inner[from..] };
        let ret = match rest.strip_prefix(':') {
            Some(t) => return_type(&(t.to_string(), Span::default()), structs).ok()?,
            None if rest.is_empty() => Type::Unit,
            None => return None,
        };
        if matches!(ret, Type::Ref(..)) {
            return None;
        }
        let ty = Type::Fn(Box::leak(Box::new(FnType { params, ret })));
        return Some(if optional { Type::Optional(intern(ty)) } else { ty });
    }
    if let Some(inner) = n.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        return named_type(inner, structs);
    }
    if let Some(inner) = n.strip_prefix("map<").and_then(|r| r.strip_suffix('>')) {
        // the comma that separates the key from the value is the outer one
        let mut depth = 0;
        let at = inner.char_indices().find(|&(_, c)| {
            depth += i32::from("<[(".contains(c)) - i32::from(">])".contains(c));
            c == ',' && depth == 0
        })?;
        let key = element(&inner[..at.0])?;
        if !(*key == Type::String || *key == Type::Char || *key == Type::Bool || key.is_int()) {
            return None;
        }
        return Some(Type::Map(key, element(&inner[at.0 + 1..])?));
    }
    if let Some(inner) = n.strip_prefix("chan<").and_then(|r| r.strip_suffix('>')) {
        // a closed channel gives `nil`: the element cannot itself be `nil`
        let t = match named_type(inner, structs)? {
            Type::Ref(..) | Type::Ptr(..) | Type::Error | Type::Optional(_) | Type::Task(_) => return None,
            Type::Str => Type::String,
            t => t,
        };
        return Some(Type::Chan(intern(t)));
    }
    if let Some(inner) = n.strip_prefix("task<").and_then(|r| r.strip_suffix('>')) {
        let t = return_type(&(inner.to_string(), Span::default()), structs).ok()?;
        return (!matches!(t, Type::Ref(..))).then(|| Type::Task(intern(t)));
    }
    if let Some(inner) = n.strip_prefix("list<").and_then(|r| r.strip_suffix('>')) {
        return Some(Type::List(element(inner)?));
    }
    if let Some(inner) = n.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        let (t, len) = inner.rsplit_once(';')?;
        return Some(Type::Array(element(t)?, len.parse().ok()?));
    }
    if !n.starts_with(['&', '*']) {
        if let Some(rest) = n.strip_suffix('?') {
            return optional_of(named_type(rest, structs)?);
        }
    }
    for (prefix, is_ref) in [("&", true), ("*", false)] {
        if let Some(rest) = n.strip_prefix(prefix) {
            let (mutable, rest) = match rest.strip_prefix("mut ") {
                Some(r) => (true, r),
                None => (false, rest),
            };
            let to = intern(named_type(rest, structs)?);
            // no reference to a reference or to a view; no pointers to text
            return match (is_ref, to) {
                // it is already shared, and can change
                (true, Type::Any) => Some(Type::Ref(false, &Type::Any)),
                (true, Type::Ref(..) | Type::Str | Type::Task(_)) => None,
                (false, t) if t.is_owned() || matches!(t, Type::Ref(..) | Type::Str) => None,
                (true, _) => Some(Type::Ref(mutable, to)),
                (false, _) => Some(Type::Ptr(mutable, to)),
            };
        }
    }
    Some(match n {
        "int" | "i64" | "int64" => Type::Int,
        "i8" | "int8" => Type::Sized(I8),
        "i16" | "int16" => Type::Sized(I16),
        "i32" | "int32" => Type::Sized(I32),
        "u8" | "uint8" | "byte" => Type::Sized(U8),
        "u16" | "uint16" => Type::Sized(U16),
        "u32" | "uint32" => Type::Sized(U32),
        "u64" | "uint64" => Type::Sized(U64),
        "usize" => Type::Sized(Usize),
        "isize" => Type::Sized(Isize),
        "float" | "float64" => Type::Float,
        "float32" => Type::F32,
        "char" => Type::Char,
        "bool" => Type::Bool,
        // `string` is the name that Fogu 0.8 also gives `str`
        "str" | "string" => Type::Str,
        "String" => Type::String,
        "error" => Type::Error,
        "bytes" => Type::Bytes,
        _ => match structs.iter().position(|s| s.name == n) {
            Some(i) if structs[i].shared.is_some() => return shared::named(i as u32, structs[i], None),
            Some(i) => Type::Struct(i as u32, structs[i].name),
            None if n.ends_with('>') => {
                let (name, argument) = n.strip_suffix('>')?.split_once('<')?;
                let i = structs.iter().position(|s| s.name == name && s.shared.is_some())?;
                return shared::named(i as u32, structs[i], Some(*element(argument)?));
            }
            // the name that Fogu 0.8 gives it
            None if n == "buffer" => Type::Bytes,
            // new in 0.9.2: a program may already have a struct with that name
            None if n == "duration" => Type::Duration,
            None if n == "task" => Type::Task(&Type::Unit),
            None if is_any(n) => Type::Any,
            None => return None,
        },
    })
}

/// The name of a struct, and for a `shared struct` whether it is written `Name<T>`.
#[derive(Clone, Copy)]
struct TypeName {
    name: &'static str,
    shared: Option<bool>,
}

/// `list`, `map` and `fn` without more, as Fogu 0.8 writes them, do not say what is inside.
fn is_any(name: &str) -> bool {
    matches!(name, "any" | "list" | "map" | "fn")
}

/// Is every text that `v` may be written in the program? A block of type `str` only has such a value.
fn is_program_text(v: &TExpr) -> bool {
    match &v.kind {
        TKind::Str(_) => true,
        TKind::Ternary(_, a, b) => is_program_text(a) && is_program_text(b),
        TKind::Block(..) => v.ty == Type::Str,
        _ => false,
    }
}

fn intern(t: Type) -> &'static Type {
    Box::leak(Box::new(t))
}

/// `T?` of a written type; `(A|B|nil)?` is the same type.
fn optional_of(t: Type) -> Option<Type> {
    let t = match t {
        Type::Optional(Type::Union(_)) => return Some(t),
        Type::Ref(..) | Type::Ptr(..) | Type::Error | Type::Optional(_) | Type::Chan(_) | Type::Task(_) => return None,
        Type::Str => Type::String,
        t => t,
    };
    Some(any::optional(t))
}

/// The parts of the text of a type that are separated by a `|` outside every `<>`, `()` and `[]`.
fn outer_parts(n: &str) -> Vec<&str> {
    let mut depth = 0;
    let mut parts = Vec::new();
    let mut from = 0;
    for (i, c) in n.char_indices() {
        depth += i32::from("<([".contains(c)) - i32::from(">)]".contains(c));
        if c == '|' && depth == 0 {
            parts.push(&n[from..i]);
            from = i + 1;
        }
    }
    parts.push(&n[from..]);
    parts
}

/// The name of a member in the name of a union: text is `str`, and a function is in parentheses.
fn member_name(t: Type) -> String {
    match t {
        Type::String => "str".to_string(),
        Type::Fn(_) => format!("({})", t.name()),
        t => t.name(),
    }
}

/// The order of the members of a union.
fn member_rank(t: Type) -> (u8, u32) {
    match t {
        Type::Int => (0, 0),
        Type::Sized(k) => (1, k as u32),
        Type::Float => (2, 0),
        Type::F32 => (3, 0),
        Type::Duration => (3, 1),
        Type::Char => (4, 0),
        Type::Bool => (5, 0),
        Type::String => (6, 0),
        Type::Bytes => (7, 0),
        Type::List(_) => (8, 0),
        Type::Array(..) => (9, 0),
        Type::Map(..) => (10, 0),
        Type::Struct(i, _) => (11, i),
        Type::Fn(_) => (12, 0),
        _ => (13, 0),
    }
}

/// The union of these types, flattened and in order; with `nil`, optional. One member is that type itself.
pub fn union_of(parts: &[Type], nil: bool) -> Result<Type, String> {
    fn add(t: Type, members: &mut Vec<Type>, nil: &mut bool) -> Result<(), String> {
        match t {
            Type::Union(inner) => inner.iter().try_for_each(|m| add(*m, members, nil)),
            Type::Optional(inner) => {
                *nil = true;
                add(*inner, members, nil)
            }
            Type::Ref(..) | Type::Ptr(..) | Type::Error | Type::Fallible(_) | Type::Task(_) | Type::Unit | Type::Unknown => {
                Err(format!("a union cannot hold {}", t.name()))
            }
            Type::Str => add(Type::String, members, nil),
            t => {
                if !members.contains(&t) {
                    members.push(t);
                }
                Ok(())
            }
        }
    }
    let (mut members, mut nil) = (Vec::new(), nil);
    for &t in parts {
        add(t, &mut members, &mut nil)?;
    }
    members.sort_by_key(|t| (member_rank(*t), t.name()));
    let t = match members.len() {
        0 => return Err("'nil' is a type only in a union: write T?".to_string()),
        1 => members[0],
        _ => Type::Union(Box::leak(members.into_boxed_slice())),
    };
    if !nil {
        return Ok(t);
    }
    optional_of(t).ok_or_else(|| format!("{} cannot be nil", t.name()))
}

/// Why the text of a written type that has a `|` is not a type.
fn union_problem(n: &str, structs: &[TypeName]) -> Option<String> {
    let inner = n.strip_suffix('?').and_then(|r| r.strip_prefix('(')).and_then(|r| r.strip_suffix(')')).unwrap_or(n);
    let parts = outer_parts(inner);
    if parts.len() < 2 {
        return (n == "nil").then(|| "'nil' is a type only in a union: write T?".to_string());
    }
    let mut members = Vec::new();
    for p in parts.iter().filter(|p| **p != "nil") {
        match named_type(p, structs) {
            Some(t) => members.push(t),
            None => return Some(union_problem(p, structs).unwrap_or_else(|| format!("unknown or unsupported type '{p}'"))),
        }
    }
    union_of(&members, parts.contains(&"nil")).err()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Local(usize),
    Global(usize),
}

#[derive(Debug, Clone)]
pub struct TExpr {
    pub kind: TKind,
    pub ty: Type,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TKind {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Load(Place),
    /// Transfer of a `String`: the source is left empty.
    Move(Place),
    Neg(Box<TExpr>),
    Not(Box<TExpr>),
    /// Both operands already have the same type.
    Binary(BinOp, Box<TExpr>, Box<TExpr>),
    Ternary(Box<TExpr>, Box<TExpr>, Box<TExpr>),
    /// Statements, and the local that has the value after them.
    Block(Vec<TStmt>, usize),
    /// Conversion to the type of the expression.
    Convert(Box<TExpr>),
    /// Number of characters of a string.
    Len(Box<TExpr>),
    Call(usize, Vec<TExpr>),
    /// Call to an `extern` function.
    Extern(usize, Vec<TExpr>),
    /// Address of a local variable; the type says whether it is `&`, `&mut` or a pointer.
    AddrOf(Place),
    Deref(Box<TExpr>),
    /// Pointer plus a number of elements.
    Offset(Box<TExpr>, Box<TExpr>),
    /// Value of field `n` of a struct.
    Field(Box<TExpr>, usize),
    /// Address of the field, for references and method receivers.
    FieldAddr(Box<TExpr>, usize),
    /// New struct: initial values of all the fields and, if there is one, the constructor.
    New(Vec<TExpr>, Option<(usize, Vec<TExpr>)>),
    /// List or array with these elements.
    ListNew(Vec<TExpr>),
    /// Borrow of a temporary, freed after the call that receives it.
    TempRef(Box<TExpr>),
    /// Holds a temporary in a hidden local while the second expression uses it.
    Bind(usize, Box<TExpr>, Box<TExpr>),
    Index(Box<TExpr>, Box<TExpr>),
    IndexAddr(Box<TExpr>, Box<TExpr>),
    Push(Box<TExpr>, Box<TExpr>),
    Pop(Box<TExpr>),
    Contains(Box<TExpr>, Box<TExpr>),
    MapNew(Vec<(TExpr, TExpr)>),
    /// Value of the key, or the second argument if it does not exist.
    MapGet(Box<TExpr>, Box<TExpr>, Box<TExpr>),
    Remove(Box<TExpr>, Box<TExpr>),
    /// A copy with everything inside it.
    Copy(Box<TExpr>),
    Keys(Box<TExpr>),
    Values(Box<TExpr>),
    /// Key at the given position (for `for`), or, of a list, the part of a text where the loop is (`walks`).
    KeyAt(Box<TExpr>, Box<TExpr>),
    /// `nil` of type `error`.
    Nil,
    /// New channel with this buffer.
    /// A function as a value, with what it keeps from where it was made.
    Closure(usize, Vec<TExpr>),
    /// The address of a function of the program, for C to call.
    Callback(usize),
    /// A call of a value that is a function.
    CallValue(Box<TExpr>, Vec<TExpr>),
    MakeChan(Box<TExpr>),
    /// `<-ch`: the value, or `nil` if the channel is closed. `<-t`: what the function of the task returned.
    Recv(Box<TExpr>),
    Close(Box<TExpr>),
    /// `fg f()` as a value: the call, and the name of the function for messages.
    /// The last one: it is a call of a `sync.Worker`, which runs beside the first core.
    Spawn(Box<TExpr>, String, bool),
    /// A `T` as `T?`.
    Some(Box<TExpr>),
    /// The value of a copyable `T?` known not to be `nil`.
    Unwrap(Box<TExpr>),
    /// Copy of a `T?` read from a variable.
    CloneOpt(Box<TExpr>),
    /// `a ?? b`.
    Coalesce(Box<TExpr>, Box<TExpr>),
    /// `error(message)`: the error is the message itself, which now has this owner.
    /// With its code, if it has one.
    MakeError(Box<TExpr>, Option<Box<TExpr>>),
    /// `e.code`.
    ErrorCode(Box<TExpr>),
    /// `err != nil`.
    IsSome(Box<TExpr>),
    ErrorMessage(Box<TExpr>),
    /// `f()?`: the call and the variables to free if the error propagates.
    Try(Box<TExpr>, Vec<TStmt>, Vec<Place>),
    /// Any value as `any`, and back, which is checked when the program runs.
    ToAny(Box<TExpr>),
    /// With the name of the field that it is for, or "".
    /// What comes out of an `any`, the field it is for, and whether the program wrote `str` (shown in errors).
    FromAny(Box<TExpr>, String, bool),
    /// An operation of the runtime with `any`: `fogu_any_` and this name. It only looks at its arguments.
    AnyCall(&'static str, Vec<TExpr>),
    /// An `any` as the two results `(any, error)`.
    Split(Box<TExpr>),
    /// A member, or a `T?` of one, as a union (`A|B` or `(A|B)?`): a new cell.
    Wrap(Box<TExpr>),
    /// Is the union one of these members, or `nil` (the flag)?
    IsCase(Box<TExpr>, &'static [Type], bool),
    /// `union == member`: the member is compared only if the union is one.
    CaseEq(Box<TExpr>, Box<TExpr>),
    /// `typeof` of a union: the name of the member that it holds, or `nil`.
    TypeName(Box<TExpr>),
}

#[derive(Debug, Clone)]
pub enum TStmt {
    /// First write (declaration).
    Store(Place, TExpr),
    /// Assignment: the previous value of a `String` is freed.
    Assign(Place, TExpr),
    /// Write through a reference or pointer.
    Poke(TExpr, TExpr),
    /// `obj.field = v`.
    SetField(TExpr, usize, TExpr),
    /// `obj[i] = v`.
    SetIndex(TExpr, TExpr, TExpr),
    /// Frees the `String`s in the list; `end` marks the lexical end of the scope.
    Drop { places: Vec<Place>, end: bool },
    Print(Vec<TExpr>),
    Expr(TExpr),
    If(TExpr, Vec<TStmt>, Vec<TStmt>),
    /// `cond` is absent in `loop`; `step` is the target of `continue`.
    Loop { cond: Option<TExpr>, body: Vec<TStmt>, step: Vec<TStmt> },
    Break,
    Continue,
    /// The value is evaluated before freeing the list.
    Return(Option<TExpr>, Vec<Place>),
    /// `return value, error`; without a value (`nil`) it returns the zero of the type.
    ReturnPair(Option<TExpr>, TExpr, Vec<Place>),
    /// `const v, err = f()`.
    StorePair(Option<Place>, Place, TExpr),
    /// `fg f()`; the expression is the call.
    Spawn(TExpr),
    /// `const _ = fg f()`: the task goes on, and its result and its error are not wanted.
    Discard(TExpr),
    Send(TExpr, TExpr),
    Select { cases: Vec<TCase>, default: Option<Vec<TStmt>> },
}

#[derive(Debug, Clone)]
pub enum TOp {
    Receive(TExpr, Place),
    /// A task has ended; the body of the case begins by receiving it.
    Task(TExpr),
    Send(TExpr, TExpr),
    /// Nanoseconds.
    Timeout(TExpr),
}

#[derive(Debug, Clone)]
pub struct TCase {
    pub op: TOp,
    pub body: Vec<TStmt>,
}

#[derive(Debug, Clone)]
pub struct TFunction {
    pub name: String,
    pub params: Vec<Type>,
    pub ret: Type,
    pub locals: Vec<(String, Type)>,
    /// Locals whose address is used: they live in their own cell.
    pub boxed: HashSet<usize>,
    pub body: Vec<TStmt>,
}

#[derive(Debug, Clone)]
pub struct TExtern {
    pub name: String,
    pub blocking: bool,
    pub params: Vec<Type>,
    pub ret: Type,
}

pub struct TProgram {
    pub closures: Vec<Closure>,
    pub functions: Vec<TFunction>,
    pub main: TFunction,
    pub globals: Vec<Type>,
    /// Those of `Program::constants` with text.
    pub constants: HashSet<usize>,
    /// Those of `const`: nothing changes them, nor what is inside.
    pub fixed: HashSet<usize>,
    pub externs: Vec<TExtern>,
    /// The functions that C can call: their names there, and which ones they are.
    pub for_c: Vec<(String, usize)>,
    /// Types of the fields of each struct.
    pub structs: Vec<Vec<Type>>,
    /// The structs that are in an `any` somewhere.
    pub classes: HashMap<u32, Class>,
    /// The names of the fields of each struct.
    pub field_names: Vec<Vec<String>>,
}

/// What can be done with a struct that is in an `any`.
#[derive(Debug, Clone)]
pub struct Class {
    pub fields: Vec<String>,
    pub methods: Vec<Method>,
}

#[derive(Debug, Clone)]
pub struct Method {
    pub name: String,
    pub function: usize,
    /// Changes the struct.
    pub mutable: bool,
}

type R<T> = Result<T, Diagnostic>;

fn fail<T>(msg: impl Into<String>, span: Span) -> R<T> {
    Err(Diagnostic::new(msg, span))
}

#[derive(Debug, Clone, Copy)]
struct Var {
    place: Place,
    ty: Type,
    mutable: bool,
    /// `let` without annotation: may go from `str` to `String` (position of the declaration).
    decl: Option<Span>,
    /// Declared with `const`.
    constant: bool,
    /// It belongs to the function around this one: the local has its address.
    outer: bool,
}

/// State of the function being checked.
#[derive(Default)]
struct Frame {
    locals: Vec<(String, Type)>,
    scopes: Vec<HashMap<String, Var>>,
    /// Scope depth at the entry of each loop.
    loops: Vec<usize>,
    in_function: bool,
    /// `(x) => call(x)`: the call may return nothing.
    short: bool,
    /// A function that is a value: how many of its first locals are copies that it keeps.
    kept: usize,
    unsafe_depth: usize,
    boxed: HashSet<usize>,
    declared_ret: Option<Type>,
    returns: Vec<(Type, Span)>,
    /// The function returns `(T, error)`.
    fallible: bool,
    /// The first `?` on a pair in a function without an annotation that returns no pair: refused at the
    /// end, when the types of its returns say which hint fits.
    pair_try: Option<Span>,
    /// A default value of a field is being checked, in the frame of the function that has the `new`.
    in_default: bool,
    /// Compound results that are only valid after the error is checked.
    unchecked: Vec<(usize, usize)>,
    /// `T?` locals known not to be `nil` at this point.
    narrowed: Narrowed,
    /// What comes before a `?.`, already checked, by its place.
    tried: Vec<(Span, TExpr)>,
    /// What was known at each `break` and `continue` of the loop being checked.
    exits: Vec<Narrowed>,
    /// For each block around this point that gives a value: where it goes, and the type that its place wants.
    gives: Vec<(usize, Option<Type>)>,
    /// The scope of what the function declares outside any block: that of its parameters, or in `main` its own.
    base: usize,
    defers: Vec<Deferred>,
    /// What was deferred is being checked.
    leaving: bool,
    /// What has to run before the body.
    prologue: Vec<TStmt>,
    /// What the blocks inside the statement being checked assign to.
    loose: Vec<usize>,
    /// Locals whose type is an interface, or a list of one: only what it says can be used.
    contracts: HashMap<usize, usize>,
    /// The variable of a `for` over one of those lists, before it is declared.
    coming: Option<(String, usize)>,
    /// The functions inside this one, and those of the functions around it that it can call.
    inner: Vec<Inner>,
    /// The function being checked, if it is one of those.
    id: usize,
    /// How many of its first locals are variables of what is around it.
    around: usize,
}

/// `defer`: what each way out of the function does after that point.
#[derive(Clone)]
struct Deferred {
    body: Vec<Stmt>,
    /// The arguments of the call, evaluated when the program passed there.
    held: Vec<(String, Var)>,
    /// It is inside a block: says whether the program passed there.
    passed: Option<usize>,
}

/// What is known about the locals at a point: those that are not `nil`, and the type that each union has.
#[derive(Debug, Clone, Default)]
struct Narrowed {
    some: HashSet<usize>,
    /// A member, the members that remain (a smaller union), or those and `nil`.
    cases: HashMap<usize, Type>,
}

impl Narrowed {
    fn contains(&self, l: &usize) -> bool {
        self.some.contains(l)
    }
    fn insert(&mut self, l: usize) {
        self.some.insert(l);
    }
    /// Nothing is known about it any more.
    fn remove(&mut self, l: &usize) {
        self.some.remove(l);
        self.cases.remove(l);
    }
    /// Only what `other` knows too.
    fn meet(&mut self, other: &Narrowed) {
        self.some.retain(|l| other.some.contains(l));
        self.cases.retain(|l, t| other.cases.get(l) == Some(t));
    }
}

impl Frame {
    /// Back to what was known about `nil`, but for what a block of this statement may have changed.
    fn restore(&mut self, narrowed: Narrowed) {
        self.narrowed = narrowed;
        self.loose.iter().for_each(|l| self.narrowed.remove(l));
    }
}

/// A function that is also a value: its first parameters are what it keeps.
#[derive(Debug, Clone)]
pub struct Closure {
    pub function: usize,
    pub kept: Vec<Type>,
    /// The type of the value: the other parameters.
    pub ty: Type,
}

/// `fn name() { ... }` inside a function.
#[derive(Clone)]
struct Inner {
    function: Rc<Function>,
    /// The scope of the frame that has its name.
    depth: usize,
}

/// The same, as it is checked: its first parameters are the variables that it uses from around it, which are
/// those of `vars`, and also those that the functions that it calls use.
#[derive(Clone)]
struct Within {
    function: Rc<Function>,
    vars: Vec<(String, Var)>,
    inner: Vec<Inner>,
}

/// The index of one of them is this and its position.
const INNER: usize = 1 << 41;

/// A function without a name; the first parameters are what it uses from around it.
#[derive(Clone)]
struct Lambda {
    function: Function,
    kept: usize,
    /// What it can call.
    inner: Vec<Inner>,
    /// What its place wants, if it does not say what it returns.
    ret: Option<Type>,
}

/// The index of a function without a name is this and its position: the others are in the program.
const LAMBDA: usize = 1 << 40;

struct Checker<'a> {
    prog: &'a Program,
    seen: &'a super::Seen,
    hints: HashMap<(usize, Vec<Type>), Type>,
    instances: HashMap<(usize, Vec<Type>), usize>,
    functions: Vec<TFunction>,
    lambdas: HashMap<usize, Lambda>,
    closures: std::collections::BTreeMap<usize, Closure>,
    globals: Vec<Type>,
    /// For `TProgram::constants`.
    constants: HashSet<usize>,
    fixed: HashSet<usize>,
    global_names: HashMap<String, Var>,
    /// Names used inside functions: the top-level variables with these names are globals.
    shared: HashSet<String>,
    depth: usize,
    /// How many instances of each function are being checked, one inside another.
    inside: HashMap<usize, usize>,
    /// Declarations that receive owned text and are therefore `String`.
    promoted: Vec<Span>,
    /// What the functions inside others change from around them: the function, and which of its first parameters.
    changed: HashSet<(usize, usize)>,
    within: HashMap<usize, Within>,
    /// The types of the parameters of a function that nothing called.
    checking: Option<Vec<Type>>,
    externs: Vec<TExtern>,
    /// The name for C, and the function.
    for_c: Vec<(String, usize)>,
    structs: Vec<StructInfo>,
    names: Vec<TypeName>,
    /// The functions that are a `sync.Worker`: the name of its type, and what it calls.
    workers: Vec<(&'static str, Expr)>,
}

#[derive(Clone)]
struct StructInfo {
    name: &'static str,
    fields: Vec<(String, Type, Option<Expr>)>,
    ctor: Option<usize>,
    /// Name -> (function, changes `self`).
    methods: HashMap<String, (usize, bool)>,
}

const BUILTINS: [&str; 6] = ["print", "len", "typeof", "error", "parseInt", "parseFloat"];

/// Bytes for a native function, which takes an `i64` on every system; only the standard modules have them.
const HANDLE: Type = Type::Sized(IntKind::U64);

/// Builtin functions: `print`, `len`, `typeof`, `error`, `parseInt`, `parseFloat` and one conversion per type name.
pub fn is_builtin(name: &str) -> bool {
    BUILTINS.contains(&name) || (name != "bool" && name != "buffer" && name != "task" && name != "duration" && name != "string" && !is_any(name) && type_from_name(name).is_some())
}

/// Copies to each struct the fields and methods of those that it embeds, except the ones that it has.
fn embedded(source: &Program) -> R<Program> {
    let mut prog = source.clone();
    for i in 0..prog.structs.len() {
        let mut st = prog.structs[i].clone();
        for (name, span) in std::mem::take(&mut st.embeds).into_iter().rev() {
            let Some(base) = prog.structs[..i].iter().find(|s| s.name == name && s.shared.is_none()) else {
                return fail(format!("'embed' needs a struct declared before this one, not '{name}'"), span);
            };
            let taken = |n: &str| st.fields.iter().any(|f| f.name == n) || st.methods.iter().any(|m| m.name == n);
            let fields: Vec<FieldDecl> = base.fields.iter().filter(|f| !taken(&f.name)).cloned().collect();
            let methods: Vec<Function> = base.methods.iter().filter(|m| !taken(&m.name)).cloned().collect();
            st.fields.splice(0..0, fields);
            st.methods.extend(methods);
        }
        prog.structs[i] = st;
    }
    Ok(prog)
}

/// Does a type, as it is written, have the name of an interface?
fn names_interface(t: &(String, Span), interfaces: &[Struct]) -> bool {
    !interfaces.is_empty() && words(&t.0).any(|w| interfaces.iter().any(|i| i.name == w))
}

fn words(ty: &str) -> impl Iterator<Item = &str> {
    ty.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
}

/// `Shape`, `&Shape`, `&mut Shape`, `list<Shape>` or, for a result, `(Shape,error)`: the part of the type around
/// the interface, and which one it is.
fn interface_in<'a>(ty: &'a str, interfaces: &[Struct]) -> Option<(&'a str, usize)> {
    let (around, name) = if let Some(t) = ty.strip_prefix("&mut ") {
        ("&mut", t)
    } else if let Some(t) = ty.strip_prefix('&') {
        ("&", t)
    } else if let Some(t) = ty.strip_prefix("list<").and_then(|t| t.strip_suffix('>')) {
        ("list", t)
    } else if let Some(t) = ty.strip_prefix('(').and_then(|t| t.strip_suffix(",error)")) {
        ("pair", t)
    } else {
        ("", ty)
    };
    interfaces.iter().position(|i| i.name == name).map(|i| (around, i))
}

/// An interface that is the type of something: the type comes from the value, which has to satisfy it.
fn take_interface(ty: &mut Option<(String, Span)>, interfaces: &[Struct], places: &[&str]) -> R<Option<(String, Span)>> {
    let Some(t) = ty.as_ref().filter(|t| names_interface(t, interfaces)) else { return Ok(None) };
    match interface_in(&t.0, interfaces) {
        Some((around, _)) if places.contains(&around) => Ok(ty.take()),
        _ => Err(Diagnostic::new(format!("an interface cannot be used as in '{}' yet", t.0), t.1)
            .with_note("it is for a parameter, a result or a variable: Shape, &Shape, &mut Shape or list<Shape>")),
    }
}

fn open_types(f: &mut Function, interfaces: &[Struct]) -> R<()> {
    for p in &mut f.params {
        p.needs = take_interface(&mut p.ty, interfaces, if p.rest { &[] } else { &["", "&", "&mut", "list"] })?;
        if let (Some(needs), Some(d)) = (&p.needs, &p.default) {
            if matches!(d.kind, ExprKind::Nil) {
                return fail(format!("'nil' does not fit in {}, which is an interface", needs.0), d.span);
            }
        }
    }
    f.needs = take_interface(&mut f.ret, interfaces, &["", "list", "pair"])?;
    Ok(())
}

pub fn check(source: &Program, notes: &super::Seen) -> R<TProgram> {
    let mut source = embedded(source)?;
    let interfaces = source.interfaces.clone();
    for f in &mut source.functions {
        open_types(f, &interfaces)?;
    }
    for s in &mut source.structs {
        s.ctor.iter_mut().chain(&mut s.methods).try_for_each(|f| open_types(f, &interfaces))?;
        for f in &mut s.fields {
            f.needs = take_interface(&mut f.ty, &interfaces, &[""])?;
            if let (Some(needs), None) = (&f.needs, &f.default) {
                return fail(format!("field '{}' needs a default value, which gives it its type: '{}' is an interface", f.name, needs.0), f.span);
            }
        }
    }
    let source = &source;
    let mut type_names = HashSet::new();
    for st in source.structs.iter().chain(&source.interfaces) {
        if is_builtin(&st.name) || st.name == "bool" || st.name == "String" || !type_names.insert(st.name.as_str()) {
            return fail(format!("'{}' is already declared", st.name), st.span);
        }
    }
    let names: Vec<TypeName> = source.structs.iter().map(|s| TypeName { name: Box::leak(s.name.clone().into_boxed_str()), shared: s.shared }).collect();
    let (expanded, structs) = methods(source, &names)?;
    let prog = &expanded;
    let mut seen = HashSet::new();
    for f in &prog.functions {
        if !seen.insert(f.name.as_str()) || is_builtin(&f.name) {
            return fail(format!("'{}' is already declared", f.name), f.span);
        }
        for (i, p) in f.params.iter().enumerate() {
            if f.params[..i].iter().any(|q| q.name == p.name) {
                return fail(format!("duplicate parameter '{}'", p.name), p.span);
            }
        }
    }
    let mut externs: Vec<TExtern> = Vec::new();
    for f in &prog.externs {
        if reserved_in_c(&f.name) || !seen.insert(f.name.as_str()) || is_builtin(&f.name) {
            return fail(format!("'{}' is already declared or reserved", f.name), f.span);
        }
        let (mut params, blocking) = (Vec::new(), f.blocking);
        for p in &f.params {
            let t = p.ty.as_ref().expect("parser: extern parameters are typed");
            let ty = annotation(t, &names)?;
            if let Some(f) = c_callback(ty) {
                if blocking {
                    return Err(Diagnostic::new("a function that is 'blocking' cannot receive a function", t.1)
                        .with_note("it runs in another thread, and C can only call the program from the thread that called it"));
                }
                if let Some(bad) = f.params.iter().find(|p| !in_c(**p)) {
                    return fail(format!("C cannot give {} to a function: use numbers, bool, char or pointers", bad.name()), t.1);
                }
                if f.ret != Type::Unit && !in_c(f.ret) {
                    return fail(format!("C cannot take {} from a function: use a number, bool, char or a pointer", f.ret.name()), t.1);
                }
            } else if ty.is_owned() || matches!(ty, Type::Ref(..)) {
                return fail(format!("a C function cannot take {}: use str or a pointer", ty.name()), t.1);
            }
            params.push(ty);
        }
        let ret = match &f.ret {
            Some(t) => match annotation(t, &names)? {
                ty if ty.is_owned() || matches!(ty, Type::Str | Type::Ref(..)) => {
                    return fail(format!("a C function cannot return {}: use *u8", ty.name()), t.1)
                }
                ty => ty,
            },
            None => Type::Unit,
        };
        externs.push(TExtern { name: f.name.clone(), blocking: f.blocking, params, ret });
    }
    let mut for_c: HashSet<&str> = externs.iter().map(|f| f.name.as_str()).collect();
    for (_, name, span) in &prog.for_c {
        if reserved_in_c(name) || name.starts_with("fogu_") {
            return fail(format!("'{name}' is a name of the runtime or of the C library: C could not call this function"), *span);
        }
        if !for_c.insert(name) {
            return fail(format!("C has one place for all its names, and '{name}' is already there"), *span);
        }
    }
    let mut shared = HashSet::new();
    for f in &prog.functions {
        names_of(f, &HashSet::new(), &mut shared);
    }
    // `new` uses the default values in any place
    for d in prog.structs.iter().flat_map(|s| &s.fields).filter_map(|f| f.default.as_ref()) {
        names_in_expr(d, &HashSet::new(), &mut shared);
    }
    shared.extend(prog.inner_names.iter().cloned());
    let mut hints = HashMap::new();
    let mut promoted = Vec::new();
    let mut changed = HashSet::new();
    for _ in 0..16 {
        notes.types.borrow_mut().clear();
        let mut c = Checker {
            prog,
            seen: notes,
            hints: hints.clone(),
            instances: HashMap::new(),
            functions: Vec::new(),
            lambdas: HashMap::new(),
            closures: Default::default(),
            globals: Vec::new(),
            constants: HashSet::new(),
            fixed: HashSet::new(),
            global_names: HashMap::new(),
            shared: shared.clone(),
            depth: 0,
            inside: HashMap::new(),
            promoted: promoted.clone(),
            changed: changed.clone(),
            within: HashMap::new(),
            checking: None,
            externs: externs.clone(),
            for_c: Vec::new(),
            structs: structs.clone(),
            names: names.clone(),
            workers: Vec::new(),
        };
        let main = match c.run() {
            Ok(m) => m,
            // a promotion to `String` may fix the error: repeat
            Err(_) if c.promoted.len() > promoted.len() || c.changed.len() > changed.len() => {
                (promoted, changed) = (c.promoted, c.changed);
                continue;
            }
            Err(e) => {
                c.others(&e);
                return Err(e);
            }
        };
        let classes = c.classes(&main.body);
        let next: HashMap<_, _> = c.instances.iter().map(|(k, &i)| (k.clone(), c.functions[i].ret)).collect();
        if next == hints && c.promoted.len() == promoted.len() && c.changed.len() == changed.len() {
            if let Some((k, _)) = next.iter().find(|(_, t)| matches!(t, Type::Unknown | Type::Fallible(Type::Unknown))) {
                let f = c.function(k.0);
                return fail(format!("cannot infer the return type of '{}': annotate it", f.name), f.span);
            }
            let structs = c.structs.iter().map(|s| s.fields.iter().map(|f| f.1).collect()).collect();
            let field_names = c.structs.iter().map(|s| s.fields.iter().map(|f| f.0.clone()).collect()).collect();
            let workers = !c.workers.is_empty();
            let done = TProgram {
                closures: c.closures.into_values().collect(),
                classes,
                functions: c.functions,
                main,
                globals: c.globals,
                constants: c.constants,
                fixed: c.fixed,
                externs: c.externs,
                for_c: c.for_c,
                structs,
                field_names,
            };
            if workers {
                shared::alone(&done)?;
            }
            return Ok(done);
        }
        hints = next;
        (promoted, changed) = (c.promoted, c.changed);
    }
    fail("type inference did not converge: annotate the return types", Span::default())
}

/// Turns methods and constructors into functions `Name.method(self: &Name, ...)` and
/// determines the type of each field.
fn methods(source: &Program, names: &[TypeName]) -> R<(Program, Vec<StructInfo>)> {
    // a method changes `self` if it writes to it or calls on it a method that does
    let mut mutating: HashSet<(&str, &str)> = HashSet::new();
    let mut takes_mut: HashMap<&str, HashSet<usize>> = HashMap::new();
    for f in source.functions.iter().chain(source.structs.iter().flat_map(|s| &s.methods)) {
        let places = f.params.iter().enumerate().filter(|(_, p)| p.ty.as_ref().is_some_and(|t| t.0.starts_with("&mut "))).map(|(i, _)| i);
        takes_mut.entry(&f.name).or_default().extend(places);
    }
    loop {
        let mut more = Vec::new();
        for st in &source.structs {
            let writes = Writes { structs: &source.structs, this: &st.name, mutating: &mutating, takes_mut: &takes_mut };
            let found = st.methods.iter().filter(|m| !mutating.contains(&(&st.name, &m.name)) && writes.any(&m.body));
            more.extend(found.map(|m| (st.name.as_str(), m.name.as_str())));
        }
        if more.is_empty() {
            break;
        }
        mutating.extend(more);
    }
    let mut prog = source.clone();
    let mut infos = Vec::new();
    for (i, st) in source.structs.iter().enumerate() {
        let mut fields: Vec<(String, Type, Option<Expr>)> = Vec::new();
        for f in &st.fields {
            if fields.iter().any(|x| x.0 == f.name) {
                return fail(format!("duplicate field '{}'", f.name), f.span);
            }
            let ty = match (&f.ty, &f.default) {
                (Some(t), _) => annotation(t, names)?,
                (None, Some(d)) => match &d.kind {
                    ExprKind::Int(_) => Type::Int,
                    ExprKind::Neg(a) if matches!(a.kind, ExprKind::Int(_)) => Type::Int,
                    ExprKind::Neg(a) if matches!(a.kind, ExprKind::Float(_)) => Type::Float,
                    ExprKind::Float(_) => Type::Float,
                    ExprKind::Bool(_) => Type::Bool,
                    ExprKind::Duration(_) => Type::Duration,
                    ExprKind::Str(_) | ExprKind::Template(_) => Type::String,
                    ExprKind::New(n, _) => named_type(n, names).unwrap_or(Type::Unknown),
                    _ => Type::Any,
                },
                (None, None) => Type::Any,
            };
            if let (Some(needs), false) = (&f.needs, matches!(ty, Type::Struct(..))) {
                let d = f.default.as_ref().map_or(f.span, |d| d.span);
                return fail(format!("the value of field '{}' has to be 'new Name()', which gives it its type: '{}' is an interface", f.name, needs.0), d);
            }
            match ty {
                Type::Task(_) => return Err(no_place("a field cannot be the handle of a task".into(), f.span)),
                Type::Str | Type::Ref(..) | Type::Unknown => {
                    return fail(format!("a field cannot be {}: use an owned type", ty.name()), f.span)
                }
                // only structs already declared: no recursion, no infinite size
                Type::Struct(j, n) if j as usize >= i => {
                    return fail(format!("'{n}' must be declared before '{}' to be a field of it", st.name), f.span)
                }
                Type::Struct(..) if f.default.is_none() => {
                    return fail(format!("field '{}' needs a default value, e.g. = new {}()", f.name, ty.name()), f.span)
                }
                Type::Array(..) if f.default.is_none() => {
                    return fail(format!("the array field '{}' needs a default value", f.name), f.span)
                }
                // no zero value: an empty channel would be shared by nothing, and U+0000 is not a valid char
                Type::Chan(t) if f.default.is_none() => {
                    // the type as it is written (`String`, not the `str` of a key); a struct may be imported
                    // under another name, which is not known here, so then there is no example
                    if has_struct(*t) {
                        return fail(format!("field '{}' needs a default value: a new channel of its type, '= chan<...>()'", f.name), f.span);
                    }
                    let written = f.ty.as_ref().map_or_else(|| format!("chan<{}>", t.name()), |w| w.0.clone());
                    return fail(format!("field '{}' needs a default value, e.g. = {written}()", f.name), f.span)
                }
                Type::Char if f.default.is_none() => {
                    return fail(format!("field '{}' needs a default value, e.g. = 'a'", f.name), f.span)
                }
                _ => {}
            }
            fields.push((f.name.clone(), ty, f.default.clone()));
        }
        let mut add = |f: &Function, mutable: bool| {
            if st.shared.is_some() {
                prog.functions.push(shared::method(st, f));
                return prog.functions.len() - 1;
            }
            let mut f = f.clone();
            f.name = format!("{}.{}", st.name, f.name);
            let this = format!("&{}{}", if mutable { "mut " } else { "" }, st.name);
            f.params.insert(0, Param { name: "self".into(), ty: Some((this, f.span)), needs: None, default: None, rest: false, span: f.span });
            prog.functions.push(f);
            prog.functions.len() - 1
        };
        let ctor = st.ctor.as_ref().map(|f| add(f, true));
        let mut table = HashMap::new();
        for m in &st.methods {
            let mutable = mutating.contains(&(st.name.as_str(), m.name.as_str()));
            if fields.iter().any(|x| x.0 == m.name) || table.insert(m.name.clone(), (add(m, mutable), mutable)).is_some() {
                return fail(format!("'{}' is already declared in '{}'", m.name, st.name), m.span);
            }
        }
        infos.push(StructInfo { name: names[i].name, fields, ctor, methods: table });
    }
    Ok((prog, infos))
}

/// The methods of `bytes` that change it.
fn changes_bytes(name: &str) -> bool {
    matches!(name, "push" | "append" | "clear" | "fill") || name.starts_with("write_")
}

fn rooted_at_self(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Var(n) => n == "self",
        ExprKind::Field(o, _) | ExprKind::Index(o, _) => rooted_at_self(o),
        _ => false,
    }
}

/// Does a method write to `self`? Before the types are known: those of the fields are enough, and where
/// they are not, any method with the same name counts.
struct Writes<'a> {
    structs: &'a [Struct],
    this: &'a str,
    /// Struct and method, of the ones found so far.
    mutating: &'a HashSet<(&'a str, &'a str)>,
    /// The parameters that are `&mut`, by the name of the function: passing `self` to them changes it.
    takes_mut: &'a HashMap<&'a str, HashSet<usize>>,
}

impl Writes<'_> {
    /// The type of `self.a.b[i]`, as it is written.
    fn type_of(&self, e: &Expr) -> Option<&str> {
        match &e.kind {
            ExprKind::Var(n) if n == "self" => Some(self.this),
            ExprKind::Field(o, name) => {
                let st = self.type_of(o)?;
                let field = self.structs.iter().find(|s| s.name == st)?.fields.iter().find(|f| f.name == *name)?;
                let ty: &str = match (&field.ty, field.default.as_ref().map(|d| &d.kind)) {
                    (Some((t, _)), _) => t,
                    (None, Some(ExprKind::New(n, _))) => n,
                    (None, Some(ExprKind::Str(_) | ExprKind::Template(_))) => "String",
                    (None, Some(ExprKind::Call(f, _))) if f == "bytes" => "bytes",
                    _ => return None,
                };
                Some(ty.trim_end_matches('?'))
            }
            ExprKind::Index(o, _) => {
                let t = self.type_of(o)?;
                let element = if let Some(inner) = t.strip_prefix("list<") {
                    inner.strip_suffix('>')?
                } else if let Some(inner) = t.strip_prefix("map<") {
                    // a key has no commas
                    inner.strip_suffix('>')?.split_once(',')?.1.trim_start()
                } else {
                    t.strip_prefix('[')?.rsplit_once(';')?.0
                };
                Some(element.trim_end_matches('?'))
            }
            _ => None,
        }
    }

    fn method(&self, object: &Expr, name: &str) -> bool {
        match self.type_of(object) {
            Some(t) if self.structs.iter().any(|s| s.name == t) => self.mutating.contains(&(t, name)),
            Some("bytes") => changes_bytes(super::stdlib::method(name)),
            Some(_) => matches!(name, "push" | "pop" | "remove"),
            None => matches!(name, "push" | "pop" | "remove") || self.mutating.iter().any(|m| m.1 == name),
        }
    }

    fn args(&self, name: &str, args: &[Expr]) -> bool {
        let taken = self.takes_mut.get(name);
        args.iter().enumerate().any(|(i, a)| (taken.is_some_and(|t| t.contains(&i)) && rooted_at_self(a)) || self.expr(a))
    }

    fn expr(&self, e: &Expr) -> bool {
        let all = |v: &[Expr]| v.iter().any(|a| self.expr(a));
        match &e.kind {
            ExprKind::MethodCall(o, name, args) => (rooted_at_self(o) && self.method(o, name)) || self.expr(o) || self.args(name, args),
            ExprKind::Ref(true, a) => rooted_at_self(a),
            ExprKind::Block(body) => self.any(body),
            ExprKind::Look(a) | ExprKind::Try(a) | ExprKind::Fg(a) | ExprKind::Work(a) | ExprKind::Ref(false, a) | ExprKind::Neg(a) | ExprKind::Not(a) | ExprKind::Flip(a) | ExprKind::Deref(a) | ExprKind::Field(a, _) | ExprKind::Is(a, _) => self.expr(a),
            ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => self.expr(a) || self.expr(b),
            ExprKind::Ternary(a, b, c) => self.expr(a) || self.expr(b) || self.expr(c),
            ExprKind::Call(name, v) => self.args(name, v),
            ExprKind::Template(v) | ExprKind::New(_, v) | ExprKind::List(v) => all(v),
            ExprKind::CallValue(f, v) => self.expr(f) || all(v),
            ExprKind::Map(v) => v.iter().any(|(k, a)| self.expr(k) || self.expr(a)),
            _ => false,
        }
    }

    fn any(&self, stmts: &[Stmt]) -> bool {
        let any = |s: &[Stmt]| self.any(s);
        let e = |x: &Expr| self.expr(x);
        stmts.iter().any(|s| match &s.kind {
            StmtKind::AssignField { object, value, .. } => rooted_at_self(object) || e(value),
            StmtKind::AssignIndex { object, index, value, .. } => rooted_at_self(object) || e(index) || e(value),
            StmtKind::ForIn { list, body, .. } => e(list) || any(body),
            StmtKind::Let { init, .. } => e(init),
            StmtKind::Fn(f) => any(&f.body),
            StmtKind::Assign { value, .. } => e(value),
            StmtKind::AssignThrough { target, value, .. } => e(target) || e(value),
            StmtKind::Expr(x) | StmtKind::Give(x) => e(x),
            StmtKind::If { cond, then, els } => e(cond) || any(then) || any(els),
            StmtKind::While { cond, body } => e(cond) || any(body),
            StmtKind::Loop { body } | StmtKind::Block(body) | StmtKind::Unsafe(body) | StmtKind::Defer { body, .. } => any(body),
            StmtKind::For { start, end, body, .. } => e(start) || e(end) || any(body),
            StmtKind::Return(v) => v.as_ref().is_some_and(e),
            StmtKind::ReturnPair(a, b) => e(a) || e(b),
            StmtKind::LetPair { init, .. } => e(init),
            StmtKind::Spawn(x) => e(x),
            StmtKind::Send { channel, value } => e(channel) || e(value),
            StmtKind::Select { cases, default } => {
                cases.iter().any(|c| any(&c.body)) || default.as_ref().is_some_and(|b| any(b))
            }
            StmtKind::Break | StmtKind::Continue => false,
        })

    }
}

fn names_in_expr(e: &Expr, bound: &HashSet<String>, out: &mut HashSet<String>) {
    use names_in_expr as expr;
    match &e.kind {
        ExprKind::Var(n) => {
            if !bound.contains(n) {
                out.insert(n.clone());
            }
        }
        ExprKind::Call(n, v) => {
            // the variable may be a function
            if !bound.contains(n) {
                out.insert(n.clone());
            }
            v.iter().for_each(|e| expr(e, bound, out))
        }
        ExprKind::Lambda(f) => {
            names_of(f, bound, out)
        }
        ExprKind::Template(v) | ExprKind::New(_, v) | ExprKind::List(v) => {
            v.iter().for_each(|e| expr(e, bound, out))
        }
        ExprKind::Map(v) => v.iter().for_each(|(k, a)| {
            expr(k, bound, out);
            expr(a, bound, out);
        }),
        ExprKind::Index(a, b) => {
            expr(a, bound, out);
            expr(b, bound, out);
        }
        ExprKind::Field(a, _) => expr(a, bound, out),
        ExprKind::MethodCall(o, _, v) | ExprKind::CallValue(o, v) => {
            expr(o, bound, out);
            v.iter().for_each(|e| expr(e, bound, out));
        }
        ExprKind::Recv(a)
        | ExprKind::Fg(a)
        | ExprKind::Work(a)
        | ExprKind::Try(a)
        | ExprKind::Neg(a)
        | ExprKind::Not(a)
        | ExprKind::Flip(a)
        | ExprKind::Look(a)
        | ExprKind::Ref(_, a)
        | ExprKind::Is(a, _)
        | ExprKind::Deref(a) => expr(a, bound, out),
        ExprKind::Block(body) => names_in(body, bound.clone(), out),
        ExprKind::MakeChan(_, capacity) => capacity.iter().for_each(|a| expr(a, bound, out)),
        ExprKind::Binary(_, a, b) => {
            expr(a, bound, out);
            expr(b, bound, out);
        }
        ExprKind::Ternary(a, b, c) => {
            expr(a, bound, out);
            expr(b, bound, out);
            expr(c, bound, out);
        }
        _ => {}
    }
}

/// The names that a function uses, of those that are not in `bound` nor its own.
pub fn names_of(f: &Function, bound: &HashSet<String>, out: &mut HashSet<String>) {
    let mut bound = bound.clone();
    for p in &f.params {
        p.default.iter().for_each(|e| names_in_expr(e, &bound, out));
        bound.insert(p.name.clone());
    }
    names_in(&f.body, bound, out);
}

/// Names that a function uses without declaring them (`bound` are those declared so far):
/// only these refer to top-level variables, which become globals.
pub fn names_in(stmts: &[Stmt], mut bound: HashSet<String>, out: &mut HashSet<String>) {
    use names_in_expr as expr;
    bound.extend(inner_functions(stmts).map(|f| f.name.clone()));
    for s in stmts {
        match &s.kind {
            StmtKind::Fn(f) => names_of(f, &bound, out),
            StmtKind::Let { name, init, .. } => {
                expr(init, &bound, out);
                bound.insert(name.clone());
            }
            StmtKind::Assign { name, value, .. } => {
                if !bound.contains(name) {
                    out.insert(name.clone());
                }
                expr(value, &bound, out);
            }
            StmtKind::AssignIndex { object, index, value, .. } => {
                expr(object, &bound, out);
                expr(index, &bound, out);
                expr(value, &bound, out);
            }
            StmtKind::ForIn { index, var, list, body } => {
                expr(list, &bound, out);
                let mut inner = bound.clone();
                inner.insert(var.clone());
                inner.extend(index.clone());
                names_in(body, inner, out);
            }
            StmtKind::AssignField { object, value, .. } => {
                expr(object, &bound, out);
                expr(value, &bound, out);
            }
            StmtKind::AssignThrough { target, value, .. } => {
                expr(target, &bound, out);
                expr(value, &bound, out);
            }
            StmtKind::Expr(e) | StmtKind::Give(e) => expr(e, &bound, out),
            StmtKind::If { cond, then, els } => {
                expr(cond, &bound, out);
                names_in(then, bound.clone(), out);
                names_in(els, bound.clone(), out);
            }
            StmtKind::While { cond, body } => {
                expr(cond, &bound, out);
                names_in(body, bound.clone(), out);
            }
            StmtKind::Loop { body } | StmtKind::Block(body) | StmtKind::Unsafe(body) | StmtKind::Defer { body, .. } => names_in(body, bound.clone(), out),
            StmtKind::For { var, start, end, body } => {
                expr(start, &bound, out);
                expr(end, &bound, out);
                let mut inner = bound.clone();
                inner.insert(var.clone());
                names_in(body, inner, out);
            }
            StmtKind::Return(Some(e)) => expr(e, &bound, out),
            StmtKind::Spawn(e) => expr(e, &bound, out),
            StmtKind::Send { channel, value } => {
                expr(channel, &bound, out);
                expr(value, &bound, out);
            }
            StmtKind::Select { cases, default } => {
                for case in cases {
                    let mut inner = bound.clone();
                    match &case.op {
                        SelectOp::Receive { var, error, channel } => {
                            expr(channel, &bound, out);
                            inner.extend(var.iter().chain(error).cloned());
                        }
                        SelectOp::Send { channel, value } => {
                            expr(channel, &bound, out);
                            expr(value, &bound, out);
                        }
                        SelectOp::Timeout(d) => expr(d, &bound, out),
                    }
                    names_in(&case.body, inner, out);
                }
                if let Some(b) = default {
                    names_in(b, bound.clone(), out);
                }
            }
            StmtKind::ReturnPair(a, b) => {
                expr(a, &bound, out);
                expr(b, &bound, out);
            }
            StmtKind::LetPair { value, error, init, .. } => {
                expr(init, &bound, out);
                bound.insert(value.clone());
                bound.insert(error.clone());
            }
            _ => {}
        }
    }
}

/// No path continues after these statements.
fn always_exits(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|s| match &s.kind {
        StmtKind::Return(_) | StmtKind::ReturnPair(..) | StmtKind::Break | StmtKind::Continue => true,
        StmtKind::If { then, els, .. } => always_exits(then) && always_exits(els),
        StmtKind::Block(b) | StmtKind::Unsafe(b) => always_exits(b),
        _ => false,
    })
}

fn has_return_pair(stmts: &[Stmt]) -> bool {
    any_stmt(stmts, &|k| matches!(k, StmtKind::ReturnPair(..)))
}

/// A statement of the body, also inside blocks, that satisfies `f` (not inside functions that are values).
fn any_stmt(stmts: &[Stmt], f: &dyn Fn(&StmtKind) -> bool) -> bool {
    stmts.iter().any(|s| {
        f(&s.kind)
            || match &s.kind {
                StmtKind::Select { cases, default } => {
                    cases.iter().any(|c| any_stmt(&c.body, f)) || default.as_ref().is_some_and(|b| any_stmt(b, f))
                }
                StmtKind::If { then, els, .. } => any_stmt(then, f) || any_stmt(els, f),
                StmtKind::While { body, .. }
                | StmtKind::Loop { body }
                | StmtKind::For { body, .. }
                | StmtKind::ForIn { body, .. }
                | StmtKind::Block(body)
                | StmtKind::Unsafe(body) => any_stmt(body, f),
                _ => false,
            }
    })
}

/// Error variables known to be `nil` when `cond` is true (or false).
fn known_nil<'e>(cond: &'e Expr, when: bool, out: &mut Vec<&'e str>) {
    let var = |e: &'e Expr| match &e.kind {
        ExprKind::Var(n) => Some(n.as_str()),
        _ => None,
    };
    match &cond.kind {
        ExprKind::Var(n) if !when => out.push(n),
        ExprKind::Not(a) => known_nil(a, !when, out),
        ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne), a, b) if (*op == BinOp::Eq) == when => match (&a.kind, &b.kind) {
            (ExprKind::Nil, _) => out.extend(var(b)),
            (_, ExprKind::Nil) => out.extend(var(a)),
            _ => {}
        },
        ExprKind::Binary(BinOp::And, a, b) if when => {
            known_nil(a, true, out);
            known_nil(b, true, out);
        }
        ExprKind::Binary(BinOp::Or, a, b) if !when => {
            known_nil(a, false, out);
            known_nil(b, false, out);
        }
        _ => {}
    }
}

/// `x ?? y` and `x == nil` take `x` as it was declared, also where it is known not to be `nil`. For `x.name ?? y` and
/// `x.name == nil` what is known of `x` is needed, to read what is inside.
fn reads_inside(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::Field(..) | ExprKind::Index(..) | ExprKind::MethodCall(..))
}

/// Variables known not to be `nil` when `cond` is true (or false).
fn known_some<'e>(cond: &'e Expr, when: bool, out: &mut Vec<&'e str>) {
    let var = |e: &'e Expr| match &e.kind {
        ExprKind::Var(n) => Some(n.as_str()),
        _ => None,
    };
    match &cond.kind {
        ExprKind::Var(n) if when => out.push(n),
        ExprKind::Not(a) => known_some(a, !when, out),
        ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne), a, b) if (*op == BinOp::Ne) == when => match (&a.kind, &b.kind) {
            (ExprKind::Nil, _) => out.extend(var(b)),
            (_, ExprKind::Nil) => out.extend(var(a)),
            _ => {}
        },
        ExprKind::Binary(BinOp::And, a, b) if when => {
            known_some(a, true, out);
            known_some(b, true, out);
        }
        ExprKind::Binary(BinOp::Or, a, b) if !when => {
            known_some(a, false, out);
            known_some(b, false, out);
        }
        _ => {}
    }
}

/// What is known about the variables where a loop starts.
struct Known {
    narrowed: Narrowed,
    unchecked: Vec<(usize, usize)>,
    exits: Vec<Narrowed>,
}

impl Known {
    fn of(fr: &mut Frame) -> Known {
        Known { narrowed: fr.narrowed.clone(), unchecked: fr.unchecked.clone(), exits: std::mem::take(&mut fr.exits) }
    }

    /// After the loop only what every way out guarantees holds: the body did not run, it reached its end,
    /// or it left with `break` or `continue`.
    fn join(self, fr: &mut Frame) {
        let exits = std::mem::replace(&mut fr.exits, self.exits);
        let end = std::mem::replace(&mut fr.narrowed, self.narrowed);
        fr.narrowed.meet(&end);
        exits.iter().for_each(|e| fr.narrowed.meet(e));
        fr.unchecked = self.unchecked;
    }
}

/// The expressions directly in this one.
fn parts(e: &Expr) -> Vec<&Expr> {
    use ExprKind::*;
    match &e.kind {
        Int(_) | Float(_) | Str(_) | Bool(_) | Var(_) | Nil | Duration(_) | Lambda(_) | Block(_) => Vec::new(),
        Template(v) | Call(_, v) | New(_, v) | List(v) => v.iter().collect(),
        Neg(a) | Not(a) | Flip(a) | Look(a) | Ref(_, a) | Deref(a) | Field(a, _) | Try(a) | Recv(a) | Fg(a) | Work(a) | Is(a, _) => vec![a],
        Binary(_, a, b) | Index(a, b) => vec![a, b],
        Ternary(a, b, c) => vec![a, b, c],
        MethodCall(a, _, v) | CallValue(a, v) => std::iter::once(&**a).chain(v).collect(),
        Map(v) => v.iter().flat_map(|(k, a)| [k, a]).collect(),
        MakeChan(_, n) => n.iter().map(|n| &**n).collect(),
    }
}

/// Names of variables that the blocks inside an expression assign to.
fn assigned_in(e: &Expr, out: &mut HashSet<String>) {
    if let ExprKind::Block(body) = &e.kind {
        assigned(body, out);
    }
    parts(e).into_iter().for_each(|a| assigned_in(a, out));
}

fn inner_functions(stmts: &[Stmt]) -> impl Iterator<Item = &Function> {
    stmts.iter().filter_map(|s| if let StmtKind::Fn(f) = &s.kind { Some(&**f) } else { None })
}

/// Names of variables that the block assigns to.
fn assigned(stmts: &[Stmt], out: &mut HashSet<String>) {
    use StmtKind::*;
    for s in stmts {
        let (exprs, bodies): (Vec<&super::ast::Expr>, Vec<&[Stmt]>) = match &s.kind {
            Assign { name, value, .. } => {
                out.insert(name.clone());
                (vec![value], Vec::new())
            }
            Break | Continue | Return(None) => continue,
            Fn(f) => (Vec::new(), vec![&f.body]),
            Let { init: e, .. } | LetPair { init: e, .. } | Expr(e) | Return(Some(e)) | Spawn(e) | Give(e) => (vec![e], Vec::new()),
            If { cond, then, els } => (vec![cond], vec![then, els]),
            While { cond, body } => (vec![cond], vec![body]),
            Loop { body } | Block(body) | Unsafe(body) | Defer { body, .. } => (Vec::new(), vec![body]),
            For { start, end, body, .. } => (vec![start, end], vec![body]),
            ForIn { list, body, .. } => (vec![list], vec![body]),
            AssignThrough { target: a, value: b, .. } | AssignField { object: a, value: b, .. } | ReturnPair(a, b) | Send { channel: a, value: b } => {
                (vec![a, b], Vec::new())
            }
            AssignIndex { object, index, value, .. } => (vec![object, index, value], Vec::new()),
            Select { cases, default } => {
                let exprs = cases.iter().flat_map(|c| match &c.op {
                    SelectOp::Receive { channel, .. } => vec![channel],
                    SelectOp::Send { channel, value } => vec![channel, value],
                    SelectOp::Timeout(d) => vec![d],
                });
                (exprs.collect(), cases.iter().map(|c| &c.body[..]).chain(default.as_deref()).collect())
            }
        };
        exprs.into_iter().for_each(|e| assigned_in(e, out));
        bodies.into_iter().for_each(|b| assigned(b, out));
    }
}

fn no_bytes(span: Span) -> TExpr {
    let none = TExpr { kind: TKind::Int(0), ty: Type::Int, span };
    TExpr { kind: TKind::Convert(Box::new(none)), ty: Type::Bytes, span }
}

/// New bytes with what is in a text or in a list of integers, or a copy of others.
fn to_bytes(v: TExpr) -> R<TExpr> {
    let span = v.span;
    match v.ty {
        Type::Bytes => Ok(if is_place(&v) { copy_of(v) } else { v }),
        Type::Str | Type::String | Type::Unknown => Ok(TExpr { kind: TKind::Convert(Box::new(v)), ty: Type::Bytes, span }),
        Type::Any => Ok(any::any_call("convert_bytes", vec![v], Type::Bytes, span)),
        Type::List(t) | Type::Array(t, _) if matches!(t, Type::Int | Type::Sized(IntKind::U8)) => {
            Ok(TExpr { kind: TKind::Convert(Box::new(v)), ty: Type::Bytes, span })
        }
        t => fail(format!("{} is not bytes: it can be bytes, text or a list of int", t.name()), span),
    }
}

/// What gives an `any` may also have failed: `json.parse(text)`, `handlers.save(x)`.
fn split(e: TExpr) -> TExpr {
    if e.ty != Type::Any {
        return e;
    }
    TExpr { span: e.span, kind: TKind::Split(Box::new(e)), ty: Type::Fallible(&Type::Any) }
}

/// The `any` of a `const` never changes, also through another variable.
fn frozen(place: Place, span: Span) -> TStmt {
    let load = TExpr { kind: TKind::Load(place), ty: Type::Any, span };
    TStmt::Expr(any::any_call("freeze", vec![load, any::number(matches!(place, Place::Global(_)).into(), span)], Type::Unit, span))
}

/// Value that accompanies an error.
fn zero(ty: Type, span: Span) -> TExpr {
    let expr = |kind| TExpr { kind, ty, span };
    match ty {
        Type::Float | Type::F32 => expr(TKind::Float(0.0)),
        Type::Bool => expr(TKind::Bool(false)),
        Type::Str => expr(TKind::Str(String::new())),
        Type::String => owned(TExpr { kind: TKind::Str(String::new()), ty: Type::Str, span }),
        Type::Error | Type::Optional(_) | Type::Any => expr(TKind::Nil),
        Type::Bytes => no_bytes(span),
        _ => expr(TKind::Int(0)),
    }
}

fn unknown_method<T>(what: &str, name: &str, span: Span) -> R<T> {
    fail(format!("{what} no method '{name}'"), span)
}

/// All paths end in `return` (or in a loop with no exit).
fn always_returns(stmts: &[Stmt]) -> bool {
    fn breaks(stmts: &[Stmt]) -> bool {
        stmts.iter().any(|s| match &s.kind {
            StmtKind::Break => true,
            StmtKind::If { then, els, .. } => breaks(then) || breaks(els),
            StmtKind::Block(b) | StmtKind::Unsafe(b) => breaks(b),
            StmtKind::Select { cases, default } => {
                cases.iter().any(|c| breaks(&c.body)) || default.as_ref().is_some_and(|b| breaks(b))
            }
            _ => false,
        })
    }
    stmts.iter().any(|s| match &s.kind {
        StmtKind::Return(_) | StmtKind::ReturnPair(..) => true,
        StmtKind::Select { cases, default } => {
            cases.iter().all(|c| always_returns(&c.body)) && default.as_ref().is_none_or(|b| always_returns(b))
        }
        StmtKind::If { then, els, .. } => always_returns(then) && always_returns(els),
        StmtKind::Block(b) | StmtKind::Unsafe(b) => always_returns(b),
        StmtKind::Loop { body } => !breaks(body),
        _ => false,
    })
}

/// Return type: also `(T, error)`.
fn return_type(t: &(String, Span), structs: &[TypeName]) -> R<Type> {
    let Some(inner) = t.0.strip_prefix('(').and_then(|r| r.strip_suffix(",error)")) else {
        return annotation(t, structs);
    };
    let value = annotation(&(inner.to_string(), t.1), structs)?;
    if matches!(value, Type::Ref(..) | Type::Error) {
        return fail(format!("a function cannot return ({}, error)", value.name()), t.1);
    }
    Ok(Type::Fallible(intern(value)))
}

fn annotation(t: &(String, Span), structs: &[TypeName]) -> R<Type> {
    match named_type(&t.0, structs) {
        Some(ty) => Ok(ty),
        None if union_problem(&t.0, structs).is_some() => fail(union_problem(&t.0, structs).unwrap(), t.1),
        None if structs.iter().any(|s| s.name == t.0 && s.shared == Some(true)) => {
            fail(format!("'{0}' needs the type of its value: {0}<int>", t.0), t.1)
        }
        // the parser reads `Name<T>`, for the shared types of the standard modules
        None if t.0.split_once('<').is_some_and(|(n, _)| n.contains(char::is_uppercase) && !structs.iter().any(|s| s.name == n && s.shared.is_some())) => {
            fail("generic types are not supported yet", t.1)
        }
        None if t.0.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == "task") => {
            Err(no_place(format!("'{}' cannot have the handle of a task", t.0), t.1))
        }
        None => fail(
            format!("unknown or unsupported type '{}' (int, i8..i64, u8..u64, float, float32, char, bool, str, String, &T, &mut T, *T, *mut T)", t.0),
            t.1,
        ),
    }
}

fn no_place(message: String, span: Span) -> Diagnostic {
    Diagnostic::new(message, span).with_note("a handle can only be a variable, a parameter, a result or an argument of 'fg'")
}

/// Constant that adopts the type of the context: literals and signs on literals.
fn is_literal(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Nil => true,
        ExprKind::Str(s) => s.chars().count() == 1,
        ExprKind::Neg(a) => matches!(a.kind, ExprKind::Int(_) | ExprKind::Float(_)),
        _ => false,
    }
}

fn int_literal(v: i128, ty: Type, span: Span) -> R<TExpr> {
    let (lo, hi) = match ty {
        Type::Sized(k) => k.range(),
        _ => (i64::MIN as i128, i64::MAX as i128),
    };
    if v < lo || v > hi {
        return fail(format!("{v} does not fit in {} ({lo}..{hi})", ty.name()), span);
    }
    // `u64` holds the same 64 bits
    Ok(TExpr { kind: TKind::Int(v as i64), ty, span })
}

fn is_unknown(t: Type) -> bool {
    matches!(t, Type::Unknown | Type::Fallible(Type::Unknown))
}

/// The member of a union that a literal is: `5` is the `int`, or the only integer.
fn literal_member(e: &Expr, want: Type, members: &[Type]) -> R<Option<Type>> {
    let only = |f: &dyn Fn(Type) -> bool| {
        let found: Vec<Type> = members.iter().copied().filter(|t| f(*t)).collect();
        if found.len() == 1 { Some(found[0]) } else { None }
    };
    let number = |e: &Expr| match &e.kind {
        ExprKind::Int(v) => Some(v.to_string()),
        ExprKind::Neg(a) => match a.kind {
            ExprKind::Int(v) => Some(format!("-{v}")),
            _ => None,
        },
        _ => None,
    };
    Ok(match &e.kind {
        _ if number(e).is_some() => {
            let ints: Vec<Type> = members.iter().copied().filter(|t| t.is_int()).collect();
            match ints.len() {
                _ if members.contains(&Type::Int) => Some(Type::Int),
                0 => None,
                1 => Some(ints[0]),
                _ => {
                    let v = number(e).unwrap();
                    let names: Vec<String> = ints.iter().map(|t| t.name()).collect();
                    let ways: Vec<String> = names.iter().map(|n| format!("{n}({v})")).collect();
                    return fail(format!("{v} can be any of {} here: write {}", names.join(", "), ways.join(" or ")), e.span);
                }
            }
        }
        ExprKind::Float(_) | ExprKind::Neg(_) if members.contains(&Type::Float) => Some(Type::Float),
        ExprKind::Float(_) | ExprKind::Neg(_) if members.contains(&Type::F32) => Some(Type::F32),
        ExprKind::Str(_) if members.contains(&Type::String) => Some(Type::String),
        ExprKind::Str(s) if members.contains(&Type::Char) && s.chars().count() == 1 => Some(Type::Char),
        ExprKind::List(_) => only(&|t| matches!(t, Type::List(_) | Type::Array(..) | Type::Bytes)),
        ExprKind::Map(_) => only(&|t| matches!(t, Type::Map(..))),
        ExprKind::Lambda(_) => only(&|t| matches!(t, Type::Fn(_))),
        ExprKind::MakeChan(None, _) => only(&|t| matches!(t, Type::Chan(_))),
        ExprKind::Nil => return fail(format!("{0} cannot be nil: write {0}|nil", want.name()), e.span),
        _ => None,
    })
}

/// Requires `e` to have type `want`. There are no implicit conversions.
/// Can a place of this type, written in the program, receive `nil`?
fn takes_nil(t: Type) -> bool {
    match t {
        Type::Any | Type::Optional(_) | Type::Ptr(..) | Type::Error | Type::Unknown => true,
        Type::Ref(_, t) | Type::Fallible(t) => takes_nil(*t),
        _ => false,
    }
}

fn coerce(e: TExpr, want: Type, span: Span) -> R<TExpr> {
    if e.ty == want || e.ty == Type::Unknown || want == Type::Unknown {
        return Ok(e);
    }
    if want == Type::Any {
        return any::into_any(e, span);
    }
    if want == Type::Ref(false, &Type::Any) {
        let v = any::into_any(e, span)?;
        return Ok(TExpr { kind: TKind::TempRef(Box::new(v)), ty: want, span });
    }
    if e.ty == Type::Any {
        return any::from_any(e, want, span);
    }
    if let Some(adapted) = any::adapted(&e, want, span) {
        return adapted;
    }
    if want == Type::Str && e.ty == Type::String {
        return Ok(borrow(e));
    }
    if let (Type::Task(a), Type::Task(b)) = (e.ty, want) {
        // the result of a function that is still being inferred
        if is_unknown(*a) || is_unknown(*b) {
            return Ok(e);
        }
    }
    if let Type::Optional(inner) = want {
        if e.ty == *inner || (*inner == Type::String && e.ty == Type::Str) {
            let e = if e.ty == Type::Str { owned(e) } else { e };
            return Ok(TExpr { kind: TKind::Some(Box::new(e)), ty: want, span });
        }
    }
    // a smaller union is the same value; a member goes into a cell
    if fits(e.ty, want) {
        let mut e = e;
        e.ty = want;
        return Ok(e);
    }
    if let Some(members) = want.members() {
        let member = |t: Type| members.contains(&if t == Type::Str { Type::String } else { t });
        let wrap = |e: TExpr| {
            let e = if e.ty == Type::Str { owned(e) } else { e };
            TExpr { kind: TKind::Wrap(Box::new(e)), ty: want.inner(), span }
        };
        let some = |e: TExpr| if matches!(want, Type::Optional(_)) { TExpr { kind: TKind::Some(Box::new(e)), ty: want, span } } else { e };
        if member(e.ty) {
            return Ok(some(wrap(e)));
        }
        if fits(e.ty, want.inner()) {
            let mut e = e;
            e.ty = want.inner();
            return Ok(some(e));
        }
        if let (Type::Optional(_), Type::Optional(t)) = (want, e.ty) {
            if member(*t) {
                return Ok(TExpr { kind: TKind::Wrap(Box::new(e)), ty: want, span });
            }
        }
    }
    // `&mut` works where `&` is expected; a reference works where a pointer is expected
    let weaken = match (e.ty, want) {
        (Type::Ref(m, a), Type::Ref(w, b) | Type::Ptr(w, b)) => a == b && (m || !w),
        (Type::Ptr(m, a), Type::Ptr(w, b)) => a == b && (m || !w),
        _ => false,
    };
    if weaken {
        let mut e = e;
        e.ty = want;
        return Ok(e);
    }
    let mut d = Diagnostic::new(format!("type mismatch: expected {}, got {}", want.name(), e.ty.name()), span);
    if (e.ty.is_number() || e.ty == Type::Char) && (want.is_number() || want == Type::Char) {
        d = d.with_note(format!("there are no implicit number conversions: use {}(...)", want.name()));
    }
    if matches!(e.ty, Type::Optional(t) if *t == want || (t.is_text() && want.is_text())) {
        d = d.with_note("it may be nil: check it with 'if x != nil' or give a value with '??'");
    }
    if want == Type::String && e.ty == Type::Str {
        d = d.with_note("a 'str' is a view; make an owned copy with String(...)");
    }
    if let (Type::Ref(_, Type::Any), Type::Ref(_, t)) = (e.ty, want) {
        d = d.with_note(format!("write the type where the variable is declared, 'let x: {} = ...', or give the parameter the type any", texts(*t)));
    }
    if let Some(members) = e.ty.members() {
        let to = if want == Type::Str { Type::String } else { want.inner() };
        let some = members.iter().find(|m| **m == to || to.members().is_some_and(|w| w.contains(m)));
        if let Some(m) = some {
            d = d.with_note(format!("it may be another member: test it with 'if x is {}'", member_name(*m)));
        }
    }
    if let (Some(from), Some(to)) = (e.ty.element(), want.element()) {
        if to.members().is_some() && from.members().is_none() {
            d = d.with_note(format!("a {} is not a {}: its elements would have to be converted", e.ty.name(), want.name()));
        }
    }
    Err(d)
}

/// A value of another type for a list or map: how to have one that holds any.
fn holds(e: Diagnostic, whole: Type) -> Diagnostic {
    if e.note.is_some() || !e.message.starts_with("type mismatch") {
        return e;
    }
    e.with_note(format!("this is a {}; to hold values of any type, declare it with the type any", texts(whole)))
}

/// Is a value of `from` already one of `to`, without changing a bit? A smaller union is, also inside a list
/// or map that has one owner or is only read; never through `&mut`, which could put another member there.
pub fn fits(from: Type, to: Type) -> bool {
    match (from, to) {
        _ if from == to => true,
        (Type::Union(a), Type::Union(b)) => a.iter().all(|m| b.contains(m)),
        (Type::Optional(a), Type::Optional(b)) => matches!(*b, Type::Union(_)) && fits(*a, *b),
        (Type::List(a), Type::List(b)) => fits(*a, *b),
        (Type::Array(a, n), Type::Array(b, m)) => n == m && fits(*a, *b),
        (Type::Map(k, a), Type::Map(j, b)) => k == j && fits(*a, *b),
        (Type::Ref(_, a), Type::Ref(false, b)) => fits(*a, *b),
        _ => false,
    }
}

/// The type that tests narrow: a reference to a union, as the element of `for x in l`, is read as the union.
fn narrowable(t: Type) -> Type {
    match t {
        Type::Ref(_, to) if to.members().is_some() => *to,
        t => t,
    }
}

/// The name that `typeof` gives a member of a union.
pub fn case_name(t: Type) -> String {
    if t == Type::String { "str".to_string() } else { super::modules::demangle(&t.name()) }
}

/// The members of the type of a value that may be tested with `is`, and whether it may be `nil`.
fn cases(t: Type) -> (Vec<Type>, bool) {
    match t {
        Type::Union(m) => (m.to_vec(), false),
        Type::Optional(inner) => match *inner {
            Type::Union(m) => (m.to_vec(), true),
            t => (vec![t], true),
        },
        t => (vec![t], false),
    }
}

/// What `is` tests: members, and `nil`.
fn tested(t: &(String, Span), structs: &[TypeName]) -> R<(Vec<Type>, bool)> {
    if t.0 == "nil" {
        return Ok((Vec::new(), true));
    }
    let ty = annotation(t, structs)?;
    let ty = if ty == Type::Str { Type::String } else { ty };
    Ok(cases(ty))
}

/// View of a text: a `String` variable is now read as `str`; a temporary
/// stays `String`, so that whoever consumes it frees it.
fn borrow(mut e: TExpr) -> TExpr {
    if is_place(&e) {
        e.ty = Type::Str;
    }
    e
}

/// The value belongs to something else (variable or reference target), it is not temporary.
pub fn is_place(e: &TExpr) -> bool {
    match &e.kind {
        TKind::Some(inner) => !e.ty.is_boxed_optional() && is_place(inner),
        k => matches!(k, TKind::Load(_) | TKind::Deref(_) | TKind::Field(..) | TKind::Index(..) | TKind::KeyAt(..)),
    }
}

/// What keeps a value of this type: a view of a text becomes a text.
fn text_owner(t: Type) -> Type {
    if t == Type::Str { Type::String } else { t }
}

/// Structs, functions and references are not printed, nor what has them.
fn printable(t: Type) -> bool {
    match t {
        Type::Ref(..) | Type::Ptr(..) | Type::Struct(..) | Type::Chan(_) | Type::Task(_) | Type::Fn(_) => false,
        Type::Map(_, v) => printable(*v),
        Type::Optional(t) => printable(*t),
        Type::Union(members) => members.iter().all(|t| printable(*t)),
        t => t.element().map_or(true, printable),
    }
}

/// Owned copy of a text.
fn owned(e: TExpr) -> TExpr {
    let span = e.span;
    TExpr { kind: TKind::Convert(Box::new(e)), ty: Type::String, span }
}

/// A value of its own, with everything inside it; a temporary already is.
fn copy_of(e: TExpr) -> TExpr {
    let (ty, span) = (e.ty, e.span);
    match ty {
        Type::Str => owned(e),
        _ if !is_place(&e) || !ty.is_owned() => e,
        Type::String => owned(e),
        _ => TExpr { kind: TKind::Copy(Box::new(e)), ty, span },
    }
}

/// The text as a value of its own, also that of each side of `c ? a : b`.
fn kept_text(v: TExpr) -> TExpr {
    if !v.ty.is_text() {
        return v;
    }
    let span = v.span;
    match v.kind {
        TKind::Ternary(c, a, b) => {
            let sides = (Box::new(kept_text(*a)), Box::new(kept_text(*b)));
            TExpr { kind: TKind::Ternary(c, sides.0, sides.1), ty: Type::String, span }
        }
        _ if v.ty == Type::Str || is_place(&v) => owned(v),
        _ => v,
    }
}

/// How `for x in l` gives an element: text and what has an owner are only looked at.
fn viewed(elem: Type) -> Type {
    match elem {
        Type::String => Type::Str,
        t if t.is_boxed_optional() || t.is_shared() || !t.is_owned() => t,
        t => Type::Ref(false, intern(t)),
    }
}

/// The methods of a list that take a function.
const WITH_FUNCTION: &[&str] = &["map", "filter", "find", "find_index", "any", "all", "each", "reduce", "sort"];

/// The object belongs to a global variable (used by functions).
pub fn global_root(e: &TExpr) -> bool {
    match &e.kind {
        TKind::Load(Place::Global(_)) => true,
        TKind::Field(o, _) | TKind::Index(o, _) => global_root(o),
        _ => false,
    }
}

/// A struct anywhere in the type.
fn has_struct(t: Type) -> bool {
    match t {
        Type::Struct(..) => true,
        Type::List(t) | Type::Array(t, _) | Type::Optional(t) | Type::Chan(t) | Type::Ref(_, t) | Type::Ptr(_, t) => has_struct(*t),
        Type::Map(k, v) => has_struct(*k) || has_struct(*v),
        Type::Union(members) => members.iter().any(|t| has_struct(*t)),
        Type::Fn(f) => f.params.iter().any(|p| has_struct(*p)) || has_struct(f.ret),
        _ => false,
    }
}

/// A value that is an error, or may be one: it is not ignored.
fn carries_error(t: Type) -> bool {
    matches!(t, Type::Error | Type::Optional(Type::Error))
}

/// The refusal of `?` on a pair in a function without an annotation that returns no pair, by what its
/// returns give: a value (so a pair is meant), only errors and `nil` (so `: error` is), or nothing known.
fn try_hint(returns: &[(Type, Span)], short: bool) -> String {
    let start = "'?' needs a function that returns (T, error) or error";
    // `return` alone gives `Unit`, and `return nil` an unknown `T?`: neither is a value
    let value = returns.iter().map(|r| r.0).find(|t| !matches!(t, Type::Error | Type::Optional(Type::Unknown) | Type::Unknown | Type::Unit));
    let unknown = returns.iter().any(|r| r.0 == Type::Unknown);
    let bare = returns.iter().any(|r| r.0 == Type::Unit);
    match value {
        Some(v) if short => format!("{start}: this one returns {}; write it as 'fn(...) {{ return value, nil }}'", v.name()),
        Some(v) => format!("{start}: this one returns {}, so return it with the error, 'return value, nil'", v.name()),
        // a `=>` function has no annotation
        None if short => format!("{start}: write it as 'fn(...): error {{ return ... }}'"),
        None if !unknown && bare => {
            format!("{start}: this one returns nothing, so annotate it ': error', and write 'return nil' for each 'return' and at its end")
        }
        None if !unknown && !returns.is_empty() => format!("{start}: this one returns only error or nil, so annotate it ': error'"),
        None => format!("{start}: annotate it ': error' to pass the error up, or make it return a pair with 'return value, nil'"),
    }
}

/// Why an error received in `name` is not checked by the statements after it, if it is not:
/// it is never read, or it is replaced before it is read.
fn unchecked_error(name: &str, rest: &[Stmt]) -> Option<String> {
    let mentions = |s: &Stmt| {
        let mut used = HashSet::new();
        names_in(std::slice::from_ref(s), HashSet::new(), &mut used);
        used.contains(name)
    };
    match rest.iter().find(|s| mentions(s)) {
        None => Some(format!("the error '{name}' is never used: check it, or write '_' to discard it")),
        Some(Stmt { kind: StmtKind::Assign { name: n, op: None, value }, .. }) if n == name && {
            let mut used = HashSet::new();
            names_in_expr(value, &HashSet::new(), &mut used);
            !used.contains(name)
        } =>
        {
            Some(format!("the error '{name}' is replaced before it is checked: check it first, or write '_' to discard it"))
        }
        Some(_) => None,
    }
}

fn channel_of(c: TExpr, span: Span) -> R<(TExpr, Type)> {
    match c.ty {
        Type::Chan(t) if !matches!(t, Type::Named(..)) => Ok((c, *t)),
        Type::Any => Ok((any::from_any(c, Type::Chan(&Type::Any), span)?, Type::Any)),
        t => fail(format!("expected a channel, got {}", t.name()), span),
    }
}

/// An error is not ignored: the pair can only be received with `v, err` or `?`.
fn not_fallible(t: &TExpr) -> R<()> {
    if matches!(t.ty, Type::Fallible(_)) {
        if matches!(t.kind, TKind::Recv(_)) {
            return fail("this task can fail: receive it with 'const v, err = <-t' or propagate with '(<-t)?'", t.span);
        }
        return fail("this call can fail: receive it with 'const v, err = ...' or propagate with '?'", t.span);
    }
    Ok(())
}

/// The value with an owner of its own, without moving the variable where it is if that can be avoided.
fn own_value(v: TExpr) -> TExpr {
    match v.ty {
        Type::String => kept_text(v),
        t if t.is_owned() && !t.is_compound() && is_place(&v) => TExpr { ty: t, span: v.span, kind: TKind::CloneOpt(Box::new(v)) },
        _ => v,
    }
}

/// Variables of the scopes from `from` on, which cease to exist on leaving them.
fn scoped(fr: &Frame, from: usize) -> Vec<Place> {
    let mut v: Vec<Place> = fr.scopes[from..].iter().flat_map(|s| s.values()).map(|v| v.place).collect();
    v.sort_by_key(|p| match *p {
        Place::Local(i) => (0, i),
        Place::Global(i) => (1, i),
    });
    v
}

/// The type of a parameter that the call does not give: the function gives it its value.
const ABSENT: Type = Type::Unit;

/// The arguments for `params`, with `None` where the parameter has its own value.
fn complete(name: &str, params: &[Param], args: &[Expr], span: Span) -> R<Vec<Option<Expr>>> {
    let rest = params.last().is_some_and(|p| p.rest);
    let least = params.iter().take_while(|p| p.default.is_none() && !p.rest).count();
    if args.len() < least || (args.len() > params.len() && !rest) {
        let takes = match (rest, least == params.len()) {
            (true, _) => format!("at least {least}"),
            (false, true) => least.to_string(),
            (false, false) => format!("{least} to {}", params.len()),
        };
        return fail(format!("'{name}' takes {takes} argument(s), got {}", args.len()), span);
    }
    let given = |(i, p): (usize, &Param)| match args.get(i) {
        Some(a) if p.rest => Some(Expr { kind: ExprKind::List(args[i..].to_vec()), span: a.span }),
        a => a.cloned(),
    };
    Ok(params.iter().enumerate().map(given).collect())
}

impl<'a> Checker<'a> {
    fn run(&mut self) -> R<TFunction> {
        let prog = self.prog;
        let mut fr = Frame { scopes: vec![HashMap::new()], base: 1, ..Frame::default() };
        for (st, info) in prog.structs.iter().zip(&self.structs) {
            for (f, (_, ty, _)) in st.fields.iter().zip(&info.fields) {
                if let Some(needs) = &f.needs {
                    self.satisfies(*ty, needs, f.default.as_ref().map_or(f.span, |d| d.span))?;
                }
            }
        }
        let mut body = self.stmts(&mut fr, &prog.main)?;
        body.splice(0..0, std::mem::take(&mut fr.prologue));
        body.push(TStmt::Drop { places: scoped(&fr, 0), end: true });
        // functions with all parameters annotated are checked even without calls
        for (i, f) in prog.functions.iter().enumerate() {
            if f.params.iter().all(|p| p.ty.is_some()) {
                let types = f.params.iter().map(|p| annotation(p.ty.as_ref().unwrap(), &self.names)).collect::<R<Vec<_>>>()?;
                self.instantiate(i, types.clone(), f.span)?;
                // and the values of its parameters
                if f.params.iter().any(|p| p.default.is_some()) {
                    let types = f.params.iter().zip(types).map(|(p, t)| if p.default.is_some() { ABSENT } else { t }).collect();
                    self.instantiate(i, types, f.span)?;
                }
            }
        }
        for (function, name, span) in &prog.for_c {
            let i = prog.functions.iter().position(|f| f.name == *function).expect("declared with it");
            let mut types = Vec::new();
            for p in &prog.functions[i].params {
                let t = p.ty.as_ref().expect("parser: extern parameters are typed");
                let ty = annotation(t, &self.names)?;
                if !in_c(ty) {
                    return fail(format!("C cannot give {} to a function: use numbers, bool, char or pointers", ty.name()), t.1);
                }
                types.push(ty);
            }
            let (id, ret) = self.instantiate(i, types, *span)?;
            if ret != Type::Unit && !in_c(ret) && !matches!(ret, Type::Unknown | Type::Fallible(Type::Unknown)) {
                return fail(format!("C cannot take {} from a function: use a number, bool, char or a pointer", ret.name()), *span);
            }
            self.for_c.push((name.clone(), id));
        }
        let (locals, boxed) = (fr.locals, fr.boxed);
        Ok(TFunction { name: "main".into(), params: Vec::new(), ret: Type::Unit, locals, boxed, body })
    }

    /// After an error, those of the other functions, for who asked for them. Each function is checked as if the first
    /// one was right, and what depends on that is left out.
    fn others(&mut self, first: &Diagnostic) {
        let prog = self.prog;
        let declared = |s: &Stmt| match &s.kind {
            StmtKind::Let { name, .. } => self.shared.contains(name) && !self.global_names.contains_key(name),
            StmtKind::LetPair { value, error, .. } => [value, error].iter().any(|n| self.shared.contains(*n) && !self.global_names.contains_key(*n)),
            _ => false,
        };
        // the top level stopped before a variable that functions use
        if prog.main.iter().any(declared) {
            return;
        }
        let known = (self.promoted.len(), self.changed.len());
        let mut found: Vec<Diagnostic> = Vec::new();
        for (i, f) in prog.functions.iter().enumerate() {
            if found.len() == super::ERRORS {
                break;
            }
            let types = f.params.iter().map(|p| p.ty.as_ref().and_then(|t| annotation(t, &self.names).ok())).collect::<Option<Vec<_>>>();
            let Some(types) = types else { continue };
            self.inside.clear();
            let Err(e) = self.instantiate(i, types, f.span) else { continue };
            if (self.promoted.len(), self.changed.len()) != known {
                return; // it could be right in the next attempt
            }
            if e.span != first.span && found.iter().all(|d| d.span != e.span) {
                found.push(e);
                self.seen.more.replace(found.clone());
            }
        }
    }

    /// A value of the type `ty` is where the interface in `needs` is.
    fn satisfies(&self, ty: Type, needs: &(String, Span), span: Span) -> R<()> {
        // what an `any` has is only known when the program runs
        let unknown = |t: Type| matches!(t, Type::Unknown | Type::Any);
        let ty = if let Type::Fallible(t) = ty { *t } else { ty };
        if unknown(ty.inner_ref()) {
            return Ok(());
        }
        let (around, wanted) = interface_in(&needs.0, &self.prog.interfaces).expect("checked when it was declared");
        if around == "&mut" && !matches!(ty, Type::Ref(true, _)) {
            return fail(format!("type mismatch: expected {}, got {}", needs.0, ty.name()), span);
        }
        let ty = match (around, ty.inner_ref()) {
            ("list", t) => match t.element() {
                Some(e) if unknown(e) => return Ok(()),
                Some(e) => e,
                None => return fail(format!("type mismatch: expected {}, got {}", needs.0, ty.name()), span),
            },
            (_, t) => t,
        };
        let needs = &self.prog.interfaces[wanted].name;
        let Type::Struct(id, name) = ty else {
            return fail(format!("{} does not satisfy '{needs}', which is an interface", ty.name()), span);
        };
        let (fields, methods) = self.requirements(wanted)?;
        let st = &self.structs[id as usize];
        let lacks = |what: String| fail(format!("'{name}' does not satisfy '{needs}': {what}"), span);
        for f in fields {
            let Some((_, has, _)) = st.fields.iter().find(|g| g.0 == f.name) else {
                return lacks(format!("it has no field '{}'", f.name));
            };
            match &f.ty {
                Some(t) if names_interface(t, &self.prog.interfaces) => self.satisfies(*has, t, span)?,
                Some(t) if text_owner(annotation(t, &self.names)?) != *has => {
                    return lacks(format!("its field '{}' is {}, and not {}", f.name, has.name(), t.0));
                }
                _ => {}
            }
        }
        for m in methods {
            let Some(&(has, _)) = st.methods.get(&m.name) else {
                return lacks(format!("it has no method '{}'", m.name));
            };
            let has = &self.prog.functions[has];
            // the first parameter is `self`
            let (params, rest) = (&has.params[1..], has.params.iter().any(|p| p.rest));
            let wanted = m.params.iter().filter(|p| !p.rest).count();
            let least = params.iter().filter(|p| p.default.is_none() && !p.rest).count();
            if wanted < least || (wanted > params.len() && !rest) {
                return lacks(format!("its method '{}' cannot take {wanted} argument(s)", m.name));
            }
            let typed = |t: &Option<(String, Span)>| match t {
                Some(t) if !names_interface(t, &self.prog.interfaces) => return_type(t, &self.names).map(Some),
                _ => Ok(None),
            };
            let pairs = params.iter().zip(&m.params).filter(|(a, b)| !a.rest && !b.rest);
            for (a, b) in pairs {
                if let (Some(a), Some(b)) = (typed(&a.ty)?, typed(&b.ty)?) {
                    if a != b {
                        return lacks(format!("in its method '{}' a parameter is {}, and not {}", m.name, a.name(), b.name()));
                    }
                }
            }
            if let (Some(a), Some(b)) = (typed(&has.ret)?, typed(&m.ret)?) {
                if text_owner(a) != text_owner(b) {
                    return lacks(format!("its method '{}' returns {}, and not {}", m.name, a.name(), b.name()));
                }
            } else if let (None, None, Some(b)) = (&has.ret, &has.needs, &m.ret) {
                if !has.short && !any_stmt(&has.body, &|k| matches!(k, StmtKind::Return(Some(_)) | StmtKind::ReturnPair(..))) {
                    return lacks(format!("its method '{}' returns nothing, and not {}", m.name, b.0));
                }
            }
        }
        Ok(())
    }

    /// `s.side`, where `s` is a `Shape`: only what the interface has.
    fn in_contract(&self, fr: &Frame, object: &Expr, member: &str, span: Span) -> R<()> {
        let ExprKind::Var(name) = &object.kind else { return Ok(()) };
        let Some(Var { place: Place::Local(l), .. }) = fr.scopes.iter().rev().find_map(|s| s.get(name)) else { return Ok(()) };
        let Some(&i) = fr.contracts.get(l) else { return Ok(()) };
        // an `any`, or the methods of a list
        if !matches!(fr.locals[*l].1.inner_ref(), Type::Struct(..)) {
            return Ok(());
        }
        let (fields, methods) = self.requirements(i)?;
        if fields.iter().any(|f| f.name == member) || methods.iter().any(|m| m.name == member) || member == "clone" {
            return Ok(());
        }
        fail(format!("'{}' has no '{member}': it is an interface, and only what it has can be used here", self.prog.interfaces[i].name), span)
    }

    /// The fields and methods that an interface needs, with those of the interfaces that it embeds.
    fn requirements(&self, i: usize) -> R<(Vec<&FieldDecl>, Vec<&Function>)> {
        let own = &self.prog.interfaces[i];
        let (mut fields, mut methods): (Vec<_>, Vec<_>) = (own.fields.iter().collect(), own.methods.iter().collect());
        for (name, span) in &own.embeds {
            let Some(other) = self.prog.interfaces[..i].iter().position(|o| o.name == *name) else {
                return fail(format!("'embed' needs an interface declared before this one, not '{name}'"), *span);
            };
            let (more, others) = self.requirements(other)?;
            let has = |n: &str| own.fields.iter().any(|f| f.name == n) || own.methods.iter().any(|m| m.name == n);
            fields.extend(more.into_iter().filter(|f| !has(&f.name)));
            methods.extend(others.into_iter().filter(|m| !has(&m.name)));
        }
        Ok((fields, methods))
    }

    fn instantiate(&mut self, idx: usize, args: Vec<Type>, span: Span) -> R<(usize, Type)> {
        let (depth, key) = (self.depth, (idx, args.clone()));
        let made = self.new_instance(idx, args, span);
        if made.is_err() {
            // the parameters may have other types in the next attempt
            self.depth = depth;
            if let Some(id) = self.instances.remove(&key) {
                // nothing calls it
                self.functions[id].params.clear();
            }
        }
        made
    }

    fn new_instance(&mut self, idx: usize, args: Vec<Type>, span: Span) -> R<(usize, Type)> {
        let key = (idx, args);
        if let Some(&i) = self.instances.get(&key) {
            return Ok((i, self.functions[i].ret));
        }
        // only the types of the parameters can make instances without an end
        let inside = self.inside.entry(idx).or_default();
        *inside += 1;
        if *inside > 100 || self.functions.len() > 2000 + self.prog.functions.len() + self.lambdas.len() {
            return fail("too many function instances: annotate the parameter types", span);
        }
        self.depth += 1;
        if self.depth > 1000 {
            return fail("more than 1000 functions call each other in a row", span);
        }
        let lambda = self.lambdas.get(&idx).cloned();
        let within = self.within.get(&idx).cloned();
        let f = match (&lambda, &within) {
            (Some(l), _) => &l.function,
            (_, Some(w)) => &*w.function,
            _ => &self.prog.functions[idx],
        };
        let kept = lambda.as_ref().map_or(0, |l| l.kept);
        let declared = match &f.ret {
            Some(t) => Some(return_type(t, &self.names)?),
            None => lambda.as_ref().and_then(|l| l.ret),
        };
        if let Some(Type::Ref(..)) = declared {
            return Err(Diagnostic::new("references cannot be returned", f.ret.as_ref().map_or(f.span, |r| r.1))
                .with_note("return the value itself (without '&'), which is moved or copied, or a .clone() of it"));
        }
        let fallible = matches!(declared, Some(Type::Fallible(_))) || (declared.is_none() && has_return_pair(&f.body));
        let unknown = if fallible { Type::Fallible(intern(Type::Unknown)) } else { Type::Unknown };
        let initial = declared.or_else(|| self.hints.get(&key).copied()).unwrap_or(unknown);
        let id = self.functions.len();
        self.instances.insert(key.clone(), id);
        self.functions.push(TFunction {
            name: f.name.clone(),
            params: key.1.iter().copied().filter(|t| *t != ABSENT).collect(),
            ret: initial,
            locals: Vec::new(),
            boxed: HashSet::new(),
            body: Vec::new(),
        });

        let mut fr = Frame {
            scopes: vec![HashMap::new()],
            in_function: true,
            short: f.short,
            kept,
            declared_ret: match declared {
                Some(Type::Fallible(t)) => Some(*t),
                t => t,
            },
            fallible,
            id: idx,
            inner: lambda.as_ref().map(|l| &l.inner).or(within.as_ref().map(|w| &w.inner)).cloned().unwrap_or_default(),
            ..Frame::default()
        };
        if let Some(w) = &within {
            // what is around it is in a scope of its own: its parameters may hide it
            fr.scopes.push(HashMap::new());
            (fr.base, fr.around) = (1, w.vars.len());
        }
        for (k, (p, ty)) in f.params.iter().zip(&key.1).enumerate().filter(|(_, (_, ty))| **ty != ABSENT) {
            let place = Place::Local(fr.locals.len());
            fr.locals.push((p.name.clone(), *ty));
            if let Some((_, v)) = within.as_ref().and_then(|w| w.vars.get(k)) {
                // the address of the variable itself, and not a reference that was in it
                let outer = matches!(ty, Type::Ref(..)) && (v.outer || !matches!(v.ty, Type::Ref(..)));
                let ty = if outer { ty.inner_ref() } else { *ty };
                fr.scopes[0].insert(p.name.clone(), Var { place, ty, outer, ..*v });
                continue;
            }
            self.note(&p.name, p.span, *ty);
            if let (Some(needs), Place::Local(l)) = (&p.needs, place) {
                self.satisfies(*ty, needs, span)?;
                fr.contracts.extend(interface_in(&needs.0, &self.prog.interfaces).map(|(_, i)| (l, i)));
            }
            // what it keeps is a copy: to change it would do nothing outside
            fr.scopes.last_mut().unwrap().insert(p.name.clone(), Var { place, ty: *ty, mutable: k >= kept, decl: None, outer: false, constant: false });
        }
        let mut body = Vec::new();
        for (p, _) in f.params.iter().zip(&key.1).filter(|(_, ty)| **ty == ABSENT) {
            let init = p.default.clone().unwrap_or(Expr { kind: ExprKind::List(Vec::new()), span: p.span });
            self.stmt(&mut fr, &Stmt { kind: StmtKind::Let { name: p.name.clone(), mutable: true, ty: p.ty.clone(), init }, span: p.span }, &mut body)?;
        }
        body.extend(self.stmts(&mut fr, &f.body)?);
        self.uncalled(&mut fr)?;
        if !always_exits(&f.body) {
            self.leave(&mut fr, &mut body)?;
        }
        body.splice(0..0, std::mem::take(&mut fr.prologue));
        body.push(TStmt::Drop { places: scoped(&fr, 0), end: true });
        if let Some(at) = fr.pair_try {
            return fail(try_hint(&fr.returns, f.short), at);
        }

        let mut ret = fr.declared_ret;
        if ret.is_none() {
            for &(t, at) in &fr.returns {
                ret = Some(match (ret, t) {
                    (None, t) => t,
                    (Some(a), b) if a == b => a,
                    (Some(a), b) if a.is_text() && b.is_text() => Type::String,
                    (Some(a), Type::Unknown) => a,
                    // what is known only when the program runs, and something else
                    (Some(Type::Any), b) | (Some(b), Type::Any) if any::convertible(b) || b == Type::Optional(&Type::Unknown) => Type::Any,
                    (Some(Type::Unknown), b) => b,
                    // an error already can be nil: `return error(...)` and `return nil` give `error`
                    (Some(Type::Error), Type::Optional(Type::Unknown)) | (Some(Type::Optional(Type::Unknown)), Type::Error) => Type::Error,
                    (Some(Type::Optional(Type::Unknown)), b @ Type::Optional(_)) => b,
                    (Some(a @ Type::Optional(_)), Type::Optional(Type::Unknown)) => a,
                    (Some(Type::Optional(Type::Unknown)), b) => Type::Optional(intern(b)),
                    (Some(a), Type::Optional(Type::Unknown)) => Type::Optional(intern(a)),
                    (Some(a @ Type::Optional(t)), b) if *t == b || (*t == Type::String && b == Type::Str) => a,
                    (Some(a), b @ Type::Optional(t)) if *t == a || (*t == Type::String && a == Type::Str) => b,
                    (Some(a), b) => {
                        // `check()?` (or `return error(...)`) and `return 5`: a value with its error is a pair
                        let hint = if a == Type::Error || b == Type::Error {
                            ": to return a value and an error, return pairs, 'return value, nil' and 'return nil, err'"
                        } else {
                            ""
                        };
                        return fail(format!("'{}' returns both {} and {}{hint}", f.name, a.name(), b.name()), at);
                    }
                });
            }
        }
        if ret == Some(Type::Optional(&Type::Unknown)) {
            return fail(format!("cannot infer what '{}' returns besides nil: annotate it", f.name), f.span);
        }
        if let Some(Type::Optional(t)) = ret {
            if *t == Type::Str {
                ret = Some(Type::Optional(&Type::String));
            }
        }
        let value = ret.unwrap_or(Type::Unit);
        if let Type::Ref(..) = value {
            return fail("references cannot be returned", f.span);
        }
        // as the annotation `(error, error)` is refused
        if fallible && value == Type::Error {
            let fix = "return the error alone (': error', with 'return error(...)' and 'return nil'), or, for two errors, a struct with two error fields";
            // a parameter without a type: it is these arguments that make the value an error
            if f.params.iter().any(|p| p.ty.is_none()) && span != f.span {
                return fail(format!("with these arguments, '{}' would return (error, error): {fix}", f.name), span);
            }
            return fail(format!("a function cannot return (error, error): {fix}"), f.span);
        }
        if let Some(needs) = &f.needs {
            self.satisfies(value, needs, needs.1)?;
        }
        if value.keeps_task() {
            return Err(no_place(format!("'{}' returns {}, which cannot have the handle of a task", f.name, value.name()), f.span));
        }
        let ret = if fallible { Type::Fallible(intern(value)) } else { value };
        if ret != Type::Unit && !always_returns(&f.body) {
            let who = if f.name == "fn" { "this function".to_string() } else { format!("'{}'", f.name) };
            // `fn f() { check()? }`: passing an error up with `?` makes it a function that returns `error`
            let hint = if ret == Type::Error { ": it returns error, so it must end with 'return nil'" } else { "" };
            return fail(format!("{who} does not return a value on every path{hint}"), f.span);
        }
        convert_returns(&mut body, value, f.span)?;
        let t = &mut self.functions[id];
        t.ret = ret;
        t.locals = fr.locals;
        t.boxed = fr.boxed;
        t.body = body;
        self.depth -= 1;
        *self.inside.entry(key.0).or_default() -= 1;
        Ok((id, ret))
    }

    fn stmts(&mut self, fr: &mut Frame, stmts: &[Stmt]) -> R<Vec<TStmt>> {
        let mut out = Vec::new();
        let depth = fr.scopes.len() - 1;
        if depth != fr.base {
            fr.inner.retain(|i| i.depth < depth);
        }
        for f in inner_functions(stmts) {
            if fr.scopes[depth].contains_key(&f.name) || is_builtin(&f.name) || fr.inner.iter().any(|i| i.depth == depth && i.function.name == f.name) {
                return fail(format!("'{}' is already declared in this scope", f.name), f.span);
            }
            for (i, p) in f.params.iter().enumerate() {
                if f.params[..i].iter().any(|q| q.name == p.name) {
                    return fail(format!("duplicate parameter '{}'", p.name), p.span);
                }
            }
            let mut f = f.clone();
            open_types(&mut f, &self.prog.interfaces)?;
            fr.inner.push(Inner { function: Rc::new(f), depth });
        }
        for (i, s) in stmts.iter().enumerate() {
            let loose = fr.loose.len();
            self.stmt(fr, s, &mut out)?;
            if fr.gives.is_empty() {
                fr.loose.truncate(loose);
            }
            // receiving an error and never looking at it is the same as ignoring it
            let received = match &s.kind {
                StmtKind::LetPair { error, .. } => Some(error),
                // `const e = check()`: a call that returns only an error
                StmtKind::Let { name, init, .. }
                    if matches!(init.kind, ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::CallValue(..) | ExprKind::Recv(_))
                        && fr.scopes.last().and_then(|sc| sc.get(name)).is_some_and(|v| carries_error(v.ty)) =>
                {
                    Some(name)
                }
                _ => None,
            };
            // a global that functions use may be read there; a local with the same name is checked
            let global = |e: &str| fr.scopes.last().and_then(|sc| sc.get(e)).is_some_and(|v| matches!(v.place, Place::Global(_)));
            // an error made here and exported, `export const NotFound = error("not found")`, is for the
            // importers to check; an exported pair, or an exported result of a call that may fail, is
            // checked like a local
            let made = matches!(&s.kind, StmtKind::Let { init, .. } if matches!(&init.kind, ExprKind::Call(n, _) if n == "error"));
            let exported = |e: &str| made && self.prog.exported_vars.contains(e);
            if let Some(error) = received.filter(|e| *e != "_" && !global(e) && !exported(e)) {
                if let Some(why) = unchecked_error(error, &stmts[i + 1..]) {
                    return fail(why, s.span);
                }
            }
            // and so is a task that can fail
            if let StmtKind::Let { name, .. } = &s.kind {
                if fr.scopes.last().and_then(|s| s.get(name)).is_some_and(|v| v.ty.is_fallible_task()) {
                    let mut used = HashSet::new();
                    names_in(&stmts[i + 1..], HashSet::new(), &mut used);
                    if !used.contains(name) {
                        let message = format!("the task '{name}' can fail and is never received");
                        return Err(Diagnostic::new(message, s.span).with_note(format!("receive it with 'const v, err = <-{name}', or write 'const _ = fg ...' to discard it")));
                    }
                }
            }
        }
        Ok(out)
    }

    fn block(&mut self, fr: &mut Frame, stmts: &[Stmt]) -> R<Vec<TStmt>> {
        fr.scopes.push(HashMap::new());
        let r = self.stmts(fr, stmts).and_then(|mut body| {
            self.uncalled(fr)?;
            // the end of `main`; the other functions do this where their body ends
            if fr.scopes.len() - 1 == fr.base && !always_exits(stmts) {
                self.leave(fr, &mut body)?;
            }
            let places = scoped(fr, fr.scopes.len() - 1);
            if !places.is_empty() {
                body.push(TStmt::Drop { places, end: true });
            }
            Ok(body)
        });
        fr.scopes.pop();
        let depth = fr.scopes.len();
        fr.inner.retain(|i| i.depth < depth);
        r
    }

    /// The function with this name inside the ones being checked, if no variable that is nearer has it.
    fn inner(&self, fr: &Frame, name: &str) -> Option<Inner> {
        for depth in (0..fr.scopes.len()).rev() {
            if fr.scopes[depth].contains_key(name) {
                return None;
            }
            if let Some(i) = fr.inner.iter().find(|i| i.depth == depth && i.function.name == name) {
                return Some(i.clone());
            }
        }
        None
    }

    fn function(&self, idx: usize) -> &Function {
        match (self.lambdas.get(&idx), self.within.get(&idx)) {
            (Some(l), _) => &l.function,
            (_, Some(w)) => &w.function,
            _ => &self.prog.functions[idx],
        }
    }

    /// The variables that a function, and those that it calls, use from around them, and those functions.
    fn around(&self, fr: &Frame, root: Inner) -> R<(Vec<(String, Var)>, Vec<Inner>)> {
        let mut vars = std::collections::BTreeMap::<String, Var>::new();
        let mut inner: Vec<Inner> = Vec::new();
        let span = root.function.span;
        let two = |name: &str| {
            Err(Diagnostic::new(format!("this function, and those that it calls, use two different '{name}'"), span)
                .with_note("give one of them another name"))
        };
        let mut pending = vec![root];
        let mut seen = HashSet::new();
        while let Some(i) = pending.pop() {
            if !seen.insert(i.function.span.start) {
                continue;
            }
            let mut used = HashSet::new();
            names_of(&i.function, &HashSet::new(), &mut used);
            for name in used {
                for depth in (0..=i.depth).rev() {
                    if let Some(v) = fr.scopes[depth].get(&name) {
                        if let Place::Local(_) = v.place {
                            if inner.iter().any(|i| i.function.name == name) || vars.insert(name.clone(), *v).is_some_and(|o| o.place != v.place) {
                                return two(&name);
                            }
                        }
                        break;
                    }
                    if let Some(f) = fr.inner.iter().find(|i| i.depth == depth && i.function.name == name) {
                        if vars.contains_key(&name) || inner.iter().any(|i| i.function.name == name && i.function.span != f.function.span) {
                            return two(&name);
                        }
                        inner.push(Inner { depth: 0, ..f.clone() });
                        pending.push(f.clone());
                        break;
                    }
                }
            }
        }
        inner.dedup_by_key(|i| i.function.span.start);
        Ok((vars.into_iter().collect(), inner))
    }

    /// The function changes this variable: if it is of what is around it, whoever calls it has to know.
    fn change(&mut self, fr: &Frame, v: &Var) {
        if let Place::Local(l) = v.place {
            if l < fr.around {
                self.changed.insert((fr.id, l));
            }
        }
    }

    /// A call to a function inside this one: the addresses of the variables that it uses go before the arguments.
    fn call_inner(&mut self, fr: &mut Frame, f: Inner, args: &[Expr], span: Span) -> R<TExpr> {
        let (vars, inner) = self.around(fr, f.clone())?;
        let idx = INNER + f.function.span.start;
        match self.within.get(&idx) {
            Some(w) if !w.vars.iter().map(|v| &v.0).eq(vars.iter().map(|v| &v.0)) => {
                return fail(format!("'{}' is called before the declaration of a variable that it uses", f.function.name), span);
            }
            Some(_) => {}
            None => {
                let mut function = (*f.function).clone();
                let param = |(name, _): &(String, Var)| Param { name: name.clone(), ty: None, needs: None, default: None, rest: false, span };
                function.params.splice(0..0, vars.iter().map(param));
                self.within.insert(idx, Within { function: Rc::new(function), vars: vars.clone(), inner });
            }
        }
        let mut lent = Vec::new();
        for (k, (name, v)) in vars.iter().enumerate() {
            let Place::Local(l) = v.place else { unreachable!("only local variables") };
            if let Some(&(_, e)) = fr.unchecked.iter().find(|(value, _)| *value == l) {
                return fail(format!("'{name}' is only valid after checking '{}'", fr.locals[e].0), span);
            }
            if let Type::Task(_) = v.ty.inner_ref() {
                return Err(no_place(format!("a function inside another one cannot use '{name}', the handle of a task: give it as an argument"), span));
            }
            let changes = self.changed.contains(&(idx, k));
            if changes {
                if !v.mutable && !matches!(v.ty, Type::Ref(true, _)) {
                    return fail(format!("'{}' changes '{name}', which cannot change here: it is a constant, or the copy that a function keeps", f.function.name), span);
                }
                self.change(fr, v);
                fr.narrowed.remove(&l);
                fr.loose.push(l);
            }
            let held = fr.locals[l].1;
            let load = |ty| TExpr { kind: TKind::Load(v.place), ty, span };
            lent.push(match held {
                Type::Ref(_, t) if v.outer => load(Type::Ref(changes, t)),
                Type::Ref(..) => load(held),
                Type::Str if changes => {
                    let Some(decl) = v.decl else {
                        return fail(format!("'{name}' is a view of a text, and '{}' changes it: declare it as String", f.function.name), span);
                    };
                    if !self.promoted.contains(&decl) {
                        self.promoted.push(decl);
                    }
                    load(Type::Str)
                }
                Type::String if !changes => load(Type::Str),
                ty if changes || ty.is_owned() && !ty.is_shared() => {
                    fr.boxed.insert(l);
                    TExpr { kind: TKind::AddrOf(v.place), ty: Type::Ref(changes, intern(ty)), span }
                }
                ty => load(ty),
            });
        }
        self.user_call(fr, idx, lent, args, span)
    }

    /// What nothing called is also checked, if it says the types of its parameters.
    fn uncalled(&mut self, fr: &mut Frame) -> R<()> {
        let depth = fr.scopes.len() - 1;
        let here: Vec<Inner> = fr.inner.iter().filter(|i| i.depth == depth).cloned().collect();
        for i in here {
            let f = &i.function;
            if self.within.contains_key(&(INNER + f.span.start)) || f.params.iter().any(|p| p.ty.is_none()) {
                continue;
            }
            let (narrowed, loose) = (fr.narrowed.clone(), fr.loose.len());
            let types = f.params.iter().map(|p| annotation(p.ty.as_ref().unwrap(), &self.names)).collect::<R<Vec<_>>>()?;
            self.checking = Some(types);
            let made = self.call_inner(fr, i.clone(), &[], f.span);
            self.checking = None;
            made?;
            fr.narrowed = narrowed;
            fr.loose.truncate(loose);
        }
        Ok(())
    }

    /// `defer`: the arguments are evaluated now, and the call is made in each way out of the function.
    fn defer(&mut self, fr: &mut Frame, body: &[Stmt], call: bool, span: Span, out: &mut Vec<TStmt>) -> R<()> {
        if fr.leaving {
            return fail("'defer' cannot be inside another 'defer'", span);
        }
        if !fr.loops.is_empty() {
            let d = Diagnostic::new("'defer' is not for each turn of a loop: it runs when the function ends", span);
            return Err(d.with_note("put the body of the loop in a function, which has its own 'defer'"));
        }
        let (mut body, mut held) = (body.to_vec(), Vec::new());
        if let (true, StmtKind::Expr(e)) = (call, &mut body[0].kind) {
            self.hold_arguments(fr, e, &mut held, out)?;
        }
        let mut passed = None;
        if fr.scopes.len() - 1 > fr.base {
            let mut used = HashSet::new();
            names_in(&body, HashSet::new(), &mut used);
            if let Some(name) = used.iter().find(|n| fr.scopes[fr.base + 1..].iter().any(|s| s.contains_key(*n))) {
                return fail(format!("'{name}' ends with this block, before the function: declare it outside the block"), span);
            }
            let flag = fr.locals.len();
            fr.locals.push(("$passed".into(), Type::Bool));
            let set = |b| TStmt::Store(Place::Local(flag), TExpr { kind: TKind::Bool(b), ty: Type::Bool, span });
            fr.prologue.push(set(false));
            // what the call keeps has a value from the start, as the compiler wants of every variable
            fr.prologue.extend(held.iter().map(|(_, v)| {
                let none = TExpr { kind: TKind::Nil, ty: Type::Optional(intern(v.ty)), span };
                TStmt::Store(v.place, if v.ty.is_owned() { none } else { zero(v.ty, span) })
            }));
            out.push(set(true));
            passed = Some(flag);
        }
        fr.defers.push(Deferred { body, held, passed });
        Ok(())
    }

    /// The object and the arguments of a deferred call: what is copied has the value of now.
    fn hold_arguments(&mut self, fr: &mut Frame, e: &mut Expr, held: &mut Vec<(String, Var)>, out: &mut Vec<TStmt>) -> R<()> {
        match &mut e.kind {
            ExprKind::Call(_, args) => args.iter_mut().try_for_each(|a| self.hold(fr, a, held, out)),
            ExprKind::MethodCall(o, _, args) | ExprKind::CallValue(o, args) => {
                self.hold(fr, o, held, out)?;
                args.iter_mut().try_for_each(|a| self.hold(fr, a, held, out))
            }
            _ => Ok(()),
        }
    }

    fn hold(&mut self, fr: &mut Frame, e: &mut Expr, held: &mut Vec<(String, Var)>, out: &mut Vec<TStmt>) -> R<()> {
        let mut used = HashSet::new();
        names_in_expr(e, &HashSet::new(), &mut used);
        let function = |n: &String| !fr.scopes.iter().any(|s| s.contains_key(n)) && !self.global_names.contains_key(n);
        if used.is_empty() || matches!(e.kind, ExprKind::Lambda(_) | ExprKind::Ref(..)) || matches!(&e.kind, ExprKind::Var(n) if function(n)) {
            return Ok(());
        }
        let v = self.value(fr, e)?;
        // a struct or a list stays where it is: the call sees it as it is then
        if matches!(v.ty, Type::Ref(..)) || (v.ty.is_compound() && is_place(&v)) {
            return Ok(());
        }
        let v = if v.ty == Type::Str { owned(v) } else { own_value(v) };
        let (ty, place) = (v.ty, Place::Local(fr.locals.len()));
        let name = format!("defer@{}", e.span.start);
        fr.locals.push((name.clone(), ty));
        out.push(TStmt::Store(place, v));
        held.push((name.clone(), Var { place, ty, mutable: false, decl: None, outer: false, constant: false }));
        e.kind = ExprKind::Var(name);
        Ok(())
    }

    /// What was deferred up to this point, the last one first.
    fn leave(&mut self, fr: &mut Frame, out: &mut Vec<TStmt>) -> R<()> {
        if fr.defers.is_empty() {
            return Ok(());
        }
        let defers = std::mem::take(&mut fr.defers);
        let inside = fr.scopes.split_off(fr.base + 1);
        let loops = std::mem::take(&mut fr.loops);
        let known = (fr.narrowed.clone(), fr.unchecked.clone());
        fr.leaving = true;
        for d in defers.iter().rev() {
            let before = fr.narrowed.clone();
            fr.scopes.push(d.held.iter().cloned().collect());
            let mut body = self.stmts(fr, &d.body)?;
            body.push(TStmt::Drop { places: scoped(fr, fr.scopes.len() - 1), end: true });
            fr.scopes.pop();
            match d.passed {
                Some(flag) => {
                    // it may not run
                    fr.narrowed.meet(&before);
                    let flag = TExpr { kind: TKind::Load(Place::Local(flag)), ty: Type::Bool, span: Span::default() };
                    out.push(TStmt::If(flag, body, Vec::new()));
                }
                None => out.extend(body),
            }
        }
        fr.leaving = false;
        (fr.narrowed, fr.unchecked) = known;
        fr.scopes.extend(inside);
        (fr.defers, fr.loops) = (defers, loops);
        Ok(())
    }

    /// The result of the function, evaluated before what was deferred.
    fn result(&mut self, fr: &mut Frame, v: Option<TExpr>, out: &mut Vec<TStmt>) -> Option<TExpr> {
        let v = v?;
        if fr.defers.is_empty() || matches!(v.kind, TKind::Nil | TKind::Int(_) | TKind::Bool(_) | TKind::Str(_)) {
            return Some(v);
        }
        let (ty, span, place) = (v.ty, v.span, Place::Local(fr.locals.len()));
        fr.locals.push(("$result".into(), ty));
        out.push(TStmt::Store(place, v));
        Some(TExpr { kind: TKind::Load(place), ty, span })
    }

    fn declare(&mut self, fr: &mut Frame, name: &str, ty: Type, mutable: bool, span: Span) -> R<Place> {
        let top = !fr.in_function && fr.scopes.len() == 1;
        let function = fr.inner.iter().any(|i| i.depth == fr.scopes.len() - 1 && i.function.name == name);
        if function || fr.scopes.last().unwrap().contains_key(name) || (top && self.prog.functions.iter().any(|f| f.name == name))
        {
            return fail(format!("'{name}' is already declared in this scope"), span);
        }
        let constant = ty == Type::String && !mutable && self.prog.constants.contains(name);
        let place = if top && (constant || self.shared.contains(name)) {
            if let Type::Task(_) = ty {
                return Err(no_place(format!("the task '{name}' cannot be a variable that functions use"), span));
            }
            self.globals.push(ty);
            let place = Place::Global(self.globals.len() - 1);
            if constant {
                self.constants.insert(self.globals.len() - 1);
            }
            if !mutable {
                self.fixed.insert(self.globals.len() - 1);
            }
            self.global_names.insert(name.to_string(), Var { place, ty, mutable, decl: None, outer: false, constant: !mutable });
            place
        } else {
            fr.locals.push((name.to_string(), ty));
            Place::Local(fr.locals.len() - 1)
        };
        fr.scopes.last_mut().unwrap().insert(name.to_string(), Var { place, ty, mutable, decl: None, outer: false, constant: !mutable });
        self.note(name, span, ty);
        Ok(place)
    }

    /// The variable with this name, if there is one.
    fn variable(&self, fr: &Frame, name: &str) -> Option<Var> {
        let local = fr.scopes.iter().rev().find_map(|s| s.get(name)).copied();
        local.or_else(|| fr.in_function.then(|| self.global_names.get(name).copied()).flatten())
    }

    /// The function of the program with this name, if no variable has it.
    fn named_function(&self, fr: &Frame, name: &str) -> Option<usize> {
        if self.variable(fr, name).is_some() {
            return None;
        }
        self.prog.functions.iter().position(|f| f.name == name)
    }

    /// The types of the parameters of a function that is a value: its own, or those of the place.
    fn value_params(&self, params: &[Param], want: Option<&FnType>, span: Span) -> R<Vec<Type>> {
        if let Some(w) = want {
            let least = params.iter().filter(|p| p.default.is_none() && !p.rest).count();
            if w.params.len() > params.len() || w.params.len() < least {
                return fail(format!("this function takes {} argument(s), but its place wants {}", params.len(), w.params.len()), span);
            }
        }
        params.iter().enumerate().map(|(i, p)| match (&p.ty, want) {
            (_, Some(w)) if i >= w.params.len() => Ok(ABSENT),
            (Some(t), _) if names_interface(t, &self.prog.interfaces) => {
                Err(Diagnostic::new("an interface cannot be the type of a parameter of a function that is a value", t.1)
                    .with_note("write the struct, or `any`: one function takes values of one type"))
            }
            (Some(t), _) => annotation(t, &self.names),
            (None, Some(w)) => Ok(w.params[i]),
            (None, None) => fail(format!("what is the type of '{}'? write it: fn({}: int)", p.name, p.name), p.span),
        }).collect()
    }

    /// A function that C receives. It gets an address and nothing else: there is no place for what a function keeps.
    fn c_function(&mut self, fr: &mut Frame, e: &Expr, ty: Type, want: &'static FnType) -> R<TExpr> {
        if matches!(e.kind, ExprKind::Nil) && matches!(ty, Type::Optional(_)) {
            return Ok(TExpr { kind: TKind::Int(0), ty: C_FUNCTION, span: e.span });
        }
        let made = self.value_as(fr, e, Type::Fn(want))?;
        match made.kind {
            TKind::Closure(id, kept) if kept.is_empty() => Ok(TExpr { kind: TKind::Callback(id), ty: C_FUNCTION, span: e.span }),
            TKind::Closure(..) => Err(Diagnostic::new("a function that C calls cannot use the variables of where it is written", e.span)
                .with_note("C only receives its address: use a variable of the file, or give C a pointer that it hands back")),
            _ => Err(Diagnostic::new("C needs the function itself here, not a variable that has one", e.span)
                .with_note("write the name of the function, or the function in this place")),
        }
    }

    fn closure(&mut self, idx: usize, kept: Vec<TExpr>, types: Vec<Type>, params: Vec<Type>, want: Option<&FnType>, span: Span) -> R<TExpr> {
        let (id, ret) = self.instantiate(idx, types, span)?;
        let params = params.into_iter().filter(|t| *t != ABSENT).collect();
        let ty = Type::Fn(Box::leak(Box::new(FnType { params, ret })));
        if let Some(w) = want {
            let known = |t: Type| !matches!(t, Type::Unknown | Type::Fallible(Type::Unknown));
            let Type::Fn(own) = ty else { unreachable!() };
            if own.params != w.params || (own.ret != w.ret && known(own.ret) && known(w.ret)) {
                let want = Type::Fn(Box::leak(Box::new(w.clone())));
                return fail(format!("type mismatch: expected {}, got {}", want.name(), ty.name()), span);
            }
        }
        self.closures.insert(id, Closure { function: id, kept: kept.iter().map(|v| v.ty).collect(), ty });
        Ok(TExpr { kind: TKind::Closure(id, kept), ty, span })
    }

    /// A function of the program as a value.
    fn function_value(&mut self, idx: usize, want: Option<&FnType>, span: Span) -> R<TExpr> {
        let params = self.value_params(&self.prog.functions[idx].params, want, span)?;
        self.closure(idx, Vec::new(), params.clone(), params, want, span)
    }

    /// `fn(x) { ... }`: it keeps what it uses from around it, text as a copy, and becomes the owner of
    /// the structs, lists and maps.
    ///
    /// With `borrows`, it ends before what is around it, and only looks at those values.
    fn lambda(&mut self, fr: &mut Frame, f: &Function, want: Option<&FnType>, borrows: bool, span: Span) -> R<TExpr> {
        let params = self.value_params(&f.params, want, span)?;
        let (used, inner) = self.around(fr, Inner { function: Rc::new(f.clone()), depth: fr.scopes.len() - 1 })?;
        let used: Vec<String> = used.into_iter().map(|(name, _)| name).collect();
        if let Some(p) = f.params.iter().find(|p| !inner.is_empty() && used.contains(&p.name)) {
            return fail(format!("'{}' is also a variable that the functions called here use: give the parameter another name", p.name), p.span);
        }
        let (mut names, mut kept, mut types) = (Vec::new(), Vec::new(), Vec::new());
        for name in used {
            let local = fr.scopes.iter().rev().find_map(|s| s.get(&name)).is_some_and(|v| matches!(v.place, Place::Local(_)));
            if !local {
                continue;
            }
            let v = self.value(fr, &Expr { kind: ExprKind::Var(name.clone()), span })?;
            let refused = |what: &str| fail(format!("a function cannot keep '{name}', {what}"), span);
            let (v, ty) = match v.ty {
                Type::Str => (owned(v), Type::Str),
                Type::String => (if is_place(&v) { owned(v) } else { v }, Type::Str),
                Type::Ref(_, t) if borrows => {
                    let ty = Type::Ref(false, t);
                    (TExpr { ty, ..v }, ty)
                }
                _ if borrows && v.ty.is_compound() && matches!(v.kind, TKind::Load(_)) => {
                    let v = self.address_of(fr, v, false)?;
                    let ty = v.ty;
                    (v, ty)
                }
                Type::Ref(..) | Type::Ptr(..) => return refused("which is a reference: give it what it needs as a copy"),
                Type::Error => return refused("an error: keep its message"),
                Type::Task(_) => return refused("the handle of a task: give it as an argument"),
                _ if matches!(v.kind, TKind::Deref(_)) => return refused("which belongs to something else"),
                Type::Optional(t) => {
                    let ty = v.ty;
                    let copy = is_place(&v) && *t == Type::String;
                    (if copy { TExpr { kind: TKind::CloneOpt(Box::new(v)), ty, span } } else { v }, Type::Ref(false, intern(ty)))
                }
                ty if ty.is_compound() => (v, Type::Ref(false, intern(ty))),
                ty => (v, ty),
            };
            names.push(Param { name, ty: None, needs: None, default: None, rest: false, span });
            kept.push(v);
            types.push(ty);
        }
        let mut function = f.clone();
        if f.short {
            let Some(Stmt { kind: StmtKind::Return(Some(value)), span }) = f.body.first() else { unreachable!("parsed: a value") };
            let kind = match want.map(|w| w.ret) {
                Some(Type::Unit) => Some(StmtKind::Expr(value.clone())),
                Some(Type::Fallible(_)) => Some(StmtKind::ReturnPair(value.clone(), Expr { kind: ExprKind::Nil, span: *span })),
                _ => None,
            };
            if let Some(kind) = kind {
                function.body = vec![Stmt { kind, span: *span }];
            }
        }
        let count = names.len();
        function.params.splice(0..0, names);
        types.extend(&params);
        let ret = want.map(|w| w.ret).filter(|t| !matches!(t, Type::Unknown | Type::Unit | Type::Fallible(Type::Unknown)));
        let idx = LAMBDA + span.start;
        self.lambdas.insert(idx, Lambda { function, kept: count, inner, ret });
        self.closure(idx, kept, types, params, want, span)
    }

    /// `f(args)`, where `f` is a variable or a field with a function.
    fn call_value(&mut self, fr: &mut Frame, name: &str, f: TExpr, args: &[Expr], span: Span) -> R<TExpr> {
        let f = self.follow(f);
        if f.ty == Type::Any {
            return self.any_value_call(fr, f, args, span);
        }
        let Type::Fn(t) = f.ty else {
            let why = if matches!(f.ty, Type::Optional(_)) { "may be nil: check it with 'if x != nil' first" } else { "is not a function" };
            return fail(if name == "this value" { format!("this value {why}") } else { format!("'{name}' {why}") }, span);
        };
        if t.params.len() != args.len() {
            return fail(format!("'{name}' takes {} argument(s), got {}", t.params.len(), args.len()), span);
        }
        let (ty, at) = (f.ty, f.span);
        // it may be replaced while it runs
        let f = if is_place(&f) { TExpr { kind: TKind::CloneOpt(Box::new(f)), ty, span: at } } else { f };
        let values = args.iter().zip(&t.params).map(|(a, p)| self.value_as(fr, a, *p)).collect::<R<Vec<_>>>()?;
        Ok(TExpr { kind: TKind::CallValue(Box::new(f), values), ty: t.ret, span })
    }

    /// For the editors.
    fn note(&self, name: &str, span: Span, ty: Type) {
        self.seen.types.borrow_mut().push((name.to_string(), span, ty.name()));
    }

    fn lookup(&self, fr: &Frame, name: &str, span: Span) -> R<Var> {
        for scope in fr.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                if let Place::Local(l) = v.place {
                    if let Some(&(_, e)) = fr.unchecked.iter().find(|(value, _)| *value == l) {
                        let error = &fr.locals[e].0;
                        return fail(format!("'{name}' is only valid after checking '{error}'"), span);
                    }
                }
                self.note(name, span, v.ty);
                return Ok(*v);
            }
        }
        if fr.in_function {
            if let Some(v) = self.global_names.get(name) {
                self.note(name, span, v.ty);
                return Ok(*v);
            }
        }
        if self.prog.functions.iter().any(|f| f.name == name) || is_builtin(name) {
            return fail(format!("'{name}' is a function of the language: it cannot be a value"), span);
        }
        let e = Diagnostic::new(format!("undefined variable '{name}'"), span);
        let later = self.prog.main.iter().find(|s| matches!(&s.kind, StmtKind::Let { name: n, .. } if n == name));
        Err(match later {
            Some(s) if fr.in_function => e.with_note_at("it is declared at line {line}, and has no value yet when this function is called", s.span),
            _ if matches!(name, "null" | "undefined" | "None" | "NULL") => e.with_note("the absence of a value is `nil`"),
            _ if name == "this" => e.with_note("the methods of a struct call it `self`"),
            _ => e,
        })
    }

    fn condition(&mut self, fr: &mut Frame, e: &Expr) -> R<TExpr> {
        let t = self.value(fr, e)?;
        self.truth(t, e.span)
    }

    /// The value as a condition.
    fn truth(&self, t: TExpr, span: Span) -> R<TExpr> {
        if t.ty == Type::Any {
            return Ok(any::truthy(t));
        }
        if t.ty == Type::Optional(&Type::Bool) {
            return fail("a 'bool?' is not a condition: compare with nil or use '??'", span);
        }
        if t.ty == Type::Error || matches!(t.ty, Type::Optional(_)) {
            let span = t.span;
            return Ok(TExpr { kind: TKind::IsSome(Box::new(t)), ty: Type::Bool, span });
        }
        coerce(t, Type::Bool, span)
    }

    /// The errors in `names` are now known to be `nil`: the values that accompany them are valid.
    fn checked(&self, fr: &mut Frame, names: &[&str]) {
        for n in names {
            let found = fr.scopes.iter().rev().find_map(|s| s.get(*n));
            if let Some(Var { place: Place::Local(e), .. }) = found {
                let e = *e;
                fr.unchecked.retain(|(_, error)| *error != e);
            }
        }
    }

    fn let_pair(
        &mut self,
        fr: &mut Frame,
        names: (&str, &str),
        mutable: bool,
        init: &Expr,
        span: Span,
        out: &mut Vec<TStmt>,
    ) -> R<()> {
        let (value, error) = names;
        if matches!(init.kind, ExprKind::Try(_)) {
            return fail("'?' already takes the error: write 'const v = f()?', or 'f()?' alone when f returns only error", init.span);
        }
        let call = split(self.expr(fr, init)?);
        let Type::Fallible(ty) = call.ty else {
            return fail("two names need a function that returns (T, error)", init.span);
        };
        let ty = *ty;
        if ty == Type::Unit && value != "_" {
            return fail("this function returns no value: write 'const _, err = ...'", span);
        }
        let mut discard = None;
        let first = if ty == Type::Unit {
            None
        } else if value == "_" {
            fr.locals.push(("$discard".into(), ty));
            let place = Place::Local(fr.locals.len() - 1);
            discard = Some(place);
            Some(place)
        } else {
            Some(self.declare(fr, value, ty, mutable, span)?)
        };
        let second = if error == "_" {
            fr.locals.push(("$error".into(), Type::Error));
            let place = Place::Local(fr.locals.len() - 1);
            out.push(TStmt::StorePair(first, place, call));
            out.push(TStmt::Drop { places: vec![place], end: false });
            place
        } else {
            let place = self.declare(fr, error, Type::Error, mutable, span)?;
            out.push(TStmt::StorePair(first, place, call));
            place
        };
        if let (Type::Any, false, Some(place)) = (ty, mutable, first) {
            out.push(frozen(place, span));
        }
        if let Some(p) = discard {
            out.push(TStmt::Drop { places: vec![p], end: false });
        }
        if (ty.is_compound() && !matches!(ty, Type::Optional(_)) || matches!(ty, Type::Chan(_) | Type::Task(_) | Type::Fn(_) | Type::Union(_))) && value != "_" {
            match (first, second) {
                (Some(Place::Local(v)), Place::Local(e)) if error != "_" => fr.unchecked.push((v, e)),
                (Some(Place::Local(_)), Place::Local(_)) => {
                    return fail(format!("'{value}' needs the error to be checked: name it instead of '_'"), span)
                }
                _ => return fail("a value that may fail cannot be a variable that functions use", span),
            }
        }
        Ok(())
    }

    fn stmt(&mut self, fr: &mut Frame, s: &Stmt, out: &mut Vec<TStmt>) -> R<()> {
        match &s.kind {
            // `const _ = f()`: the result is discarded on purpose, as many times as needed
            // (with or without a type; `_` is not a variable after it)
            StmtKind::Let { name, ty, init, .. }
                if name == "_" && matches!(init.kind, ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::CallValue(..)) =>
            {
                let v = match ty {
                    Some(t) => {
                        let want = annotation(t, &self.names)?;
                        self.value_as(fr, init, want)?
                    }
                    None => self.value(fr, init)?,
                };
                out.push(TStmt::Expr(v));
            }
            // `stmts` has them
            StmtKind::Fn(_) => {}
            StmtKind::Let { name, mutable, ty, init } => {
                let mut ty = ty.clone();
                let needs = take_interface(&mut ty, &self.prog.interfaces, &["", "&", "&mut", "list"])?;
                if let (Some(needs), ExprKind::Nil) = (&needs, &init.kind) {
                    return fail(format!("'nil' does not fit in {}, which is an interface", needs.0), init.span);
                }
                let want = ty.as_ref().map(|t| annotation(t, &self.names)).transpose()?;
                let promote = want.is_none() && self.promoted.contains(&s.span);
                let v = match want {
                    Some(t) => self.value_as(fr, init, t)?,
                    None if promote => self.value_as(fr, init, Type::String)?,
                    None => self.value(fr, init)?,
                };
                let mut v = v;
                if want.is_none() && v.ty == Type::String && matches!(v.kind, TKind::Index(..) | TKind::Field(..)) {
                    // a global may be replaced by a call: copy it instead of viewing it
                    if global_root(&v) {
                        v = owned(v);
                    } else {
                        v.ty = Type::Str;
                    }
                }
                if let (TKind::TempRef(made), ExprKind::Ref(..)) = (&v.kind, &init.kind) {
                    // `&make()`: no variable holds what it points to
                    if !matches!(made.kind, TKind::FromAny(..)) {
                        return Err(Diagnostic::new("a reference cannot outlive the temporary value it points to", s.span)
                            .with_note("bind that value to a variable first"));
                    }
                }
                if matches!((&v.kind, v.ty), (TKind::FromAny(..) | TKind::TempRef(_), Type::Ref(..))) {
                    return Err(Diagnostic::new("a reference to what an any has only lasts for a call", s.span)
                        .with_note("leave the variable without a type: it is the same value"));
                }
                // the text that comes out of an `any` is a copy, which needs an owner
                let copy = want == Some(Type::Str) && matches!(v.kind, TKind::FromAny(..));
                let vty = want.filter(|_| !copy).unwrap_or(v.ty);
                if name == "_" && matches!(vty, Type::Task(_)) {
                    out.push(TStmt::Discard(v));
                    return Ok(());
                }
                if let Some(needs) = &needs {
                    self.satisfies(vty, needs, init.span)?;
                }
                let place = self.declare(fr, name, vty, *mutable, s.span)?;
                if let (Some(needs), Place::Local(l)) = (&needs, place) {
                    fr.contracts.extend(interface_in(&needs.0, &self.prog.interfaces).map(|(_, i)| (l, i)));
                }
                if matches!((vty, place), (Type::Ref(..), Place::Global(_))) {
                    return fail("a reference cannot be a variable that functions use", s.span);
                }
                if want.is_none() && *mutable {
                    let var = fr.scopes.last_mut().unwrap().get_mut(name).unwrap();
                    var.decl = Some(s.span);
                    if let Some(g) = self.global_names.get_mut(name) {
                        g.decl = Some(s.span);
                    }
                }
                out.push(TStmt::Store(place, v));
                if vty == Type::Any && !*mutable {
                    out.push(frozen(place, s.span));
                }
            }
            StmtKind::Defer { body, call } => self.defer(fr, body, *call, s.span, out)?,
            StmtKind::Give(e) => {
                let &(slot, want) = fr.gives.last().expect("parsed: in a block that gives a value");
                let v = match want {
                    Some(t) => self.value_as(fr, e, t)?,
                    None => self.value(fr, e)?,
                };
                not_fallible(&v)?;
                if matches!(v.ty, Type::Ref(..)) {
                    return fail("a reference cannot leave the block: give a copy", e.span);
                }
                let v = match v.ty {
                    // the text of the program itself is nobody's: it may leave the block as it is
                    Type::Str if want == Some(Type::Str) && is_program_text(&v) => v,
                    Type::Str => owned(v),
                    _ => own_value(v),
                };
                fr.locals[slot].1 = v.ty;
                out.push(TStmt::Store(Place::Local(slot), v));
            }
            StmtKind::Spawn(e) => {
                let call = self.spawn(fr, e, false);
                let call = call?;
                out.push(TStmt::Spawn(call));
            }
            StmtKind::Send { channel, value } => {
                let (c, element) = self.channel(fr, channel)?;
                let v = self.message(fr, value, element);
                out.push(TStmt::Send(c, v?));
            }
            StmtKind::Select { cases, default } => self.select(fr, cases, default.as_ref(), out)?,
            StmtKind::LetPair { value, error, mutable, init } => {
                self.let_pair(fr, (value, error), *mutable, init, s.span, out)?
            }
            StmtKind::ReturnPair(first, second) => {
                if !fr.in_function {
                    return fail("'main' returns no value", s.span);
                }
                if !fr.fallible && fr.declared_ret == Some(Type::Any) {
                    let both = [first, second].map(|e| self.value_as(fr, e, Type::Any)).into_iter().collect::<R<Vec<_>>>()?;
                    let pair = any::any_call("pair", both, Type::Any, s.span);
                    let pair = self.result(fr, Some(pair), out);
                    self.leave(fr, out)?;
                    out.push(TStmt::Return(pair, scoped(fr, 0)));
                    return Ok(());
                }
                if !fr.fallible {
                    return fail("this function does not return (T, error)", s.span);
                }
                let v = match (&first.kind, fr.declared_ret) {
                    // `return nil, nil` is a success whose value is `nil`
                    (ExprKind::Nil, _) => None,
                    (_, Some(want)) => Some(self.value_as(fr, first, want)?),
                    (_, None) => Some(self.value(fr, first)?),
                };
                let err = self.value_as(fr, second, Type::Error)?;
                if let Some(v) = &v {
                    fr.returns.push((v.ty, s.span));
                }
                let v = self.result(fr, v, out);
                let err = self.result(fr, Some(err), out).expect("there is one");
                self.leave(fr, out)?;
                out.push(TStmt::ReturnPair(v, err, scoped(fr, 0)));
            }
            StmtKind::Assign { name, op, value } => {
                let var = self.lookup(fr, name, s.span)?;
                if let Place::Local(l) = var.place {
                    if fr.unchecked.iter().any(|&(_, e)| e == l) {
                        return fail(format!("cannot assign to '{name}' before checking it"), s.span);
                    }
                }
                if !var.mutable {
                    return match var.place {
                        Place::Local(l) if l < fr.kept => {
                            let message = format!("cannot assign to '{name}': the function keeps a copy of it");
                            Err(Diagnostic::new(message, s.span).with_note("what functions change is declared at the top level of the file"))
                        }
                        _ => fail(format!("cannot assign to the constant '{name}'"), s.span),
                    };
                }
                if var.ty.is_compound() && matches!(var.place, Place::Global(_)) {
                    return fail("a struct or list that functions use cannot be replaced", s.span);
                }
                if let Type::Ref(..) = var.ty {
                    return fail(format!("a reference cannot be reassigned; write *{name} to change the target"), s.span);
                }
                self.change(fr, &var);
                let may_promote = var.ty == Type::Str && var.decl.is_some();
                let v = match op {
                    Some(op) => {
                        let lhs = self.value(fr, &Expr { kind: ExprKind::Var(name.clone()), span: s.span })?;
                        let rhs = self.adopt(fr, value, lhs.ty)?;
                        self.binary(*op, lhs, rhs, s.span)?
                    }
                    None if may_promote => self.value(fr, value)?,
                    None => self.value_as(fr, value, var.ty)?,
                };
                // text out of an `any` is a new one, with an owner: the variable will be a `String`
                let v = if may_promote && v.ty == Type::Any { coerce(v, Type::String, value.span)? } else { v };
                // a new value that is not `T?` leaves the variable checked
                if let (Type::Optional(_), Place::Local(l)) = (var.ty, var.place) {
                    let some = !matches!(v.kind, TKind::Nil) && !matches!(v.ty, Type::Optional(_));
                    let wrapped = matches!(v.kind, TKind::Some(_));
                    if some || wrapped {
                        fr.narrowed.insert(l);
                    } else {
                        fr.narrowed.remove(&l);
                    }
                }
                // a union is the member that it was given
                if let (Some(members), Place::Local(l)) = (var.ty.members(), var.place) {
                    fr.narrowed.remove(&l);
                    // what it was before it went into a cell
                    let given = match &v.kind {
                        TKind::Wrap(a) => a.ty,
                        TKind::Some(a) => match &a.kind {
                            TKind::Wrap(b) => b.ty,
                            _ => a.ty,
                        },
                        _ => v.ty,
                    };
                    let t = if given == Type::Str { Type::String } else { given };
                    if !matches!(v.kind, TKind::Nil) && (members.contains(&t) || (t.members().is_some() && fits(t, var.ty.inner()))) {
                        fr.narrowed.cases.insert(l, t);
                        fr.narrowed.insert(l);
                    }
                }
                if may_promote && v.ty == Type::String {
                    let decl = var.decl.unwrap();
                    if !self.promoted.contains(&decl) {
                        self.promoted.push(decl);
                    }
                    out.push(TStmt::Assign(var.place, v));
                } else {
                    let v = coerce(v, var.ty, value.span)?;
                    out.push(match var.place {
                        Place::Local(l) if var.outer => {
                            TStmt::Poke(TExpr { kind: TKind::Load(var.place), ty: fr.locals[l].1, span: s.span }, v)
                        }
                        place => TStmt::Assign(place, v),
                    });
                }
            }
            StmtKind::AssignField { object, field, op, value } => {
                self.in_contract(fr, object, field, s.span)?;
                self.writable(fr, object)?;
                let obj = self.value(fr, object)?;
                if obj.ty == Type::Any {
                    let name = TExpr { kind: TKind::Str(field.clone()), ty: Type::Str, span: s.span };
                    out.push(TStmt::Expr(self.set_any(fr, obj, name, *op, value, s.span)?));
                    return Ok(());
                }
                if matches!(obj.ty.inner_ref(), Type::Map(..)) {
                    // `m.name` is `m["name"]`
                    let index = Expr { kind: ExprKind::Str(field.clone()), span: s.span };
                    let kind = StmtKind::AssignIndex { object: object.clone(), index, op: *op, value: value.clone() };
                    return self.stmt(fr, &Stmt { kind, span: s.span }, out);
                }
                let (obj, id) = self.as_struct(obj, object.span)?;
                let (index, want) = self.field(id, field, s.span)?;
                let v = match op {
                    Some(op) => {
                        let lhs = TExpr { kind: TKind::Field(Box::new(obj.clone()), index), ty: want, span: s.span };
                        let rhs = self.adopt(fr, value, want)?;
                        self.binary(*op, lhs, rhs, s.span)?
                    }
                    None => self.value_as(fr, value, want)?,
                };
                out.push(TStmt::SetField(obj, index, coerce(v, want, value.span)?));
            }
            StmtKind::AssignIndex { object, index, op, value } => {
                self.writable(fr, object)?;
                let obj = self.value(fr, object)?;
                if obj.ty == Type::Any {
                    let key = self.value_as(fr, index, Type::Any)?;
                    out.push(TStmt::Expr(self.set_any(fr, obj, key, *op, value, s.span)?));
                    return Ok(());
                }
                let (obj, key, want) = self.as_indexable(obj, object.span)?;
                let mut at = self.value_as(fr, index, key)?;
                let v = match op {
                    Some(op) => {
                        // the index is evaluated only once; names and literals can be repeated
                        let span = s.span;
                        if !matches!(index.kind, ExprKind::Var(_) | ExprKind::Str(_) | ExprKind::Int(_)) {
                            if at.ty == Type::String {
                                return fail("bind the key to a variable first", index.span);
                            }
                            let ty = at.ty;
                            let slot = Place::Local(fr.locals.len());
                            fr.locals.push(("$idx".into(), ty));
                            out.push(TStmt::Store(slot, at));
                            at = TExpr { kind: TKind::Load(slot), ty, span };
                        }
                        let kind = TKind::Index(Box::new(obj.clone()), Box::new(at.clone()));
                        let lhs = TExpr { kind, ty: want, span };
                        let rhs = self.adopt(fr, value, want)?;
                        self.binary(*op, lhs, rhs, span)?
                    }
                    None => self.value_as(fr, value, want).map_err(|e| holds(e, obj.ty))?,
                };
                out.push(TStmt::SetIndex(obj, at, coerce(v, want, value.span)?));
            }
            StmtKind::ForIn { index, var, list, body } => {
                let before = Known::of(fr);
                self.widen(fr, body);
                if let ExprKind::Var(n) = &list.kind {
                    if let Some(Var { place: Place::Local(l), .. }) = fr.scopes.iter().rev().find_map(|s| s.get(n)) {
                        fr.coming = fr.contracts.get(l).map(|i| (var.clone(), *i));
                    }
                }
                self.for_in(fr, index.as_deref(), var, list, body, s.span, out)?;
                before.join(fr);
            }
            StmtKind::AssignThrough { target, op, value } => {
                let ptr = self.value(fr, target)?;
                let to = self.pointee(fr, &ptr, true, target.span)?;
                let v = match op {
                    Some(op) => {
                        if !matches!(ptr.kind, TKind::Load(_)) {
                            return fail("compound assignment needs '*name'", target.span);
                        }
                        let lhs = TExpr { kind: TKind::Deref(Box::new(ptr.clone())), ty: to, span: s.span };
                        let rhs = self.adopt(fr, value, to)?;
                        self.binary(*op, lhs, rhs, s.span)?
                    }
                    None => self.value_as(fr, value, to)?,
                };
                out.push(TStmt::Poke(ptr, coerce(v, to, value.span)?));
            }
            StmtKind::Unsafe(b) => {
                fr.unsafe_depth += 1;
                let b = self.block(fr, b);
                fr.unsafe_depth -= 1;
                out.extend(b?);
            }
            StmtKind::Expr(e) => match &e.kind {
                ExprKind::Call(n, args) if n == "close" && !self.prog.functions.iter().any(|f| f.name == "close") => {
                    let [channel] = args.as_slice() else { return fail("'close' takes the channel", e.span) };
                    let (c, _) = self.channel(fr, channel)?;
                    out.push(TStmt::Expr(TExpr { kind: TKind::Close(Box::new(c)), ty: Type::Unit, span: e.span }));
                }
                ExprKind::Call(n, args) if n == "print" => {
                    let mut args = args.iter().map(|a| self.value(fr, a)).collect::<R<Vec<_>>>()?;
                    for a in &mut args {
                        // bytes are printed as they are, also the ones that `for` gives
                        if a.ty.inner_ref() == Type::Bytes {
                            *a = self.follow(a.clone());
                        }
                    }
                    let opaque = |a: &&TExpr| !printable(a.ty);
                    if let Some(a) = args.iter().find(opaque) {
                        let instead = match a.ty {
                            Type::Fn(_) => "call it",
                            Type::Task(_) => "receive its result with '<-'",
                            _ => "print its fields or '*r'",
                        };
                        return fail(format!("cannot print a {}: {instead}", a.ty.name()), a.span);
                    }
                    out.push(TStmt::Print(args));
                }
                _ => {
                    let t = self.expr(fr, e)?;
                    not_fallible(&t)?;
                    if carries_error(t.ty) {
                        let is_call = |e: &Expr| matches!(e.kind, ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::CallValue(..));
                        let calls = match &e.kind {
                            ExprKind::Ternary(_, a, b) => is_call(a) || is_call(b),
                            _ => false,
                        };
                        return fail(
                            if is_call(e) {
                                "this error is ignored: check it with 'const e = ...' and 'if e != nil', propagate it with '?', or discard it on purpose with 'const _ = ...'"
                            } else if calls {
                                // `const _ = c ? f() : g()` is a variable `_`, once per block; a call is discarded as often as needed
                                "this error is ignored: check it with 'const e = ...' and 'if e != nil', or discard each call on purpose with 'const _ = f()'"
                            } else {
                                "this error is ignored: the statement does nothing with it; check it with 'if e != nil', or remove the statement"
                            },
                            t.span,
                        );
                    }
                    if t.ty.is_fallible_task() {
                        return fail("this gives a task that can fail and is never received: keep it in a variable", t.span);
                    }
                    out.push(TStmt::Expr(t));
                }
            },
            StmtKind::If { cond, then, els } => {
                let c = self.condition(fr, cond)?;
                let (mut yes, mut no) = (Vec::new(), Vec::new());
                known_nil(cond, true, &mut yes);
                known_nil(cond, false, &mut no);
                let (mut some_yes, mut some_no) = (Vec::new(), Vec::new());
                known_some(cond, true, &mut some_yes);
                known_some(cond, false, &mut some_no);
                let (mut case_yes, mut case_no) = (Vec::new(), Vec::new());
                self.case_facts(fr, cond, true, &mut case_yes);
                self.case_facts(fr, cond, false, &mut case_no);
                let before = fr.unchecked.clone();
                let narrowed = fr.narrowed.clone();
                self.checked(fr, &yes);
                self.narrow_cases(fr, &case_yes);
                self.narrow(fr, &some_yes);
                let a = self.block(fr, then)?;
                let after_then = std::mem::replace(&mut fr.narrowed, narrowed);
                fr.unchecked = before.clone();
                self.checked(fr, &no);
                self.narrow_cases(fr, &case_no);
                self.narrow(fr, &some_no);
                let b = self.block(fr, els)?;
                fr.unchecked = before;
                // what is known after the `if` is what the branches that continue guarantee
                if always_exits(els) {
                    fr.narrowed = after_then;
                } else if !always_exits(then) {
                    fr.narrowed.meet(&after_then);
                }
                if always_exits(then) {
                    self.checked(fr, &no);
                }
                if always_exits(els) {
                    self.checked(fr, &yes);
                }
                out.push(TStmt::If(c, a, b));
            }
            StmtKind::While { cond, body } => {
                let before = Known::of(fr);
                self.widen(fr, body);
                let c = self.condition(fr, cond)?;
                let mut names = Vec::new();
                known_some(cond, true, &mut names);
                let mut facts = Vec::new();
                self.case_facts(fr, cond, true, &mut facts);
                self.narrow_cases(fr, &facts);
                self.narrow(fr, &names);
                fr.loops.push(fr.scopes.len());
                let checked = self.block(fr, body)?;
                fr.loops.pop();
                before.join(fr);
                let body = checked;
                out.push(TStmt::Loop { cond: Some(c), body, step: Vec::new() });
            }
            StmtKind::Loop { body } => {
                let before = Known::of(fr);
                self.widen(fr, body);
                fr.loops.push(fr.scopes.len());
                let checked = self.block(fr, body)?;
                fr.loops.pop();
                before.join(fr);
                let body = checked;
                out.push(TStmt::Loop { cond: None, body, step: Vec::new() });
            }
            StmtKind::For { var, start, end, body } => {
                let (a, b) = self.operands(fr, start, end)?;
                let open = |t| matches!(t, Type::Unknown | Type::Any);
                let ity = if open(a.ty) { b.ty } else { a.ty };
                let ity = if open(ity) { Type::Int } else { ity };
                if !ity.is_int() {
                    return fail(format!("a range needs integers, got {}", ity.name()), start.span);
                }
                let a = coerce(a, ity, start.span)?;
                let b = coerce(b, ity, end.span)?;
                // the counter and the limit are hidden: assigning to `var` does not change the iteration
                let hidden = |fr: &mut Frame, n: &str| {
                    fr.locals.push((n.to_string(), ity));
                    Place::Local(fr.locals.len() - 1)
                };
                let counter = hidden(fr, "$for");
                let limit = hidden(fr, "$end");
                out.push(TStmt::Store(counter, a));
                out.push(TStmt::Store(limit, b));
                let span = s.span;
                let load = |p| TExpr { kind: TKind::Load(p), ty: ity, span };
                let cond = TExpr {
                    kind: TKind::Binary(BinOp::Lt, Box::new(load(counter)), Box::new(load(limit))),
                    ty: Type::Bool,
                    span,
                };
                let one = TExpr { kind: TKind::Int(1), ty: ity, span };
                let next = TExpr {
                    kind: TKind::Binary(BinOp::Add, Box::new(load(counter)), Box::new(one)),
                    ty: ity,
                    span,
                };
                fr.scopes.push(HashMap::new());
                let mut inner = Vec::new();
                if var != "_" {
                    fr.locals.push((var.clone(), ity));
                    let place = Place::Local(fr.locals.len() - 1);
                    fr.scopes.last_mut().unwrap().insert(var.clone(), Var { place, ty: ity, mutable: false, decl: None, outer: false, constant: false });
                    inner.push(TStmt::Store(place, load(counter)));
                }
                // the loop variable belongs to each iteration
                fr.loops.push(fr.scopes.len() - 1);
                let end = scoped(fr, fr.scopes.len() - 1);
                let before = Known::of(fr);
                self.widen(fr, body);
                let rest = self.block(fr, body);
                before.join(fr);
                fr.loops.pop();
                fr.scopes.pop();
                inner.extend(rest?);
                if !end.is_empty() {
                    inner.push(TStmt::Drop { places: end, end: true });
                }
                out.push(TStmt::Loop { cond: Some(cond), body: inner, step: vec![TStmt::Store(counter, next)] });
            }
            StmtKind::Block(b) => {
                let b = self.block(fr, b)?;
                out.extend(b);
            }
            StmtKind::Break | StmtKind::Continue => {
                let Some(&depth) = fr.loops.last() else {
                    return fail("'break' and 'continue' are only valid inside a loop", s.span);
                };
                fr.exits.push(fr.narrowed.clone());
                let places = scoped(fr, depth);
                if !places.is_empty() {
                    out.push(TStmt::Drop { places, end: false });
                }
                out.push(if matches!(s.kind, StmtKind::Break) { TStmt::Break } else { TStmt::Continue });
            }
            StmtKind::Return(e) => {
                if !fr.in_function {
                    // the only statements outside a function are the body of `main`
                    if let Some(e) = e {
                        return fail("'main' returns no value", e.span);
                    }
                    self.leave(fr, out)?;
                    out.push(TStmt::Return(None, scoped(fr, 0)));
                    return Ok(());
                }
                if fr.fallible {
                    return fail("this function returns (T, error): write 'return value, nil'", s.span);
                }
                if let (Some(e), true, None) = (e, fr.short, fr.declared_ret) {
                    let statement = |n: &str| matches!(n, "print" | "close") && !self.prog.functions.iter().any(|f| f.name == n);
                    if matches!(&e.kind, ExprKind::Call(n, _) if statement(n)) {
                        return self.stmt(fr, &Stmt { kind: StmtKind::Expr(e.clone()), span: s.span }, out);
                    }
                    if matches!(e.kind, ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::CallValue(..)) {
                        let call = self.expr(fr, e)?;
                        if call.ty == Type::Unit {
                            out.push(TStmt::Expr(call));
                            return Ok(());
                        }
                    }
                }
                let v = match (e, fr.declared_ret) {
                    // `(p) => p.name` gives a copy of the text
                    (Some(e), want) if fr.short && matches!(want, None | Some(Type::String)) && !matches!(e.kind, ExprKind::Nil) => {
                        let v = self.value(fr, e)?;
                        let v = kept_text(v);
                        Some(want.map_or(Ok(v.clone()), |t| coerce(v, t, e.span))?)
                    }
                    (Some(e), Some(want)) => Some(self.value_as(fr, e, want)?),
                    // `return nil` without an annotated type: the function returns `T?`
                    (Some(e), None) if matches!(e.kind, ExprKind::Nil) => {
                        let ty = Type::Optional(&Type::Unknown);
                        Some(TExpr { kind: TKind::Nil, ty, span: e.span })
                    }
                    (Some(e), None) => Some(self.value(fr, e)?),
                    (None, Some(Type::Any)) => Some(any::nil(s.span)),
                    (None, _) => None,
                };
                let t = v.as_ref().map_or(Type::Unit, |v| v.ty);
                if let Some(want) = fr.declared_ret {
                    if t == Type::Unit {
                        return fail(format!("expected a return value of type {}", want.name()), s.span);
                    }
                    let v = v.map(|v| coerce(v, want, s.span)).transpose()?;
                    let v = self.result(fr, v, out);
                    self.leave(fr, out)?;
                    out.push(TStmt::Return(v, scoped(fr, 0)));
                } else {
                    let v = self.result(fr, v, out);
                    self.leave(fr, out)?;
                    out.push(TStmt::Return(v, scoped(fr, 0)));
                }
                fr.returns.push((t, s.span));
            }
        }
        Ok(())
    }

    /// A function inside this one that is used as a value: it keeps copies, as one without a name.
    fn inner_value(&self, fr: &Frame, e: &Expr) -> Option<Expr> {
        let ExprKind::Var(n) = &e.kind else { return None };
        self.inner(fr, n).map(|i| Expr { kind: ExprKind::Lambda(Box::new((*i.function).clone())), span: e.span })
    }

    /// Expression whose type is required by the context: literals adopt it.
    fn value_as(&mut self, fr: &mut Frame, e: &Expr, want: Type) -> R<TExpr> {
        use BinOp::*;
        if let Some(f) = self.inner_value(fr, e) {
            return self.value_as(fr, &f, want);
        }
        if let Type::Fn(f) = want.inner() {
            let made = match &e.kind {
                ExprKind::Lambda(l) => Some(self.lambda(fr, l, Some(f), false, e.span)?),
                ExprKind::Var(n) => match self.named_function(fr, n) {
                    Some(idx) => Some(self.function_value(idx, Some(f), e.span)?),
                    None => None,
                },
                _ => None,
            };
            if let Some(made) = made {
                return coerce(made, want, e.span);
            }
        }
        // a name that is already a reference to a union, as that of `for x in l`, is read as the union elsewhere
        if let (Type::Ref(false, to), ExprKind::Var(n)) = (want, &e.kind) {
            if let Some(Type::Ref(_, from)) = self.variable(fr, n).filter(|v| !v.outer).map(|v| v.ty) {
                if to.members().is_some() && fits(*from, *to) {
                    let v = self.lookup(fr, n, e.span)?;
                    return Ok(TExpr { kind: TKind::Load(v.place), ty: want, span: e.span });
                }
            }
        }
        // known to be one member, but wanted whole: it goes as it is, with its cell
        if let (Some(_), ExprKind::Var(n)) = (want.members(), &e.kind) {
            let known = |l| fr.narrowed.cases.get(&l).is_some_and(|t| t.is_owned() && t.members().is_none());
            let some = |l| fr.narrowed.contains(&l);
            let whole = self.variable(fr, n).filter(|v| v.ty.members().is_some()).and_then(|v| match v.place {
                Place::Local(l) if known(l) && (fits(v.ty, want) || some(l) && fits(v.ty.inner(), want)) => Some(()),
                _ => None,
            });
            if whole.is_some() {
                let mut v = self.raw(fr, e)?;
                v.ty = want;
                return Ok(v);
            }
        }
        if let Type::Union(members) = want {
            if let Some(member) = literal_member(e, want, members)? {
                let v = self.value_as(fr, e, member)?;
                return coerce(v, want, e.span);
            }
        }
        if let Type::Optional(inner) = want {
            match &e.kind {
                ExprKind::Nil => return Ok(TExpr { kind: TKind::Nil, ty: want, span: e.span }),
                ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::List(_) | ExprKind::Map(_) | ExprKind::Neg(_) => {
                    let v = self.value_as(fr, e, *inner)?;
                    return coerce(v, want, e.span);
                }
                ExprKind::Ternary(..) => {}
                _ => {
                    let v = self.value(fr, e)?;
                    return coerce(v, want, e.span);
                }
            }
        }
        if let Some(made) = self.options(fr, e, want) {
            return made;
        }
        if want == Type::Any {
            // a function that goes into an `any` takes values of any type where it does not say which
            let named = if let ExprKind::Var(n) = &e.kind { self.named_function(fr, n) } else { None };
            let function = match (&e.kind, named) {
                (ExprKind::Lambda(l), _) => Some(&**l),
                (_, Some(i)) => Some(&self.prog.functions[i]),
                _ => None,
            };
            if let Some(f) = function {
                let params = f.params.iter().map(|p| p.ty.as_ref().map_or(Ok(Type::Any), |t| annotation(t, &self.names))).collect::<R<Vec<_>>>()?;
                let place = FnType { params, ret: Type::Unknown };
                let made = match named {
                    Some(i) => self.function_value(i, Some(&place), e.span)?,
                    None => self.lambda(fr, f, Some(&place), false, e.span)?,
                };
                return any::into_any(made, e.span);
            }
            if let Some(made) = self.any_literal(fr, e) {
                return made;
            }
        }
        match &e.kind {
            ExprKind::MakeChan(None, capacity) if matches!(want, Type::Chan(_)) => {
                self.make_chan(fr, want, capacity.as_deref(), e.span)
            }
            ExprKind::Int(v) if want.is_int() => int_literal(*v as i128, want, e.span),
            ExprKind::Neg(a) if want.is_int() && matches!(a.kind, ExprKind::Int(_)) => {
                let ExprKind::Int(v) = a.kind else { unreachable!() };
                int_literal(-(v as i128), want, e.span)
            }
            ExprKind::Float(v) if want == Type::F32 => Ok(TExpr { kind: TKind::Float(*v as f32 as f64), ty: want, span: e.span }),
            ExprKind::Neg(a) if want == Type::F32 && matches!(a.kind, ExprKind::Float(_)) => {
                let ExprKind::Float(v) = a.kind else { unreachable!() };
                Ok(TExpr { kind: TKind::Float(-v as f32 as f64), ty: want, span: e.span })
            }
            // as in Fogu 0.8 there is no character literal: a one-character string serves
            ExprKind::Str(s) if want == Type::Char && s.chars().count() == 1 => {
                let c = s.chars().next().unwrap() as i64;
                Ok(TExpr { kind: TKind::Int(c), ty: Type::Char, span: e.span })
            }
            ExprKind::List(_) if want == Type::Bytes => {
                let list = self.value_as(fr, e, Type::List(&Type::Int))?;
                to_bytes(list)
            }
            ExprKind::List(items) if want.element().is_some() => {
                let elem = want.element().unwrap();
                if let Type::Array(_, n) = want {
                    if items.len() != n as usize {
                        return fail(format!("expected {n} elements, got {}", items.len()), e.span);
                    }
                }
                let items = items.iter().map(|i| self.value_as(fr, i, elem)).collect::<R<Vec<_>>>()?;
                Ok(TExpr { kind: TKind::ListNew(items), ty: want, span: e.span })
            }
            ExprKind::Map(entries) if matches!(want, Type::Map(..)) => {
                let Type::Map(k, v) = want else { unreachable!() };
                let key = if *k == Type::String { Type::Str } else { *k };
                let mut items = Vec::new();
                for (a, b) in entries {
                    items.push((self.value_as(fr, a, key)?, self.value_as(fr, b, *v)?));
                }
                Ok(TExpr { kind: TKind::MapNew(items), ty: want, span: e.span })
            }
            ExprKind::Nil if matches!(want, Type::Ptr(..)) => Ok(TExpr { kind: TKind::Int(0), ty: want, span: e.span }),
            ExprKind::Str(_) if want == Type::String => Ok(owned(self.value(fr, e)?)),
            ExprKind::Nil if want == Type::Error => Ok(TExpr { kind: TKind::Nil, ty: want, span: e.span }),
            ExprKind::Nil if !takes_nil(want) => fail(
                format!("'nil' does not fit in {}: only an optional (T?), an any, an error or a pointer can be nil", want.name()),
                e.span,
            ),
            ExprKind::Binary(op @ (Shl | Shr), a, b) if want.is_int() => {
                let a = self.value_as(fr, a, want)?;
                let b = self.value(fr, b)?;
                self.binary(*op, a, b, e.span)
            }
            ExprKind::Binary(op @ (Add | Sub | Mul | Div | Rem | Pow | BitAnd | BitOr | BitXor), a, b) if want.is_number() => {
                let a = self.value_as(fr, a, want)?;
                let b = self.value_as(fr, b, want)?;
                self.binary(*op, a, b, e.span)
            }
            ExprKind::Ternary(c, a, b) => self.ternary(fr, (c, a, b), Some(want), e.span),
            ExprKind::Block(body) => self.block_value(fr, body, Some(want), e.span),
            _ => {
                let v = self.value(fr, e)?;
                coerce(v, want, e.span)
            }
        }
    }

    /// `c ? a : b`: each side sees only what the condition guarantees it.
    fn ternary(&mut self, fr: &mut Frame, (cond, a, b): (&Expr, &Expr, &Expr), want: Option<Type>, span: Span) -> R<TExpr> {
        let c = self.condition(fr, cond)?;
        let before = fr.narrowed.clone();
        let mut sides = [None, None];
        // a literal takes the type of the other side
        let empty = |e: &Expr| matches!(&e.kind, ExprKind::List(v) if v.is_empty()) || matches!(&e.kind, ExprKind::Map(v) if v.is_empty());
        let open = |e: &Expr| is_literal(e) || empty(e);
        let order = if open(a) && !open(b) { [1, 0] } else { [0, 1] };
        for k in order {
            let e = if k == 0 { a } else { b };
            let mut names = Vec::new();
            known_some(cond, k == 0, &mut names);
            let mut facts = Vec::new();
            fr.restore(before.clone());
            self.case_facts(fr, cond, k == 0, &mut facts);
            self.narrow_cases(fr, &facts);
            self.narrow(fr, &names);
            let other = sides[1 - k].as_ref().map(|v: &TExpr| v.ty);
            sides[k] = Some(match (want, other) {
                (Some(t), _) => self.value_as(fr, e, t)?,
                (None, Some(t)) if empty(e) && (t.is_compound() || t == Type::Any) => self.value_as(fr, e, t)?,
                (None, Some(t)) if is_literal(e) => self.adopt(fr, e, t)?,
                _ => self.value(fr, e)?,
            });
        }
        fr.restore(before);
        let [Some(a), Some(b)] = sides else { unreachable!("both were checked") };
        if matches!(a.ty, Type::Ref(..)) || matches!(b.ty, Type::Ref(..)) {
            return fail("references cannot be chosen with '?:'", span);
        }
        if want.is_none() && a.ty != b.ty && (a.ty == Type::Any || b.ty == Type::Any) && any::convertible(a.ty) && any::convertible(b.ty) && a.ty != Type::Unknown && b.ty != Type::Unknown {
            let (a, b) = (any::into_any(a, span)?, any::into_any(b, span)?);
            return Ok(TExpr { kind: TKind::Ternary(Box::new(c), Box::new(a), Box::new(b)), ty: Type::Any, span });
        }
        let ty = match (a.ty, b.ty) {
            (x, y) if x == y => x,
            (x, y) if x.is_text() && y.is_text() => Type::String,
            (Type::Unknown, y) => y,
            (x, Type::Unknown) => x,
            _ => match want {
                Some(t) => t,
                None => return fail("both branches of '?:' must have the same type", span),
            },
        };
        // the result has a single owner
        let side = |v: TExpr| match ty {
            Type::String if v.ty == Type::Str => Ok(owned(v)),
            _ => coerce(v, ty, span),
        };
        Ok(TExpr { kind: TKind::Ternary(Box::new(c), Box::new(side(a)?), Box::new(side(b)?)), ty, span })
    }

    /// Statements that give a value.
    fn block_value(&mut self, fr: &mut Frame, body: &[Stmt], want: Option<Type>, span: Span) -> R<TExpr> {
        // the block may not run, or run before something else of the same statement: until that ends,
        // nothing is known about the variables it changes
        let mut names = HashSet::new();
        assigned(body, &mut names);
        // the body may call one of the functions around it, which may change what they see
        fr.inner.iter().for_each(|i| assigned(&i.function.body, &mut names));
        for n in &names {
            if let Some(Var { place: Place::Local(l), .. }) = fr.scopes.iter().rev().find_map(|s| s.get(n.as_str())) {
                fr.loose.push(*l);
            }
        }
        fr.restore(fr.narrowed.clone());
        let slot = fr.locals.len();
        fr.locals.push(("$value".into(), Type::Unknown));
        fr.gives.push((slot, want));
        let body = self.block(fr, body);
        fr.gives.pop();
        fr.restore(fr.narrowed.clone());
        Ok(TExpr { kind: TKind::Block(body?, slot), ty: fr.locals[slot].1, span })
    }

    /// What has an owner is only looked at; the rest is a copy.
    fn look(&mut self, fr: &mut Frame, v: TExpr) -> R<TExpr> {
        let span = v.span;
        match viewed(v.ty) {
            Type::Ref(true, _) => {
                let v = self.follow(v);
                self.address_of(fr, v, false)
            }
            // a reference that it already is
            Type::Ref(..) if matches!(v.ty, Type::Ref(..)) => Ok(v),
            Type::Ref(..) => self.address_of(fr, v, false),
            Type::Str => Ok(TExpr { ty: Type::Str, ..v }),
            ty if ty.is_owned() && is_place(&v) => Ok(TExpr { kind: TKind::CloneOpt(Box::new(v)), ty, span }),
            _ => Ok(v),
        }
    }

    /// Two operands: a literal adopts the type of the other side.
    fn operands(&mut self, fr: &mut Frame, a: &Expr, b: &Expr) -> R<(TExpr, TExpr)> {
        if is_literal(a) && !is_literal(b) {
            let y = self.value(fr, b)?;
            let x = self.adopt(fr, a, y.ty)?;
            return Ok((x, y));
        }
        let x = self.value(fr, a)?;
        let y = if is_literal(b) { self.adopt(fr, b, x.ty)? } else { self.value(fr, b)? };
        Ok((x, y))
    }

    /// The literal `e` as `ty`, if it is a constant of that kind; otherwise with its own type.
    fn adopt(&mut self, fr: &mut Frame, e: &Expr, ty: Type) -> R<TExpr> {
        let number = matches!(e.kind, ExprKind::Int(_))
            || matches!(&e.kind, ExprKind::Neg(a) if matches!(a.kind, ExprKind::Int(_)));
        let float = matches!(e.kind, ExprKind::Float(_) | ExprKind::Neg(_)) && !number;
        let text = matches!(e.kind, ExprKind::Str(_));
        let nil = matches!(e.kind, ExprKind::Nil) && matches!(ty, Type::Ptr(..) | Type::Error | Type::Optional(_) | Type::Any);
        if nil || (number && ty.is_int()) || (float && ty == Type::F32) || (text && ty == Type::Char) {
            self.value_as(fr, e, ty)
        } else {
            self.value(fr, e)
        }
    }

    /// Expression that has to produce a value.
    /// Like `value`, but an already checked variable keeps the type `T?`.
    fn raw(&mut self, fr: &mut Frame, e: &Expr) -> R<TExpr> {
        let narrowed = std::mem::take(&mut fr.narrowed);
        let r = self.value(fr, e);
        fr.restore(narrowed);
        r
    }

    /// From now on the variables in `names` are known not to be `nil`.
    fn narrow(&self, fr: &mut Frame, names: &[&str]) {
        for n in names {
            let found = fr.scopes.iter().rev().find_map(|s| s.get(*n));
            if let Some(Var { place: Place::Local(l), ty, .. }) = found {
                if matches!(ty.inner_ref(), Type::Optional(_)) && !fr.loose.contains(l) {
                    fr.narrowed.insert(*l);
                    if let Some(Type::Optional(rest)) = fr.narrowed.cases.get(l).copied() {
                        let only = if let Type::Union([one]) = rest { *one } else { *rest };
                        fr.narrowed.cases.insert(*l, only);
                    }
                }
            }
        }
    }

    /// Before a loop (and after it) nothing is known about the variables it changes.
    fn widen(&self, fr: &mut Frame, body: &[Stmt]) {
        let mut names = HashSet::new();
        assigned(body, &mut names);
        // the body may call one of the functions around it, which may change what they see
        fr.inner.iter().for_each(|i| assigned(&i.function.body, &mut names));
        for n in &names {
            if let Some(Var { place: Place::Local(l), .. }) = fr.scopes.iter().rev().find_map(|s| s.get(n.as_str())) {
                fr.narrowed.remove(l);
            }
        }
    }

    fn make_chan(&mut self, fr: &mut Frame, ty: Type, capacity: Option<&Expr>, span: Span) -> R<TExpr> {
        let capacity = match capacity {
            Some(e) => self.value_as(fr, e, Type::Int)?,
            None => TExpr { kind: TKind::Int(0), ty: Type::Int, span },
        };
        Ok(TExpr { kind: TKind::MakeChan(Box::new(capacity)), ty, span })
    }

    /// The channel and the type of its values.
    fn channel(&mut self, fr: &mut Frame, e: &Expr) -> R<(TExpr, Type)> {
        let c = self.value(fr, e)?;
        channel_of(c, e.span)
    }

    /// What is sent: never `nil`, which is the sign of a closed channel.
    fn message(&mut self, fr: &mut Frame, e: &Expr, element: Type) -> R<TExpr> {
        let v = self.value_as(fr, e, element)?;
        if element == Type::Any {
            return Ok(v);
        }
        let span = v.span;
        Ok(TExpr { kind: TKind::Some(Box::new(v)), ty: Type::Optional(intern(element)), span })
    }

    /// Duration in nanoseconds; an integer counts milliseconds, as in Fogu 0.8.
    fn duration(&mut self, fr: &mut Frame, e: &Expr) -> R<TExpr> {
        let span = e.span;
        let ms = self.value(fr, e)?;
        if ms.ty == Type::Duration {
            return Ok(ms);
        }
        let ms = coerce(ms, Type::Int, span)?;
        let million = TExpr { kind: TKind::Int(1_000_000), ty: Type::Int, span };
        Ok(TExpr { kind: TKind::Binary(BinOp::Mul, Box::new(ms), Box::new(million)), ty: Type::Int, span })
    }

    /// What a task takes, with the type of each parameter.
    fn task_arguments(&mut self, fr: &mut Frame, name: &str, f: &Function, args: &[Expr], span: Span) -> R<(Vec<TExpr>, Vec<Type>)> {
        let given = complete(name, &f.params, args, span)?;
        // a task does not borrow: it receives copies or becomes the owner of the values
        let mut values = Vec::new();
        let mut types = Vec::new();
        for (p, a) in f.params.iter().zip(&given) {
            let Some(a) = a else {
                types.push(ABSENT);
                continue;
            };
            let v = match &p.ty {
                Some(t) => {
                    let want = annotation(t, &self.names)?;
                    if matches!(want, Type::Ref(..) | Type::Str | Type::Ptr(..)) {
                        return fail(format!("a task cannot take {}: it would borrow from its creator", want.name()), a.span);
                    }
                    self.value_as(fr, a, want)?
                }
                None => {
                    let v = self.value(fr, a)?;
                    if v.ty == Type::Str { owned(v) } else { v }
                }
            };
            if matches!(v.ty, Type::Ref(..) | Type::Ptr(..)) {
                return fail(format!("a task cannot take {}: it would borrow from its creator", v.ty.name()), a.span);
            }
            types.push(v.ty);
            values.push(v);
        }
        Ok((values, types))
    }

    /// The call of a task. With `kept`, its result goes to a handle; without it, it is discarded.
    fn spawn(&mut self, fr: &mut Frame, e: &Expr, kept: bool) -> R<TExpr> {
        let (name, args, written) = match &e.kind {
            ExprKind::Call(name, args) => (name.as_str(), args, None),
            ExprKind::CallValue(f, args) if matches!(f.kind, ExprKind::Lambda(_)) => ("this function", args, Some(f)),
            _ => return fail("'fg' launches a function call: fg f(...)", e.span),
        };
        if let Some(i) = self.inner(fr, name).filter(|_| written.is_none()) {
            // it may go on after this function ends: it has copies
            let f = Expr { kind: ExprKind::Lambda(Box::new((*i.function).clone())), span: e.span };
            let call = Expr { kind: ExprKind::CallValue(Box::new(f), args.clone()), span: e.span };
            return self.spawn(fr, &call, kept);
        }
        let received = |ret: Type| {
            if kept || !matches!(ret, Type::Fallible(_)) && !carries_error(ret) {
                return Ok(());
            }
            let (shown, name) = if written.is_some() { (name.to_string(), "fn") } else { (format!("'{name}'"), name) };
            let message = format!("the error of {shown} would be lost: receive it, or handle it in the task");
            Err(Diagnostic::new(message, e.span).with_note(format!("const t = fg {name}(...), and then const v, err = <-t; or 'const _ = fg ...' to discard it")))
        };
        if written.is_none() && self.variable(fr, name).is_some_and(|v| v.ty == Type::Any) {
            let f = self.value(fr, &Expr { kind: ExprKind::Var(name.to_string()), span: e.span })?;
            let ty = Type::Fn(Box::leak(Box::new(FnType { params: vec![Type::Any; args.len()], ret: Type::Any })));
            return self.call_value(fr, name, any::from_any(f, ty, e.span)?, args, e.span);
        }
        if written.is_some() || self.variable(fr, name).is_some_and(|v| matches!(v.ty.inner_ref(), Type::Fn(_))) {
            let call = match written {
                Some(f) => {
                    let f = self.expr(fr, f)?;
                    self.call_value(fr, name, f, args, e.span)?
                }
                None => self.call(fr, name, args, e.span)?,
            };
            let TKind::CallValue(f, _) = &call.kind else { unreachable!("a value") };
            let Type::Fn(f) = f.ty else { unreachable!("checked: a function") };
            if let Some(t) = f.params.iter().find(|t| matches!(t, Type::Ref(..) | Type::Str | Type::Ptr(..))) {
                return fail(format!("a task cannot take {}: it would borrow from its creator", t.name()), e.span);
            }
            received(f.ret)?;
            return Ok(call);
        }
        let Some(idx) = self.prog.functions.iter().position(|f| f.name == *name) else {
            return fail(format!("'fg' needs a function of the program, not '{name}'"), e.span);
        };
        let f = self.prog.functions[idx].clone();
        let (values, types) = self.task_arguments(fr, name, &f, args, e.span)?;
        let (id, ret) = self.instantiate(idx, types, e.span)?;
        received(ret)?;
        Ok(TExpr { kind: TKind::Call(id, values), ty: ret, span: e.span })
    }

    fn select(
        &mut self,
        fr: &mut Frame,
        cases: &[SelectCase],
        default: Option<&Vec<Stmt>>,
        out: &mut Vec<TStmt>,
    ) -> R<()> {
        for case in cases {
            self.widen(fr, &case.body);
        }
        if let Some(body) = default {
            self.widen(fr, body);
        }
        let (narrowed, unchecked) = (fr.narrowed.clone(), fr.unchecked.clone());
        let mut typed = Vec::new();
        for case in cases {
            let span = case.span;
            fr.scopes.push(HashMap::new());
            let mut received = Vec::new();
            let op = match &case.op {
                SelectOp::Receive { var, error, channel } => {
                    let source = self.value(fr, channel)?;
                    if let Type::Task(_) = source.ty {
                        if !matches!(source.kind, TKind::Load(_)) {
                            return fail("bind the task to a variable first: if another case is chosen, it is still there", channel.span);
                        }
                        // the case that is chosen receives it, as outside a `select`
                        let init = Expr { kind: ExprKind::Recv(Box::new(channel.clone())), span: channel.span };
                        let kind = match (var.clone(), error.clone()) {
                            (Some(value), Some(error)) => StmtKind::LetPair { value, error, mutable: false, init },
                            (Some(name), None) => StmtKind::Let { name, mutable: false, ty: None, init },
                            _ => StmtKind::Expr(init),
                        };
                        received.push(Stmt { kind, span });
                        TOp::Task(source)
                    } else if error.is_some() {
                        return fail(format!("only a task that can fail gives a value and an error, not {}", source.ty.name()), channel.span);
                    } else {
                        let (c, element) = channel_of(source, channel.span)?;
                        let ty = any::optional(element);
                        let name = var.as_deref().filter(|n| *n != "_").unwrap_or("$received");
                        fr.locals.push((name.to_string(), ty));
                        let place = Place::Local(fr.locals.len() - 1);
                        fr.scopes.last_mut().unwrap().insert(name.to_string(), Var { place, ty, mutable: false, decl: None, outer: false, constant: false });
                        TOp::Receive(c, place)
                    }
                }
                SelectOp::Send { channel, value } => {
                    let (c, element) = self.channel(fr, channel)?;
                    TOp::Send(c, {
                        let v = self.message(fr, value, element);
                        v?
                    })
                }
                SelectOp::Timeout(d) => TOp::Timeout(self.duration(fr, d)?),
            };
            let body = if received.is_empty() {
                self.stmts(fr, &case.body)
            } else {
                received.extend_from_slice(&case.body);
                self.stmts(fr, &received)
            };
            let body = body.map(|mut body| {
                let places = scoped(fr, fr.scopes.len() - 1);
                if !places.is_empty() {
                    body.push(TStmt::Drop { places, end: true });
                }
                (body, span)
            });
            fr.scopes.pop();
            typed.push(TCase { op, body: body?.0 });
            fr.restore(narrowed.clone());
            fr.unchecked = unchecked.clone();
        }
        let default = default.map(|b| self.block(fr, b)).transpose()?;
        fr.restore(narrowed);
        fr.unchecked = unchecked;
        out.push(TStmt::Select { cases: typed, default });
        Ok(())
    }

    fn coalesce(&mut self, fr: &mut Frame, a: &Expr, b: &Expr, span: Span) -> R<TExpr> {
        let x = if reads_inside(a) { self.value(fr, a)? } else { self.raw(fr, a)? };
        if x.ty == Type::Any {
            let y = self.value_as(fr, b, Type::Any)?;
            let (local, held) = any::hidden(fr, span);
            let none = any::any_call("is_nil", vec![held.clone()], Type::Bool, span);
            let chosen = TExpr { kind: TKind::Ternary(Box::new(none), Box::new(y), Box::new(held)), ty: Type::Any, span };
            return Ok(any::hold(local, x, chosen));
        }
        let Type::Optional(inner) = x.ty else {
            return fail(format!("'??' needs a value that may be nil on the left, got {}", x.ty.name()), a.span);
        };
        let inner = *inner;
        let literal = matches!(
            b.kind,
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::List(_) | ExprKind::Map(_) | ExprKind::Neg(_)
        );
        let y = if literal || matches!(b.kind, ExprKind::Nil) {
            self.value_as(fr, b, if matches!(b.kind, ExprKind::Nil) { x.ty } else { inner })?
        } else {
            self.value(fr, b)?
        };
        let ty = if y.ty == x.ty { x.ty } else { inner };
        let y = coerce(y, ty, b.span)?;
        // text from a variable is copied: the result always has the same owner
        let text = |v: TExpr| match v.ty.inner() {
            Type::String if is_place(&v) && v.ty == Type::String => owned(v),
            Type::String if is_place(&v) => TExpr { span, ty: v.ty, kind: TKind::CloneOpt(Box::new(v)) },
            _ => v,
        };
        let (x, y) = (text(x), text(y));
        Ok(TExpr { kind: TKind::Coalesce(Box::new(x), Box::new(y)), ty, span })
    }

    fn value(&mut self, fr: &mut Frame, e: &Expr) -> R<TExpr> {
        let t = self.expr(fr, e)?;
        if t.ty.is_shared() && is_place(&t) {
            let (ty, span) = (t.ty, t.span);
            return Ok(TExpr { kind: TKind::CloneOpt(Box::new(t)), ty, span });
        }
        // a copyable `T?` is read as a copy; the text of a global too
        if let Type::Optional(inner) = t.ty {
            if is_place(&t) && (!inner.is_owned() || matches!(inner, Type::Fn(_)) || (*inner == Type::String && global_root(&t))) {
                let (ty, span) = (t.ty, t.span);
                return Ok(TExpr { kind: TKind::CloneOpt(Box::new(t)), ty, span });
            }
        }
        if t.ty == Type::Unit {
            let what = if matches!(t.kind, TKind::Recv(_)) { "this task gives" } else { "this call returns" };
            return fail(format!("{what} no value"), e.span);
        }
        if t.ty.keeps_task() {
            return Err(no_place(format!("{} cannot have the handle of a task", t.ty.name()), e.span));
        }
        if t.ty == Type::Fallible(&Type::Any) {
            // in one variable, as in Fogu 0.8: the value or the error
            let span = t.span;
            return Ok(TExpr { kind: TKind::ToAny(Box::new(t)), ty: Type::Any, span });
        }
        not_fallible(&t)?;
        Ok(t)
    }

    fn binary(&mut self, op: BinOp, a: TExpr, b: TExpr, span: Span) -> R<TExpr> {
        use BinOp::*;
        use Type::*;
        // bytes are compared by what they have, also through a reference
        let [a, b] = [a, b].map(|x| if x.ty.inner_ref() == Bytes { self.follow(x) } else { x });
        if a.ty == Any || b.ty == Any {
            return any::binary(op, a, b, span);
        }
        let mismatch = || {
            fail(
                format!("operator '{}' not applicable between '{}' and '{}'", op.symbol(), a.ty.name(), b.ty.name()),
                span,
            )
        };
        if matches!(a.ty, Optional(_)) || matches!(b.ty, Optional(_)) {
            let other = match (&a.kind, &b.kind) {
                (TKind::Nil, _) => b,
                (_, TKind::Nil) => a,
                _ => return fail("a value that may be nil can only be compared with nil: check it or use '??'", span),
            };
            if !matches!(op, Eq | Ne) {
                return fail("a value that may be nil can only be compared with nil: check it or use '??'", span);
            }
            let some = TExpr { kind: TKind::IsSome(Box::new(other)), ty: Bool, span };
            return Ok(match op {
                Ne => some,
                _ => TExpr { kind: TKind::Not(Box::new(some)), ty: Bool, span },
            });
        }
        if a.ty == Error || b.ty == Error {
            let other = match (&a.kind, &b.kind) {
                (TKind::Nil, _) => b,
                (_, TKind::Nil) => a,
                _ => return fail("an error can only be compared with nil", span),
            };
            if !matches!(op, Eq | Ne) || other.ty != Error {
                return fail("an error can only be compared with nil", span);
            }
            let some = TExpr { kind: TKind::IsSome(Box::new(other)), ty: Bool, span };
            return Ok(match op {
                Ne => some,
                _ => TExpr { kind: TKind::Not(Box::new(some)), ty: Bool, span },
            });
        }
        if a.ty.members().is_some() || b.ty.members().is_some() {
            return union_binary(op, a, b, span);
        }
        if [a.ty, b.ty].iter().any(|t| t.is_shared() || matches!(t, Type::Task(_))) {
            return mismatch();
        }
        if matches!(a.ty, Type::Ref(..)) || matches!(b.ty, Type::Ref(..)) {
            return mismatch_refs(op, a.ty, b.ty, span);
        }
        if let (Type::Ptr(_, x), Type::Ptr(_, y)) = (a.ty, b.ty) {
            if x == y && matches!(op, Eq | Ne) {
                return Ok(TExpr { kind: TKind::Binary(op, Box::new(a), Box::new(b)), ty: Bool, span });
            }
        }
        if matches!(a.ty, Type::Ptr(..)) || matches!(b.ty, Type::Ptr(..)) {
            return fail(format!("operator '{}' not applicable between '{}' and '{}'", op.symbol(), a.ty.name(), b.ty.name()), span);
        }
        if a.ty.is_text() && b.ty.is_text() {
            let ty = match op {
                Add => Type::String,
                Eq | Ne | Lt | Le | Gt | Ge => Bool,
                _ => return mismatch(),
            };
            return Ok(TExpr { kind: TKind::Binary(op, Box::new(a), Box::new(b)), ty, span });
        }
        if a.ty == Duration || b.ty == Duration {
            return durations(op, a, b, span);
        }
        if matches!(op, Shl | Shr) && a.ty.is_int() && b.ty.is_int() {
            let ty = a.ty;
            // the places are a number of their own: `1u8 << n` does not ask for a `u8`
            let by = if b.ty == Int { b } else { TExpr { kind: TKind::Convert(Box::new(b)), ty: Int, span } };
            return Ok(TExpr { kind: TKind::Binary(op, Box::new(a), Box::new(by)), ty, span });
        }
        let common = match (a.ty, b.ty) {
            (x, y) if x == y => x,
            (Unknown, y) => y,
            (x, Unknown) => x,
            (x, y) if (x.is_number() || x == Char) && (y.is_number() || y == Char) => {
                return Err(Diagnostic::new(
                    format!("operator '{}' not applicable between '{}' and '{}'", op.symbol(), x.name(), y.name()),
                    span,
                )
                .with_note("there are no implicit number conversions: convert one side, e.g. int(x) or u8(x)"));
            }
            _ => return mismatch(),
        };
        let (ok, result) = match op {
            Add => (common.is_number() || common.is_text(), if common.is_text() { String } else { common }),
            Sub | Mul | Div | Rem | Pow => (common.is_number(), common),
            BitAnd | BitOr | BitXor | Shl | Shr => (common.is_int(), common),
            Lt | Le | Gt | Ge => (common.is_number() || common.is_text() || common == Char, Bool),
            Eq | Ne => (!common.is_compound() || common == Bytes, Bool),
            And | Or => (common == Bool, Bool),
            Coalesce => unreachable!("'??' is checked apart"),
        };
        if !ok && common != Unknown {
            return mismatch();
        }
        let a = coerce(a, common, span)?;
        let b = coerce(b, common, span)?;
        Ok(TExpr { kind: TKind::Binary(op, Box::new(a), Box::new(b)), ty: result, span })
    }

    /// Type pointed to by `p`; writing requires `mut`, and pointers require `unsafe`.
    fn pointee(&mut self, fr: &Frame, p: &TExpr, write: bool, span: Span) -> R<Type> {
        let (mutable, to, raw) = match p.ty {
            Type::Ref(m, t) => (m, *t, false),
            Type::Ptr(m, t) => (m, *t, true),
            Type::Unknown => return Ok(Type::Unknown),
            t => return fail(format!("'*' needs a reference or a pointer, got {}", t.name()), span),
        };
        if raw && fr.unsafe_depth == 0 {
            return fail("dereferencing a raw pointer is only allowed inside 'unsafe { }'", span);
        }
        if write && !mutable {
            return fail(format!("cannot assign through {}", p.ty.name()), span);
        }
        Ok(to)
    }

    /// What a field, an index or a method is taken from. A temporary goes to a hidden local, which
    /// `binds` keeps for `release`: `f()?.size`, `a.b().c()`.
    fn object(&mut self, fr: &mut Frame, e: &Expr, binds: &mut Vec<(usize, TExpr)>) -> R<TExpr> {
        let v = match &e.kind {
            ExprKind::Field(object, field) => self.field_of(fr, object, field, e.span, binds)?,
            ExprKind::Index(object, index) => self.index_of(fr, object, index, e.span, binds)?,
            _ => self.value(fr, e)?,
        };
        let holds = matches!(v.ty, Type::Struct(..) | Type::Map(..) | Type::Error) || v.ty.element().is_some();
        if !holds || is_place(&v) {
            return Ok(v);
        }
        let (local, ty, span) = (fr.locals.len(), v.ty, v.span);
        fr.locals.push(("$temporary".into(), ty));
        binds.push((local, v));
        Ok(TExpr { kind: TKind::Load(Place::Local(local)), ty, span })
    }

    /// The value of an expression that used the temporaries in `binds`, which end here.
    fn release(&self, v: TExpr, binds: Vec<(usize, TExpr)>) -> R<TExpr> {
        if binds.is_empty() {
            return Ok(v);
        }
        let span = v.span;
        let mut v = v;
        // the text of an error is inside it
        if is_place(&v) || matches!(v.kind, TKind::ErrorMessage(_) | TKind::ErrorCode(_)) {
            // the part ends with the whole: what is left is a copy
            v = match v.ty {
                t if t.is_text() => owned(v),
                t if t.is_shared() => TExpr { ty: v.ty, kind: TKind::CloneOpt(Box::new(v)), span },
                Type::Optional(t) if !t.is_owned() || *t == Type::String || matches!(t, Type::Fn(_)) => {
                    TExpr { ty: v.ty, kind: TKind::CloneOpt(Box::new(v)), span }
                }
                t if t.is_compound() || t.is_owned() => {
                    return fail(format!("this {} belongs to a temporary value: bind that value to a variable before using it", t.name()), span)
                }
                _ => v,
            };
        }
        for (local, value) in binds.into_iter().rev() {
            v = TExpr { ty: v.ty, kind: TKind::Bind(local, Box::new(value), Box::new(v)), span };
        }
        Ok(v)
    }

    fn field_of(&mut self, fr: &mut Frame, object: &Expr, field: &str, span: Span, binds: &mut Vec<(usize, TExpr)>) -> R<TExpr> {
        self.in_contract(fr, object, field, span)?;
        let obj = self.object(fr, object, binds)?;
        if obj.ty == Type::Any {
            return Ok(any::field(obj, field, span));
        }
        if matches!(obj.ty.inner_ref(), Type::Map(..)) {
            let (obj, key, value) = self.as_indexable(obj, object.span)?;
            let name = self.value_as(fr, &Expr { kind: ExprKind::Str(field.to_string()), span }, key)?;
            return Ok(TExpr { kind: TKind::Index(Box::new(obj), Box::new(name)), ty: value, span });
        }
        if obj.ty == Type::Error {
            // a function may replace the error of a global while its text is in use: a copy
            let shared = global_root(&obj);
            let kind = match field {
                "code" => TKind::ErrorCode(Box::new(obj)),
                "message" => TKind::ErrorMessage(Box::new(obj)),
                _ => return fail("an error only has '.message' and '.code'", span),
            };
            let text = TExpr { kind, ty: Type::Str, span };
            return Ok(if shared { owned(text) } else { text });
        }
        if let Type::Chan(Type::Named(..)) = obj.ty.inner_ref() {
            return self.shared_field(obj, field, span);
        }
        if obj.ty == Type::Duration {
            return duration_field(obj, field, span);
        }
        let (obj, id) = self.as_struct(obj, object.span)?;
        let (index, ty) = self.field(id, field, span)?;
        Ok(TExpr { kind: TKind::Field(Box::new(obj), index), ty, span })
    }

    fn index_of(&mut self, fr: &mut Frame, object: &Expr, index: &Expr, span: Span, binds: &mut Vec<(usize, TExpr)>) -> R<TExpr> {
        let obj = self.object(fr, object, binds)?;
        if obj.ty == Type::Any {
            let at = self.value_as(fr, index, Type::Any)?;
            return Ok(any::any_call("index", vec![obj, at], Type::Any, span));
        }
        let (obj, key, elem) = self.as_indexable(obj, object.span)?;
        let at = self.value_as(fr, index, key)?;
        Ok(TExpr { kind: TKind::Index(Box::new(obj), Box::new(at)), ty: elem, span })
    }

    /// A method of a text or a list: a function of `fogu:prelude`, whose names start with `kind`.
    /// `None` if there is no such method.
    fn prelude(&mut self, fr: &mut Frame, kind: &str, this: TExpr, name: &str, args: &[Expr], span: Span) -> Option<R<TExpr>> {
        let module = self.prog.prelude?;
        let named = |suffix: &str| {
            let name = format!("{kind}_{name}{suffix}$m{module}");
            self.prog.functions.iter().position(|f| f.name == name)
        };
        let (first, second) = (named("")?, named("_to"));
        let takes = |i: usize| self.prog.functions[i].params.len() - 1;
        let f = [Some(first), second].into_iter().flatten().find(|&i| takes(i) == args.len());
        let Some(f) = f else {
            let or = second.map_or(String::new(), |i| format!(" or {}", takes(i)));
            return Some(fail(format!("'{name}' takes {}{or} argument(s), got {}", takes(first), args.len()), span));
        };
        Some(self.user_call(fr, f, vec![this], args, span))
    }

    fn text_method(&mut self, fr: &mut Frame, obj: TExpr, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        let obj = coerce(self.follow(obj), Type::Str, span)?;
        if name == "len" && args.is_empty() {
            return Ok(TExpr { kind: TKind::Len(Box::new(obj)), ty: Type::Int, span });
        }
        if let Some(call) = self.prelude(fr, "text", obj, name, args, span) {
            return call;
        }
        unknown_method("a text has", name, span)
    }

    /// Object of a field or method access; a reference is followed.
    fn as_struct(&self, e: TExpr, span: Span) -> R<(TExpr, u32)> {
        match e.ty {
            Type::Struct(id, _) if is_place(&e) => Ok((e, id)),
            Type::Struct(..) => fail("bind the new struct to a variable before using it", span),
            Type::Optional(_) => fail("this value may be nil: check it with 'if x != nil' first", span),
            Type::Ref(_, t) => match *t {
                Type::Struct(id, _) => {
                    let ty = *t;
                    Ok((TExpr { kind: TKind::Deref(Box::new(e)), ty, span }, id))
                }
                other => fail(format!("{} has no fields or methods", other.name()), span),
            },
            t => fail(format!("{} has no fields or methods yet", t.name()), span),
        }
    }

    /// List or array (following a reference) and the type of the elements.
    fn as_list(&self, e: TExpr, span: Span) -> R<(TExpr, Type)> {
        let e = match e.ty {
            Type::Ref(_, t) if t.element().is_some() => {
                let ty = *t;
                TExpr { kind: TKind::Deref(Box::new(e)), ty, span }
            }
            _ => e,
        };
        match e.ty.element() {
            Some(t) if is_place(&e) => Ok((e, t)),
            Some(_) => fail("bind the new list to a variable before using it", span),
            None => fail(format!("{} cannot be indexed", e.ty.name()), span),
        }
    }

    /// List, array or map: the object, the type required of the index and that of the values.
    fn as_indexable(&self, e: TExpr, span: Span) -> R<(TExpr, Type, Type)> {
        let target = match e.ty {
            Type::Ref(_, t) => *t,
            t => t,
        };
        if let Type::Map(k, v) = target {
            let e = self.follow(e);
            if !is_place(&e) {
                return fail("bind the new map to a variable before using it", span);
            }
            // a lookup only borrows the key
            let key = if *k == Type::String { Type::Str } else { *k };
            return Ok((e, key, *v));
        }
        let (e, t) = self.as_list(e, span)?;
        Ok((e, Type::Int, t))
    }

    /// What `print` shows, as text.
    fn text_from(&self, e: TExpr, span: Span) -> R<TExpr> {
        let e = self.follow(e);
        if !printable(e.ty) {
            return fail(format!("a template does not take {}", e.ty.name()), span);
        }
        Ok(owned(e))
    }

    /// Follows a reference.
    fn follow(&self, e: TExpr) -> TExpr {
        match e.ty {
            Type::Ref(_, t) => {
                let span = e.span;
                TExpr { kind: TKind::Deref(Box::new(e)), ty: *t, span }
            }
            _ => e,
        }
    }

    fn map_method(&mut self, fr: &mut Frame, object: &Expr, obj: TExpr, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        let ty = obj.ty;
        let (obj, key, value) = self.as_indexable(obj, object.span)?;
        let Type::Map(k, _) = obj.ty else { unreachable!() };
        if name == "clone" && args.is_empty() {
            return Ok(copy_of(obj));
        }
        let want = match name {
            "get" => 2,
            "has" | "remove" => 1,
            "keys" | "values" | "len" => 0,
            _ if matches!(value.inner(), Type::Fn(_)) => {
                // `actions.save(x)`
                let at = TExpr { kind: TKind::Str(name.to_string()), ty: Type::Str, span };
                let f = TExpr { kind: TKind::Index(Box::new(obj), Box::new(at)), ty: value, span };
                return self.call_value(fr, name, f, args, span);
            }
            _ => {
                if let Some(call) = self.dynamic_method(fr, &obj, name, args, span) {
                    return call;
                }
                return fail(format!("{} has no method '{name}'", obj.ty.name()), span);
            }
        };
        if args.len() != want {
            let hint = if name == "get" { " (the key and a default value)" } else { "" };
            return fail(format!("'{name}' takes {want} argument(s){hint}, got {}", args.len()), span);
        }
        if name == "remove" {
            if matches!(ty, Type::Ref(false, _)) {
                return Err(read_only("remove", object, span));
            }
            if !matches!(ty, Type::Ref(..)) {
                self.writable(fr, object)?;
            }
        }
        if (value.is_compound() || matches!(value, Type::Optional(_)) || value.members().is_some()) && matches!(name, "get" | "values") {
            return fail(format!("'{name}' cannot copy a {}: use m[key] with '&'", value.name()), span);
        }
        let obj = Box::new(obj);
        let (kind, ret) = match name {
            "len" => (TKind::Len(obj), Type::Int),
            "has" => (TKind::Contains(obj, Box::new(self.value_as(fr, &args[0], key)?)), Type::Bool),
            "remove" => (TKind::Remove(obj, Box::new(self.value_as(fr, &args[0], key)?)), Type::Bool),
            "keys" => (TKind::Keys(obj), Type::List(k)),
            "values" => (TKind::Values(obj), Type::List(intern(value))),
            _ => {
                let at = self.value_as(fr, &args[0], key)?;
                let want = if value == Type::String { Type::Str } else { value };
                let other = self.value_as(fr, &args[1], want)?;
                (TKind::MapGet(obj, Box::new(at), Box::new(other)), value)
            }
        };
        Ok(TExpr { kind, ty: ret, span })
    }

    fn list_method(&mut self, fr: &mut Frame, object: &Expr, obj: TExpr, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        let ty = obj.ty;
        let (obj, elem) = self.as_list(obj, object.span)?;
        if name == "clone" && args.is_empty() {
            return Ok(copy_of(obj));
        }
        if WITH_FUNCTION.contains(&name) {
            return self.list_with(fr, obj, elem, name, args, span);
        }
        if matches!(name, "contains" | "index_of") && elem == Type::Any && args.len() == 1 {
            // as those of an `any`: the argument's `equals`, until one is equal
            let x = self.value_as(fr, &args[0], Type::Any)?;
            let (call, ret) = if name == "contains" { ("list_contains", Type::Bool) } else { ("list_index_of", Type::Int) };
            return Ok(any::any_call(call, vec![obj, x], ret, span));
        }
        if matches!(name, "contains" | "index_of") && elem.is_compound() {
            // a list literal without a type is an `any`, as in 0.8.9, whose elements' `equals` is called
            return fail(
                format!(
                    "'{name}' of a {} needs '==' of its elements, which {} does not have: leave the list without a written type, so that it is an any and calls their 'equals'",
                    obj.ty.name(),
                    elem.name()
                ),
                span,
            );
        }
        let want = match name {
            "push" | "contains" => 1,
            "pop" | "len" => 0,
            _ if super::stdlib::METHODS.contains(&name) => {
                let place = obj.clone();
                let this = self.address_of(fr, place, false)?;
                let kind = if elem == Type::String && matches!(name, "first" | "last") { "texts" } else { "list" };
                match self.prelude(fr, kind, this, name, args, span) {
                    Some(call) if name == "index_of" => {
                        let list = texts(obj.ty);
                        return call.map_err(|e| e.with_note(format!("'index_of' on a {list} looks for {}: a list without a written type takes any value", texts(elem))));
                    }
                    Some(call) => return call,
                    None => return fail(format!("{} has no method '{name}'", obj.ty.name()), span),
                }
            }
            _ => {
                return fail(format!("{} has no method '{name}'", obj.ty.name()), span);
            }
        };
        if args.len() != want {
            return fail(format!("'{name}' takes {want} argument(s), got {}", args.len()), span);
        }
        if name == "contains" && matches!(elem, Type::Optional(_)) {
            return fail("'contains' does not take a list of values that may be nil", span);
        }
        if matches!(name, "push" | "pop") {
            if matches!(obj.ty, Type::Array(..)) {
                return fail("an array has a fixed length: use a list to push or pop", span);
            }
            if matches!(ty, Type::Ref(false, _)) {
                return Err(read_only(name, object, span));
            }
            if !matches!(ty, Type::Ref(..)) {
                self.writable(fr, object)?;
            }
        }
        let (whole, obj) = (obj.ty, Box::new(obj));
        let (kind, ret) = match name {
            "push" => (TKind::Push(obj, Box::new(self.value_as(fr, &args[0], elem).map_err(|e| holds(e, whole))?)), Type::Unit),
            "pop" => (TKind::Pop(obj), elem),
            "len" => (TKind::Len(obj), Type::Int),
            _ => {
                let v = if elem == Type::String {
                    let v = self.value(fr, &args[0])?;
                    coerce(v, Type::Str, args[0].span)
                } else {
                    self.value_as(fr, &args[0], elem)
                };
                // another kind of value: a list without a type is an `any`, whose `contains` says false, as 0.8.9
                let list = texts(obj.ty);
                let v = v.map_err(|e| e.with_note(format!("'contains' on a {list} looks for {}: a list without a written type takes any value", texts(elem))))?;
                (TKind::Contains(obj, Box::new(v)), Type::Bool)
            }
        };
        Ok(TExpr { kind, ty: ret, span })
    }

    /// `bytes(5)`: zeros; `bytes("68c3", "hex")`: what the text says, or an error; otherwise a copy.
    fn make_bytes(&mut self, fr: &mut Frame, args: &[Expr], span: Span) -> R<TExpr> {
        let (what, encoding) = match args {
            [what] => (what, None),
            [what, _] => (what, Some(&args[1..])),
            _ => return fail(format!("'bytes' takes a value and, for text, its encoding, got {} argument(s)", args.len()), span),
        };
        let v = self.value(fr, what)?;
        let v = self.follow(v);
        if let Some(encoding) = encoding {
            if !v.ty.is_text() {
                return fail(format!("only text has an encoding, got {}", v.ty.name()), what.span);
            }
            return self.prelude(fr, "bytes", borrow(v), "decode", encoding, span).expect("loaded: the program has 'bytes('");
        }
        if v.ty.is_int() {
            let n = if v.ty == Type::Int { v } else { TExpr { kind: TKind::Convert(Box::new(v)), ty: Type::Int, span } };
            return Ok(TExpr { kind: TKind::Convert(Box::new(n)), ty: Type::Bytes, span });
        }
        Ok(TExpr { span, ..to_bytes(v)? })
    }

    /// An argument of the standard library that is `&bytes`: also text, a list of integers or one byte.
    fn bytes_argument(&mut self, fr: &mut Frame, e: &Expr) -> R<TExpr> {
        let v = self.value(fr, e)?;
        let v = self.follow(v);
        let v = match v.ty {
            Type::Bytes if global_root(&v) => copy_of(v),
            Type::Bytes => v,
            t if t.is_int() => {
                let list = TExpr { kind: TKind::ListNew(vec![v]), ty: Type::List(intern(t)), span: e.span };
                to_bytes(list)?
            }
            _ => to_bytes(v)?,
        };
        self.address_of(fr, v, false)
    }

    fn bytes_method(&mut self, fr: &mut Frame, object: &Expr, obj: TExpr, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        let ty = obj.ty;
        let obj = self.follow(obj);
        match (name, args) {
            ("len", []) => return Ok(TExpr { kind: TKind::Len(Box::new(obj)), ty: Type::Int, span }),
            ("clone", []) => return Ok(copy_of(obj)),
            _ => {}
        }
        let changes = changes_bytes(name);
        if changes {
            match ty {
                Type::Ref(true, _) => {}
                Type::Ref(..) => {
                    return Err(read_only(name, object, span));
                }
                _ => self.writable(fr, object)?,
            }
        }
        if let ("push" | "append", [arg]) = (name, args) {
            let v = match name {
                "append" => self.bytes_argument(fr, arg)?,
                _ => {
                    let v = self.value(fr, arg)?;
                    match v.ty {
                        Type::Sized(_) => TExpr { kind: TKind::Convert(Box::new(v)), ty: Type::Int, span },
                        _ => coerce(v, Type::Int, arg.span)?,
                    }
                }
            };
            return Ok(TExpr { kind: TKind::Push(Box::new(obj), Box::new(v)), ty: Type::Unit, span });
        }
        if matches!(name, "push" | "append") {
            return fail(format!("'{name}' takes 1 argument(s), got {}", args.len()), span);
        }
        let obj = if global_root(&obj) && !changes { copy_of(obj) } else { obj };
        let this = self.address_of(fr, obj, changes)?;
        if name != "decode" {
            if let Some(call) = self.prelude(fr, "bytes", this, name, args, span) {
                return call;
            }
        }
        unknown_method("bytes have", name, span)
    }

    /// `sleep(5s)`: the time that the standard library takes, in a parameter `ms`, is in milliseconds.
    fn milliseconds(&mut self, fr: &mut Frame, e: &Expr) -> R<TExpr> {
        let v = self.value(fr, e)?;
        if v.ty == Type::Duration { duration_field(v, "ms", e.span) } else { coerce(v, Type::Int, e.span) }
    }

    fn is_standard(&self, at: Span) -> bool {
        self.prog.standard.iter().any(|s| s.start <= at.start && at.start <= s.end)
    }

    /// The methods of a list that take a function. It receives each element as `for x in l` gives it.
    fn list_with(&mut self, fr: &mut Frame, list: TExpr, elem: Type, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        let takes = match name {
            "reduce" => 2,
            "sort" => args.len().min(1),
            _ => 1,
        };
        if args.len() != takes {
            let takes = if name == "sort" { "0 or 1".to_string() } else { takes.to_string() };
            return fail(format!("'{name}' takes {takes} argument(s), got {}", args.len()), span);
        }
        if name == "find" && matches!(elem, Type::Optional(_)) {
            return fail("'find' does not take a list of values that may be nil: use 'find_index'", span);
        }
        if name == "sort" && args.is_empty() && !(elem.is_number() || elem.is_text() || matches!(elem, Type::Char | Type::Duration)) {
            return fail(format!("how is a {} compared? write it: l.sort((a, b) => a.x - b.x)", elem.name()), span);
        }
        let item = viewed(elem);
        let mut values = vec![self.address_of(fr, list, false)?];
        let mut initial = None;
        let wants = match name {
            "reduce" => {
                let v = self.value(fr, &args[1])?;
                let v = match v.ty {
                    Type::Str => owned(v),
                    Type::String if is_place(&v) => owned(v),
                    Type::Ref(..) | Type::Ptr(..) | Type::Error => return fail(format!("'reduce' cannot start with a {}", v.ty.name()), args[1].span),
                    _ => v,
                };
                let ty = v.ty;
                initial = Some(v);
                FnType { params: vec![ty, item], ret: ty }
            }
            // `int`, or any other number: `a.price - b.price`
            "sort" => FnType { params: vec![item, item], ret: Type::Unknown },
            "map" => FnType { params: vec![item], ret: Type::Unknown },
            "each" => FnType { params: vec![item], ret: Type::Unit },
            _ => FnType { params: vec![item], ret: Type::Bool },
        };
        if let Some(f) = args.first() {
            let given = f.span;
            let f = self.callback(fr, f, &wants, name)?;
            if let ("sort", Type::Fn(own)) = (name, f.ty) {
                if !own.ret.is_number() && own.ret != Type::Any {
                    let wanted = Type::Fn(Box::leak(Box::new(FnType { ret: Type::Int, ..wants })));
                    return fail(format!("type mismatch: expected {}, got {}", wanted.name(), f.ty.name()), given);
                }
            }
            values.push(f);
        }
        values.extend(initial);
        let module = self.prog.prelude.expect("loaded: the name is in METHODS");
        let suffix = match name {
            "sort" if !args.is_empty() => "_by",
            "sort" if elem.is_float() => "_floats",
            "sort" if elem.is_text() => "_texts",
            "sort" if matches!(elem, Type::Sized(IntKind::U64 | IntKind::Usize)) => "_unsigned",
            _ => "",
        };
        let function = format!("list_{name}{suffix}$m{module}");
        let idx = self.prog.functions.iter().position(|f| f.name == function).expect("it is in the prelude");
        let (id, ret) = self.instantiate(idx, values.iter().map(|v| v.ty).collect(), span)?;
        Ok(TExpr { kind: TKind::Call(id, values), ty: ret, span })
    }

    /// The function that a method of a list calls before it returns.
    fn callback(&mut self, fr: &mut Frame, e: &Expr, want: &FnType, method: &str) -> R<TExpr> {
        let f = match &e.kind {
            ExprKind::Lambda(l) => self.lambda(fr, l, Some(want), true, e.span)?,
            ExprKind::Var(n) => match self.named_function(fr, n) {
                Some(idx) => self.function_value(idx, Some(want), e.span)?,
                None => self.value(fr, e)?,
            },
            _ => self.value(fr, e)?,
        };
        let f = self.follow(f);
        let f = match f.ty {
            // the answer of a dynamic function is an `any` too
            Type::Any | Type::Fn(_) => {
                let ret = if want.ret == Type::Unknown { if let Type::Fn(own) = f.ty { own.ret } else { Type::Any } } else { want.ret };
                let wanted = Type::Fn(Box::leak(Box::new(FnType { params: want.params.clone(), ret })));
                if f.ty == Type::Any { any::from_any(f, wanted, e.span)? } else { any::adapted(&f, wanted, e.span).unwrap_or(Ok(f))? }
            }
            _ => f,
        };
        let Type::Fn(own) = f.ty else {
            return fail(format!("'{method}' takes a function, got {}", f.ty.name()), e.span);
        };
        if own.params != want.params || (want.ret != Type::Unknown && own.ret != want.ret) {
            let wanted = Type::Fn(Box::leak(Box::new(want.clone())));
            let wanted = wanted.name().replace(": unknown", "");
            return fail(format!("type mismatch: expected {wanted}, got {}", f.ty.name()), e.span);
        }
        if want.ret == Type::Unknown {
            match own.ret {
                Type::Unit => return fail(format!("the function of '{method}' returns nothing: use 'each'"), e.span),
                Type::Fallible(_) => return fail(format!("the function of '{method}' cannot return an error: use 'for'"), e.span),
                Type::Error | Type::Ptr(..) => return fail(format!("a list cannot have a {}", own.ret.name()), e.span),
                _ => {}
            }
        }
        Ok(f)
    }

    /// What only the functions of the prelude can call; they are written for any type of element.
    fn intrinsic(&mut self, fr: &mut Frame, name: &str, args: &[Expr], span: Span) -> Option<R<TExpr>> {
        let ([arg], true) = (args, self.is_standard(span)) else { return None };
        Some(match name {
            // an empty list for what the function `f` returns, or like the list `f`
            "fogu_list_like" => self.value(fr, arg).map(|v| {
                let elem = match v.ty.inner_ref() {
                    Type::Fn(f) => f.ret,
                    t => t.element().expect("the prelude gives a list or a function"),
                };
                let elem = if elem == Type::Str { Type::String } else { elem };
                TExpr { kind: TKind::ListNew(Vec::new()), ty: Type::List(intern(elem)), span }
            }),
            // is this number, of any type, above zero? A NaN is not
            "fogu_positive" => self.value(fr, arg).and_then(|v| {
                let kind = if v.ty.is_float() { TKind::Float(0.0) } else { TKind::Int(0) };
                let ty = if v.ty == Type::Any { Type::Int } else { v.ty };
                self.binary(BinOp::Gt, v, TExpr { kind, ty, span }, span)
            }),
            // an element as `for x in l` gives it
            "fogu_view" => self.expr(fr, arg).and_then(|v| match viewed(v.ty) {
                Type::Ref(..) => self.address_of(fr, v, false),
                Type::Str => Ok(TExpr { ty: Type::Str, ..v }),
                ty if ty.is_owned() => Ok(TExpr { kind: TKind::CloneOpt(Box::new(v)), ty, span }),
                _ => Ok(v),
            }),
            // what the native functions receive and give: the bytes stay with their owner, and what is
            // given is new
            "fogu_handle" => self.expr(fr, arg).map(|v| TExpr { kind: TKind::Convert(Box::new(self.follow(v))), ty: HANDLE, span }),
            // an empty channel for one value like this
            "fogu_channel" => self.expr(fr, arg).map(|v| {
                let one = TExpr { kind: TKind::Int(1), ty: Type::Int, span };
                TExpr { kind: TKind::MakeChan(Box::new(one)), ty: Type::Chan(intern(v.ty)), span }
            }),
            "fogu_own_any" => self.value_as(fr, arg, HANDLE).map(|v| TExpr { kind: TKind::Convert(Box::new(v)), ty: Type::Any, span }),
            "fogu_own" => self.value_as(fr, arg, HANDLE).map(|v| TExpr { kind: TKind::Convert(Box::new(v)), ty: Type::Bytes, span }),
            "fogu_copy" => self.expr(fr, arg).map(|v| copy_of(self.follow(v))),
            _ => return None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn for_in(
        &mut self,
        fr: &mut Frame,
        index: Option<&str>,
        var: &str,
        list: &Expr,
        body: &[Stmt],
        span: Span,
        out: &mut Vec<TStmt>,
    ) -> R<()> {
        fr.scopes.push(HashMap::new());
        let r = self.for_in_scoped(fr, index, var, list, body, span, out);
        let scope = fr.scopes.pop().unwrap();
        let mut keys: Vec<_> = scope.iter().filter(|(n, v)| n.starts_with("$at") && v.ty == Type::String).collect();
        keys.sort_by_key(|(n, _)| *n);
        if !keys.is_empty() {
            out.push(TStmt::Drop { places: keys.into_iter().map(|(_, v)| v.place).collect(), end: true });
        }
        r
    }

    /// `for w in text.split(",")`: no one else sees the list, and the loop can take the parts one by one. The function
    /// that prepares it, if there is one for this call.
    fn walks(&mut self, id: usize, span: Span) -> R<Option<usize>> {
        let Some(module) = self.prog.prelude else { return Ok(None) };
        let Some((idx, types)) = self.instances.iter().find(|(_, i)| **i == id).map(|(key, _)| key.clone()) else { return Ok(None) };
        let function = self.prog.functions.get(idx).and_then(|f| f.name.strip_prefix("text_"));
        let Some(function) = function.filter(|f| f.ends_with(&format!("$m{module}"))) else { return Ok(None) };
        let name = format!("parts_{function}");
        match self.prog.functions.iter().position(|f| f.name == name) {
            Some(idx) => Ok(Some(self.instantiate(idx, types, span)?.0)),
            None => Ok(None),
        }
    }

    /// `for x in g[i]`: each pass reads the list again, but which list it is, is decided once. Each index goes to
    /// a hidden local before the list is checked, so that a `?` in a later one frees the earlier ones.
    fn settle_indices(&mut self, fr: &mut Frame, e: &Expr, out: &mut Vec<TStmt>) -> R<Expr> {
        let boxed = |e| Box::new(e);
        let kind = match &e.kind {
            ExprKind::Field(o, field) => ExprKind::Field(boxed(self.settle_indices(fr, o, out)?), field.clone()),
            ExprKind::Deref(o) => ExprKind::Deref(boxed(self.settle_indices(fr, o, out)?)),
            ExprKind::Index(o, i) => {
                let o = boxed(self.settle_indices(fr, o, out)?);
                if matches!(i.kind, ExprKind::Int(_) | ExprKind::Str(_)) {
                    return Ok(Expr { kind: ExprKind::Index(o, i.clone()), span: e.span });
                }
                let value = copy_of(self.value(fr, i)?);
                let name = format!("$at{}", fr.locals.len());
                self.hidden(fr, &name, value, out);
                ExprKind::Index(o, boxed(Expr { kind: ExprKind::Var(name), span: i.span }))
            }
            _ => return Ok(e.clone()),
        };
        Ok(Expr { kind, span: e.span })
    }

    /// A variable without a name in the program, in the scope that is open.
    fn hidden(&self, fr: &mut Frame, name: &str, value: TExpr, out: &mut Vec<TStmt>) -> Place {
        let (place, ty) = (Place::Local(fr.locals.len()), value.ty);
        fr.locals.push((name.into(), ty));
        fr.scopes.last_mut().unwrap().insert(name.into(), Var { place, ty, mutable: false, decl: None, outer: false, constant: true });
        out.push(TStmt::Store(place, value));
        place
    }

    /// A negative index counts from the end that the list has before the loop. One that is out of bounds stays
    /// as it is, for its error.
    fn settle_ends(&self, fr: &mut Frame, e: &mut TExpr, out: &mut Vec<TStmt>) {
        match &mut e.kind {
            TKind::Field(o, _) | TKind::FieldAddr(o, _) | TKind::Deref(o) => self.settle_ends(fr, o, out),
            TKind::Index(o, i) | TKind::IndexAddr(o, i) => {
                self.settle_ends(fr, o, out);
                let list = if let Type::Ref(_, t) = o.ty { *t } else { o.ty };
                if matches!(list, Type::Map(..)) || i.ty != Type::Int || matches!(i.kind, TKind::Int(n) if n >= 0) {
                    return;
                }
                let span = i.span;
                let new = |kind, ty| TExpr { kind, ty, span };
                let binary = |op, a: &TExpr, b: &TExpr, ty| new(TKind::Binary(op, Box::new(a.clone()), Box::new(b.clone())), ty);
                let zero = new(TKind::Int(0), Type::Int);
                let length = new(TKind::Len(o.clone()), Type::Int);
                let from_end = binary(BinOp::Add, i, &length, Type::Int);
                let negative = binary(BinOp::Lt, i, &zero, Type::Bool);
                let inside = binary(BinOp::Ge, &from_end, &zero, Type::Bool);
                let counts = binary(BinOp::And, &negative, &inside, Type::Bool);
                let at = new(TKind::Ternary(Box::new(counts), Box::new(from_end), i.clone()), Type::Int);
                let name = format!("$at{}", fr.locals.len());
                let place = self.hidden(fr, &name, at, out);
                **i = new(TKind::Load(place), Type::Int);
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn for_in_scoped(
        &mut self,
        fr: &mut Frame,
        index: Option<&str>,
        var: &str,
        list: &Expr,
        body: &[Stmt],
        span: Span,
        out: &mut Vec<TStmt>,
    ) -> R<()> {
        let mut root = list;
        while let ExprKind::Field(o, _) | ExprKind::Deref(o) | ExprKind::Index(o, _) = &root.kind {
            root = o;
        }
        let settled = if matches!(root.kind, ExprKind::Var(_)) { Some(self.settle_indices(fr, list, out)?) } else { None };
        let list = settled.as_ref().unwrap_or(list);
        let mut l = self.value(fr, list)?;
        self.settle_ends(fr, &mut l, out);
        if matches!(l.ty, Type::Chan(_)) {
            let (l, element) = channel_of(l, span)?;
            if index.is_some() {
                return fail("'for' over a channel has a single variable", span);
            }
            return self.for_channel(fr, var, l, element, body, span, out);
        }
        // a temporary list lives in a hidden local until the end of the loop
        let mut temporaries = Vec::new();
        let mut hold = |fr: &mut Frame, name: &str, v: TExpr| {
            let (ty, place) = (v.ty, Place::Local(fr.locals.len()));
            fr.locals.push((name.into(), ty));
            fr.scopes.last_mut().unwrap().insert(name.into(), Var { place, ty, mutable: false, decl: None, outer: false, constant: false });
            out.push(TStmt::Store(place, v));
            temporaries.push(place);
            TExpr { kind: TKind::Load(place), ty, span }
        };
        if l.ty == Type::Any && index.is_none() {
            return self.for_any(fr, var, l, body, span, out);
        }
        let mut walk = false;
        // of an `any`, lists with what it has now: the values, and the positions or keys
        let mut keys = None;
        if l.ty == Type::Any {
            let list = |name, v| any::any_call(name, vec![v], Type::List(&Type::Any), span);
            l = match index {
                None => list("items", l),
                Some(_) => {
                    let whole = hold(fr, "$any", l);
                    keys = Some(hold(fr, "$keys", list("firsts", whole.clone())));
                    list("seconds", whole)
                }
            };
        }
        if !matches!(l.ty, Type::Ref(..)) && !is_place(&l) && l.ty.element().is_some() {
            if let TKind::Call(f, _) = &mut l.kind {
                if let Some(walks) = self.walks(*f, span)? {
                    *f = walks;
                    walk = true;
                }
            }
            l = hold(fr, "$list", l);
        }
        let is_map = matches!(l.ty, Type::Map(..)) || matches!(l.ty, Type::Ref(_, t) if matches!(*t, Type::Map(..)));
        let (l, key, elem) = self.as_indexable(l, list.span)?;
        let int = |kind| TExpr { kind, ty: Type::Int, span };
        let counter = Place::Local(fr.locals.len());
        fr.locals.push(("$for".into(), Type::Int));
        out.push(TStmt::Store(counter, int(TKind::Int(0))));
        // what the body adds is not visited, as in Fogu 0.8; it can also remove, so both lengths count
        let len = int(TKind::Len(Box::new(l.clone())));
        let first_len = Place::Local(fr.locals.len());
        fr.locals.push(("$length".into(), Type::Int));
        out.push(TStmt::Store(first_len, len.clone()));
        let test = |kind| TExpr { kind, ty: Type::Bool, span };
        let below = |n| test(TKind::Binary(BinOp::Lt, Box::new(int(TKind::Load(counter))), Box::new(n)));
        let mut cond = test(TKind::Binary(BinOp::And, Box::new(below(int(TKind::Load(first_len)))), Box::new(below(len))));
        if walk {
            let next = self.externs.iter().position(|f| f.name == "fogu_text_next").expect("in the prelude");
            let list = TExpr { kind: TKind::Convert(Box::new(l.clone())), ty: HANDLE, span };
            cond = test(TKind::Extern(next, vec![list]));
        }
        let next = int(TKind::Binary(BinOp::Add, Box::new(int(TKind::Load(counter))), Box::new(int(TKind::Int(1)))));

        fr.scopes.push(HashMap::new());
        let mut inner = Vec::new();
        let bind = |fr: &mut Frame, name: &str, value: TExpr, inner: &mut Vec<TStmt>| {
            if name != "_" {
                let ty = value.ty;
                let l = fr.locals.len();
                let place = Place::Local(l);
                fr.locals.push((name.to_string(), ty));
                if let Some((_, i)) = fr.coming.take_if(|(n, _)| n == name) {
                    fr.contracts.insert(l, i);
                }
                fr.scopes.last_mut().unwrap().insert(name.to_string(), Var { place, ty, mutable: false, decl: None, outer: false, constant: false });
                inner.push(TStmt::Store(place, value));
            }
        };
        // in a map `for k` walks the keys and `for k, v` the values too
        let at_key =
            TExpr { kind: TKind::KeyAt(Box::new(l.clone()), Box::new(int(TKind::Load(counter)))), ty: key, span };
        let (var, index) = match (is_map, index) {
            (false, i) => (var, i),
            (true, Some(k)) => (var, Some(k)),
            (true, None) => ("_", Some(var)),
        };
        if let Some(i) = index {
            let first = match is_map {
                false => match keys {
                    Some(keys) => {
                        let at = TKind::Index(Box::new(keys), Box::new(int(TKind::Load(counter))));
                        let at = TExpr { kind: at, ty: Type::Any, span };
                        TExpr { kind: TKind::CloneOpt(Box::new(at)), ty: Type::Any, span }
                    }
                    None => int(TKind::Load(counter)),
                },
                true if key == Type::Str && global_root(&l) => owned(at_key.clone()),
                true => at_key.clone(),
            };
            bind(fr, i, first, &mut inner);
        }
        if var != "_" {
            let position = if is_map { at_key } else { int(TKind::Load(counter)) };
            let kind = if walk { TKind::KeyAt } else { TKind::Index };
            let at = TExpr { kind: kind(Box::new(l.clone()), Box::new(position)), ty: elem, span };
            // owned elements are viewed, neither copied nor removed
            let item = if elem == Type::String {
                if global_root(&l) {
                    owned(at)
                } else {
                    TExpr { ty: Type::Str, ..at }
                }
            } else if elem.is_boxed_optional() || elem.is_shared() {
                TExpr { kind: TKind::CloneOpt(Box::new(at)), ty: elem, span }
            } else if elem.is_owned() {
                self.address_of(fr, at, false)?
            } else {
                at
            };
            bind(fr, var, item, &mut inner);
        }
        fr.loops.push(fr.scopes.len() - 1);
        let end = scoped(fr, fr.scopes.len() - 1);
        let rest = self.block(fr, body);
        fr.loops.pop();
        fr.scopes.pop();
        inner.extend(rest?);
        if !end.is_empty() {
            inner.push(TStmt::Drop { places: end, end: true });
        }
        out.push(TStmt::Loop { cond: Some(cond), body: inner, step: vec![TStmt::Store(counter, next)] });
        if !temporaries.is_empty() {
            out.push(TStmt::Drop { places: temporaries, end: true });
        }
        Ok(())
    }

    /// `for v in ch`: receives until the channel closes.
    #[allow(clippy::too_many_arguments)]
    /// `for v in x` of an `any`: a list with what a list, map, text or `bytes` has now, or, of a channel, what
    /// it receives until it is closed.
    fn for_any(&mut self, fr: &mut Frame, var: &str, whole: TExpr, body: &[Stmt], span: Span, out: &mut Vec<TStmt>) -> R<()> {
        let local = |fr: &mut Frame, name: &str, ty: Type| {
            let place = Place::Local(fr.locals.len());
            fr.locals.push((name.into(), ty));
            fr.scopes.last_mut().unwrap().insert(name.into(), Var { place, ty, mutable: false, decl: None, outer: false, constant: false });
            place
        };
        let load = |p, ty| TExpr { kind: TKind::Load(p), ty, span };
        let held = local(fr, "$any", Type::Any);
        out.push(TStmt::Store(held, any::any_call("iterable", vec![whole], Type::Any, span)));
        let counter = local(fr, "$for", Type::Int);
        out.push(TStmt::Store(counter, TExpr { kind: TKind::Int(0), ty: Type::Int, span }));

        fr.scopes.push(HashMap::new());
        let name = if var == "_" { "$item" } else { var };
        let item = local(fr, name, Type::Any);
        let next = any::any_call("next", vec![load(held, Type::Any), load(counter, Type::Int)], Type::Any, span);
        let ended = any::any_call("ended", vec![load(item, Type::Any)], Type::Bool, span);
        let mut inner = vec![TStmt::Store(item, next), TStmt::If(ended, vec![TStmt::Break], Vec::new())];
        fr.loops.push(fr.scopes.len() - 1);
        let end = scoped(fr, fr.scopes.len() - 1);
        let rest = self.block(fr, body);
        fr.loops.pop();
        fr.scopes.pop();
        inner.extend(rest?);
        inner.push(TStmt::Drop { places: end, end: true });
        let one = TExpr { kind: TKind::Int(1), ty: Type::Int, span };
        let step = TExpr { kind: TKind::Binary(BinOp::Add, Box::new(load(counter, Type::Int)), Box::new(one)), ty: Type::Int, span };
        out.push(TStmt::Loop { cond: None, body: inner, step: vec![TStmt::Assign(counter, step)] });
        out.push(TStmt::Drop { places: vec![held], end: true });
        Ok(())
    }

    fn for_channel(
        &mut self,
        fr: &mut Frame,
        var: &str,
        channel: TExpr,
        element: Type,
        body: &[Stmt],
        span: Span,
        out: &mut Vec<TStmt>,
    ) -> R<()> {
        let ty = channel.ty;
        let held = Place::Local(fr.locals.len());
        fr.locals.push(("$chan".into(), ty));
        fr.scopes.last_mut().unwrap().insert("$chan".into(), Var { place: held, ty, mutable: false, decl: None, outer: false, constant: false });
        out.push(TStmt::Store(held, channel));

        fr.scopes.push(HashMap::new());
        let item_ty = any::optional(element);
        let name = if var == "_" { "$item" } else { var };
        let slot = fr.locals.len();
        fr.locals.push((name.to_string(), item_ty));
        let item = Place::Local(slot);
        fr.scopes.last_mut().unwrap().insert(name.to_string(), Var { place: item, ty: item_ty, mutable: false, decl: None, outer: false, constant: false });
        fr.narrowed.insert(slot);
        let load = |p, ty| TExpr { kind: TKind::Load(p), ty, span };
        let receive = TExpr { kind: TKind::Recv(Box::new(load(held, ty))), ty: item_ty, span };
        let some = TExpr { kind: TKind::IsSome(Box::new(load(item, item_ty))), ty: Type::Bool, span };
        let closed = TExpr { kind: TKind::Not(Box::new(some)), ty: Type::Bool, span };
        let mut inner = vec![TStmt::Store(item, receive), TStmt::If(closed, vec![TStmt::Break], Vec::new())];
        fr.loops.push(fr.scopes.len() - 1);
        let end = scoped(fr, fr.scopes.len() - 1);
        let rest = self.block(fr, body);
        fr.loops.pop();
        fr.scopes.pop();
        inner.extend(rest?);
        inner.push(TStmt::Drop { places: end, end: true });
        out.push(TStmt::Loop { cond: None, body: inner, step: Vec::new() });
        out.push(TStmt::Drop { places: vec![held], end: true });
        Ok(())
    }

    fn field(&self, id: u32, name: &str, span: Span) -> R<(usize, Type)> {
        let st = &self.structs[id as usize];
        match st.fields.iter().position(|f| f.0 == name) {
            Some(i) => Ok((i, st.fields[i].1)),
            None => fail(format!("'{}' has no field '{name}'", st.name), span),
        }
    }

    /// `e` can be changed: the root is a `let` or a `&mut` reference.
    fn writable(&mut self, fr: &Frame, e: &Expr) -> R<()> {
        match &e.kind {
            ExprKind::Var(n) => {
                let var = self.lookup(fr, n, e.span)?;
                match var.ty {
                    Type::Ref(true, _) => Ok(()),
                    Type::Ref(false, _) => {
                        fail(format!("cannot change the struct '{n}' through a read-only reference: change the original where it is (in a loop over a list, by index: `l[i].x = v`), or take a `&mut` parameter"), e.span)
                    }
                    // a loop variable, or what a function keeps, is the same value as outside
                    Type::Any if !var.constant => Ok(()),
                    _ if !var.mutable => fail(format!("cannot change the constant '{n}'"), e.span),
                    _ => {
                        self.change(fr, &var);
                        Ok(())
                    }
                }
            }
            ExprKind::Field(o, _) | ExprKind::Index(o, _) => self.writable(fr, o),
            ExprKind::Deref(_) => Ok(()),
            // a temporary: `server()?.setTimeout(5)`
            ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::CallValue(..) | ExprKind::New(..) | ExprKind::Try(_) => Ok(()),
            _ => fail("this value cannot be changed", e.span),
        }
    }

    /// Address of the variable or field that holds a struct.
    fn address_of(&mut self, fr: &mut Frame, e: TExpr, mutable: bool) -> R<TExpr> {
        let ty = Type::Ref(mutable, intern(e.ty));
        let span = e.span;
        let kind = match e.kind {
            TKind::Load(Place::Local(l)) => {
                fr.boxed.insert(l);
                TKind::AddrOf(Place::Local(l))
            }
            TKind::Field(o, i) if !global_root(&o) => TKind::FieldAddr(o, i),
            TKind::Index(o, _) if o.ty == Type::Bytes => return fail("cannot borrow a byte: it is an int, use its value", span),
            TKind::Index(o, i) if !global_root(&o) => TKind::IndexAddr(o, i),
            TKind::Field(..) | TKind::Index(..) => {
                return Err(Diagnostic::new("cannot borrow from a value that functions use", span).with_note(GLOBAL_BORROW));
            }
            TKind::Deref(r) => {
                let mut r = *r;
                r.ty = ty;
                return Ok(r);
            }
            TKind::Load(Place::Global(_)) => {
                return Err(Diagnostic::new("cannot borrow a struct or list that functions use", span).with_note(GLOBAL_BORROW));
            }
            kind => TKind::TempRef(Box::new(TExpr { kind, ty: e.ty, span })),
        };
        Ok(TExpr { kind, ty, span })
    }

    fn new_struct(&mut self, fr: &mut Frame, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        if let Some(made) = self.new_shared(fr, name, args, span) {
            return made;
        }
        let Some(Type::Struct(id, sname)) = named_type(name, &self.names) else {
            return fail(format!("'{name}' is not a struct"), span);
        };
        let st = self.structs[id as usize].clone();
        let mut inits = Vec::new();
        for (_, ty, default) in &st.fields {
            inits.push(self.default_value(fr, *ty, default.as_ref(), span)?);
        }
        let ty = Type::Struct(id, sname);
        let ctor = match st.ctor {
            Some(f) => {
                // the first argument (`self`) is filled in by the lowering
                let this = TExpr { kind: TKind::Int(0), ty: Type::Ref(true, intern(ty)), span };
                let call = self.user_call(fr, f, vec![this], args, span)?;
                let TKind::Call(func, mut vals) = call.kind else { unreachable!() };
                vals.remove(0);
                Some((func, vals))
            }
            None if args.is_empty() => None,
            None => return fail(format!("struct '{name}' has no constructor, but {} argument(s) were passed", args.len()), span),
        };
        Ok(TExpr { kind: TKind::New(inits, ctor), ty, span })
    }

    /// What a field has if nothing gives it a value.
    fn default_value(&mut self, fr: &mut Frame, ty: Type, default: Option<&Expr>, span: Span) -> R<TExpr> {
        let zero = |kind| TExpr { kind, ty, span };
        let Some(d) = default else {
            return Ok(match ty {
                Type::String => owned(TExpr { kind: TKind::Str(String::new()), ty: Type::Str, span }),
                Type::Bool => zero(TKind::Bool(false)),
                Type::Float | Type::F32 => zero(TKind::Float(0.0)),
                Type::Optional(_) | Type::Error | Type::Any => zero(TKind::Nil),
                Type::Bytes => no_bytes(span),
                // like `= []` and `= {}`: the field owns an empty container
                Type::List(_) => zero(TKind::ListNew(Vec::new())),
                Type::Map(..) => zero(TKind::MapNew(Vec::new())),
                // a function field without a value stops cleanly when it is called
                Type::Int | Type::Duration | Type::Sized(_) | Type::Ptr(..) | Type::Fn(_) => zero(TKind::Int(0)),
                // refused by the field rules (no default) or never a field
                _ => return fail(format!("internal compiler error: field of type {} has no zero value", ty.name()), span),
            });
        };
        self.depth += 1;
        if self.depth > 100 {
            return fail("default values are nested too deeply", span);
        }
        // it is of the place of the struct: the variables around `new` are not seen there
        let scopes = std::mem::replace(&mut fr.scopes, vec![HashMap::new()]);
        let in_function = std::mem::replace(&mut fr.in_function, true);
        let in_default = std::mem::replace(&mut fr.in_default, true);
        let v = self.value_as(fr, d, ty);
        fr.scopes = scopes;
        fr.in_function = in_function;
        fr.in_default = in_default;
        self.depth -= 1;
        v
    }

    fn method_call(&mut self, fr: &mut Frame, object: &Expr, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        let mut binds = Vec::new();
        let v = self.method_of(fr, object, name, args, span, &mut binds)?;
        self.release(v, binds)
    }

    fn method_of(&mut self, fr: &mut Frame, object: &Expr, name: &str, args: &[Expr], span: Span, binds: &mut Vec<(usize, TExpr)>) -> R<TExpr> {
        self.in_contract(fr, object, name, span)?;
        let obj = self.object(fr, object, binds)?;
        if obj.ty == Type::Any {
            return self.any_method(fr, obj, name, args, span);
        }
        let target = match obj.ty {
            Type::Ref(_, t) => *t,
            t => t,
        };
        // a struct has the names that it declares
        let name = if matches!(target, Type::Struct(..)) { name } else { super::stdlib::method(name) };
        if target.is_text() {
            return self.text_method(fr, obj, name, args, span);
        }
        if target == Type::Bytes {
            return self.bytes_method(fr, object, obj, name, args, span);
        }
        if target.element().is_some() {
            return self.list_method(fr, object, obj, name, args, span);
        }
        if let Type::Chan(Type::Named(..)) = target {
            return self.shared_method(fr, obj, name, args, span);
        }
        if matches!(target, Type::Map(..)) {
            return self.map_method(fr, object, obj, name, args, span);
        }
        let through_ref = matches!(obj.ty, Type::Ref(..));
        let receiver = obj.clone();
        let (obj, id) = self.as_struct(obj, object.span)?;
        let st = &self.structs[id as usize];
        let Some(&(f, mutable)) = st.methods.get(name) else {
            // a field with a function: `server.handler(request)`
            if let Some(i) = st.fields.iter().position(|f| f.0 == name && matches!(f.1.inner(), Type::Fn(_) | Type::Any)) {
                let field = TExpr { ty: st.fields[i].1, kind: TKind::Field(Box::new(obj), i), span };
                return self.call_value(fr, name, field, args, span);
            }
            if name == "clone" && args.is_empty() {
                return Ok(copy_of(obj));
            }
            return fail(format!("'{}' has no method '{name}'", st.name), span);
        };
        let this = if through_ref {
            if mutable && !matches!(receiver.ty, Type::Ref(true, _)) {
                return fail(format!("'{name}' changes the struct, but the reference is read-only"), span);
            }
            let mut r = receiver;
            if !mutable {
                r.ty = Type::Ref(false, intern(obj.ty));
            }
            r
        } else {
            if mutable {
                self.writable(fr, object)?;
            }
            self.address_of(fr, obj, mutable)?
        };
        self.user_call(fr, f, vec![this], args, span)
    }

    /// Call to a user function or method; `self` is the receiver, already prepared.
    fn user_call(&mut self, fr: &mut Frame, idx: usize, first: Vec<TExpr>, args: &[Expr], span: Span) -> R<TExpr> {
        let f = self.function(idx).clone();
        if let Some(more) = self.checking.take() {
            let types = first.iter().map(|v| v.ty).chain(more).collect();
            let (id, ret) = self.instantiate(idx, types, span)?;
            return Ok(TExpr { kind: TKind::Call(id, Vec::new()), ty: ret, span });
        }
        let skip = first.len();
        let given = complete(&f.name, &f.params[skip..], args, span)?;
        let mut vals: Vec<TExpr> = Vec::new();
        let mut types = Vec::new();
        for (p, v) in f.params.iter().zip(first) {
            types.push(p.ty.as_ref().map_or(Ok(v.ty), |t| annotation(t, &self.names))?);
            vals.push(v);
        }
        for (p, a) in f.params[skip..].iter().zip(&given) {
            let Some(a) = a else {
                types.push(ABSENT);
                continue;
            };
            if let Some(t) = &p.ty {
                let want = annotation(t, &self.names)?;
                let standard = self.is_standard(f.span);
                vals.push(match want {
                    Type::Ref(false, Type::Bytes) if standard => self.bytes_argument(fr, a)?,
                    Type::Int if standard && p.name == "ms" => self.milliseconds(fr, a)?,
                    _ => self.value_as(fr, a, want)?,
                });
                types.push(want);
                continue;
            }
            if let (Some(needs), ExprKind::Nil) = (&p.needs, &a.kind) {
                return fail(format!("'nil' does not fit in {}, which is an interface", needs.0), a.span);
            }
            // a parameter without annotation borrows: it receives `str` or `&Name`, never becomes the owner
            let mut v = self.value(fr, a)?;
            if v.ty == Type::String {
                if is_place(&v) {
                    v.ty = Type::Str;
                }
                types.push(Type::Str);
            } else {
                if v.ty.is_compound() || v.ty == Type::Error || matches!(v.ty, Type::Optional(t) if t.is_owned()) {
                    v = self.address_of(fr, v, false)?;
                }
                types.push(v.ty);
            }
            vals.push(v);
        }
        // `math.max("a", 1)`: the mistake is in the call, not inside the standard module
        let outside = !self.is_standard(span) && self.is_standard(f.span);
        let (id, ret) = self.instantiate(idx, types, span).map_err(|d| {
            let inside = outside && self.prog.standard.iter().any(|s| s.start <= d.span.start && d.span.start <= s.end);
            if inside { Diagnostic::new(format!("invalid arguments for '{}': {}", f.name, d.message), span) } else { d }
        })?;
        Ok(TExpr { kind: TKind::Call(id, vals), ty: ret, span })
    }

    fn reference(&mut self, fr: &mut Frame, mutable: bool, inner: &Expr, span: Span) -> R<TExpr> {
        match &inner.kind {
            ExprKind::Var(name) => {
                let var = self.lookup(fr, name, inner.span)?;
                if let Type::Task(_) = var.ty {
                    return Err(no_place("cannot take a reference to the handle of a task".into(), span));
                }
                // a union known to be one member: the member in its cell
                let narrowed = matches!(var.place, Place::Local(l) if fr.narrowed.cases.contains_key(&l));
                if narrowed && narrowable(var.ty).members().is_some() {
                    if mutable && (!var.mutable || matches!(var.ty, Type::Ref(false, _))) {
                        return fail(format!("cannot borrow '{name}' as mutable"), span);
                    }
                    let read = self.expr(fr, inner)?;
                    if let TKind::Field(cell, 1) = read.kind {
                        return Ok(TExpr { kind: TKind::FieldAddr(cell, 1), ty: Type::Ref(mutable, intern(read.ty)), span });
                    }
                }
                if matches!(var.ty, Type::Ref(..) | Type::Str) {
                    let hint = if var.ty == Type::Str { "; declare it as 'String'" } else { "" };
                    return fail(format!("cannot take a reference to a {}{hint}", var.ty.name()), span);
                }
                if mutable && !var.mutable {
                    return fail(format!("cannot borrow the constant '{name}' as mutable"), span);
                }
                let Place::Local(local) = var.place else {
                    return Err(Diagnostic::new(format!("cannot take a reference to '{name}', which functions use"), span).with_note(GLOBAL_BORROW));
                };
                if mutable {
                    self.change(fr, &var);
                }
                if var.outer {
                    return Ok(TExpr { kind: TKind::Load(var.place), ty: Type::Ref(mutable, intern(var.ty)), span });
                }
                fr.boxed.insert(local);
                Ok(TExpr { kind: TKind::AddrOf(var.place), ty: Type::Ref(mutable, intern(var.ty)), span })
            }
            ExprKind::Field(object, field) => {
                if mutable {
                    self.writable(fr, object)?;
                }
                let obj = self.value(fr, object)?;
                if obj.ty == Type::Any {
                    let part = self.value(fr, inner)?;
                    return self.address_of(fr, part, mutable);
                }
                let (obj, id) = self.as_struct(obj, object.span)?;
                let (index, ty) = self.field(id, field, span)?;
                // a function may replace or free it while the reference is in use; a number has nothing to free
                if global_root(&obj) && (ty.is_owned() || ty == Type::Str) {
                    return Err(Diagnostic::new("cannot borrow from a value that functions use", span).with_note(GLOBAL_BORROW));
                }
                Ok(TExpr { kind: TKind::FieldAddr(Box::new(obj), index), ty: Type::Ref(mutable, intern(ty)), span })
            }
            ExprKind::Index(..) => {
                if mutable {
                    self.writable(fr, inner)?;
                }
                let part = self.value(fr, inner)?;
                self.address_of(fr, part, mutable)
            }
            // `&*r`: new borrow of the same target
            ExprKind::Deref(p) => {
                let mut p = self.value(fr, p)?;
                let to = self.pointee(fr, &p, mutable, span)?;
                p.ty = Type::Ref(mutable, intern(to));
                Ok(p)
            }
            // a temporary: `f(&new Place())`
            ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::CallValue(..) | ExprKind::New(..) | ExprKind::List(_) | ExprKind::Map(_) | ExprKind::Try(_) => {
                let v = self.value(fr, inner)?;
                if !(v.ty.is_compound() || v.ty == Type::Any) || is_place(&v) || mutable {
                    return fail("'&' needs a variable", span);
                }
                self.address_of(fr, v, false)
            }
            _ => fail("'&' needs a variable", span),
        }
    }

    fn expr(&mut self, fr: &mut Frame, e: &Expr) -> R<TExpr> {
        let span = e.span;
        let t = |kind, ty| Ok(TExpr { kind, ty, span });
        if let Some(before) = any::chained(e).filter(|b| !fr.tried.iter().any(|t| t.0 == b.span)) {
            return self.chain(fr, e, before);
        }
        match &e.kind {
            ExprKind::Ref(mutable, inner) => self.reference(fr, *mutable, inner, e.span),
            ExprKind::Lambda(f) => self.lambda(fr, f, None, false, span),
            ExprKind::New(name, args) => self.new_struct(fr, name, args, e.span),
            ExprKind::List(items) => self.list_literal(fr, items, span),
            ExprKind::Map(entries) => self.map_literal(fr, entries, span),
            ExprKind::Index(object, index) => {
                let mut binds = Vec::new();
                let v = self.index_of(fr, object, index, span, &mut binds)?;
                self.release(v, binds)
            }
            ExprKind::CallValue(f, args) => {
                let mut binds = Vec::new();
                let f = self.object(fr, f, &mut binds)?;
                let call = self.call_value(fr, "this value", f, args, span)?;
                self.release(call, binds)
            }
            ExprKind::MethodCall(object, name, args) => self.method_call(fr, object, name, args, e.span),
            ExprKind::Field(object, field) => {
                let mut binds = Vec::new();
                let v = self.field_of(fr, object, field, span, &mut binds)?;
                self.release(v, binds)
            }
            ExprKind::Deref(p) => {
                let p = self.value(fr, p)?;
                let to = self.pointee(fr, &p, false, e.span)?;
                t(TKind::Deref(Box::new(p)), to)
            }
            ExprKind::Nil => Ok(any::nil(span)),
            ExprKind::Int(v) => match i64::try_from(*v) {
                Ok(v) => t(TKind::Int(v), Type::Int),
                Err(_) => fail("integer literal is too large", e.span),
            },
            ExprKind::Float(v) => t(TKind::Float(*v), Type::Float),
            ExprKind::Str(s) => t(TKind::Str(s.clone()), Type::Str),
            ExprKind::Bool(b) => t(TKind::Bool(*b), Type::Bool),
            ExprKind::Var(n) => {
                if let Some(f) = self.inner_value(fr, e) {
                    return self.expr(fr, &f);
                }
                if let Some(idx) = self.named_function(fr, n) {
                    return self.function_value(idx, None, span);
                }
                let v = self.lookup(fr, n, e.span)?;
                if v.ty == Type::Error && matches!(v.place, Place::Global(_)) {
                    return fail("an error cannot be a variable that functions use", e.span);
                }
                // a borrowed error or `T?` (untyped parameter) is used like the value itself
                let r = match v.ty {
                    Type::Ref(_, to) if matches!(*to, Type::Error | Type::Optional(_) | Type::Any | Type::Union(_)) => {
                        let load = TExpr { kind: TKind::Load(v.place), ty: v.ty, span };
                        TExpr { kind: TKind::Deref(Box::new(load)), ty: *to, span }
                    }
                    ty if v.outer => {
                        let Place::Local(l) = v.place else { unreachable!("only local variables") };
                        let address = TExpr { kind: TKind::Load(v.place), ty: fr.locals[l].1, span };
                        TExpr { kind: TKind::Deref(Box::new(address)), ty, span }
                    }
                    _ => TExpr { kind: TKind::Load(v.place), ty: v.ty, span },
                };
                match (r.ty, v.place) {
                    // the member that the tests say: the value in the cell, which is read as a field
                    (t, Place::Local(l)) if t.members().is_some() && fr.narrowed.cases.contains_key(&l) => {
                        let now = fr.narrowed.cases[&l];
                        self.note(n, span, now);
                        Ok(if now.members().is_some() {
                            TExpr { ty: now, ..r }
                        } else {
                            TExpr { kind: TKind::Field(Box::new(r), 1), ty: now, span }
                        })
                    }
                    (Type::Optional(inner), Place::Local(l)) if fr.narrowed.contains(&l) => Ok(if inner.is_owned() {
                        TExpr { ty: *inner, ..r }
                    } else {
                        TExpr { kind: TKind::Unwrap(Box::new(r)), ty: *inner, span }
                    }),
                    _ => Ok(r),
                }
            }
            ExprKind::Recv(channel) => {
                let source = self.value(fr, channel)?;
                if let Type::Task(result) = source.ty {
                    return t(TKind::Recv(Box::new(source)), *result);
                }
                let (ch, element) = channel_of(source, channel.span)?;
                t(TKind::Recv(Box::new(ch)), any::optional(element))
            }
            ExprKind::Fg(call) | ExprKind::Work(call) => {
                let work = matches!(e.kind, ExprKind::Work(_));
                let name = match &call.kind {
                    ExprKind::Call(name, _) => super::modules::demangle(name),
                    _ => "fn".into(),
                };
                let call = if work { self.work(fr, call)? } else { self.spawn(fr, call, true)? };
                let ty = Type::Task(intern(call.ty));
                t(TKind::Spawn(Box::new(call), name, work), ty)
            }
            ExprKind::MakeChan(Some(element), capacity) => {
                let ty = annotation(&(format!("chan<{}>", element.0), element.1), &self.names)?;
                self.make_chan(fr, ty, capacity.as_deref(), span)
            }
            ExprKind::MakeChan(None, capacity) => self.make_chan(fr, Type::Chan(&Type::Any), capacity.as_deref(), span),
            ExprKind::Duration(ns) => t(TKind::Int(*ns as i64), Type::Duration),
            ExprKind::Try(inner) => {
                let before = fr.tried.iter().find(|t| t.0 == inner.span).map(|t| t.1.clone());
                if let Some(TExpr { ty: Type::Any, .. }) = before {
                    return Ok(before.expect("it has a type"));
                }
                let call = match before {
                    Some(call) => call,
                    None => split(self.expr(fr, inner)?),
                };
                // `f()?` with `f(): error` stops on the error and gives nothing
                let ty = match call.ty {
                    Type::Fallible(ty) => *ty,
                    Type::Error if matches!(inner.kind, ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::CallValue(..)) => Type::Unit,
                    // a recursive call of a function without an annotation: its type is not known yet
                    Type::Unknown => {
                        return fail("'?' on a call whose type is not known yet (a recursive call): annotate the function, e.g. ': error' or ': (int, error)'", e.span)
                    }
                    _ => return fail("'?' needs a call that returns (T, error) or error", e.span),
                };
                if fr.in_function && !fr.fallible && fr.declared_ret != Some(Type::Error) {
                    match fr.declared_ret {
                        // a function without an annotation that passes an error up returns `error`
                        None if call.ty == Type::Error => fr.returns.push((Type::Error, e.span)),
                        // in the default value of a field (also with `new` in `main`): refused there
                        None if fr.in_default => {
                            return fail(
                                "'?' needs a function that returns (T, error) or error: this one is in the default value of a field, and the function that makes the struct does not return an error; give the field its value after 'new'",
                                e.span,
                            )
                        }
                        // which hint fits depends on what it returns: see `try_hint`
                        None => {
                            fr.pair_try.get_or_insert(e.span);
                        }
                        Some(_) => return fail("'?' needs a function that returns (T, error) or error", e.span),
                    }
                }
                if fr.leaving {
                    return fail("'?' cannot leave a 'defer': the function is already ending; check the error there", e.span);
                }
                let mut deferred = Vec::new();
                self.leave(fr, &mut deferred)?;
                t(TKind::Try(Box::new(call), deferred, scoped(fr, 0)), ty)
            }
            ExprKind::Template(parts) => {
                let mut acc: Option<TExpr> = None;
                for p in parts {
                    let v = self.value(fr, p)?;
                    let v = if v.ty.is_text() { v } else { self.text_from(v, p.span)? };
                    acc = Some(match acc {
                        None => v,
                        Some(a) => {
                            TExpr { kind: TKind::Binary(BinOp::Add, Box::new(a), Box::new(v)), ty: Type::String, span }
                        }
                    });
                }
                Ok(match acc {
                    None => TExpr { kind: TKind::Str(String::new()), ty: Type::Str, span },
                    // a template with a single variable is a copy, not the variable itself
                    Some(v) if is_place(&v) => owned(v),
                    Some(v) => v,
                })
            }
            ExprKind::Neg(a) => {
                if let ExprKind::Int(v) = a.kind {
                    if v == 1u64 << 63 {
                        return t(TKind::Int(i64::MIN), Type::Int);
                    }
                }
                let a = self.value(fr, a)?;
                if a.ty == Type::Any {
                    return Ok(any::any_call("negative", vec![a], Type::Any, span));
                }
                let signed = !matches!(a.ty, Type::Sized(k) if !k.is_signed());
                if !(a.ty.is_number() && signed || matches!(a.ty, Type::Duration | Type::Unknown)) {
                    return fail(format!("operator '-' not applicable to '{}'", a.ty.name()), e.span);
                }
                let ty = a.ty;
                t(TKind::Neg(Box::new(a)), ty)
            }
            ExprKind::Flip(a) => {
                let a = self.value(fr, a)?;
                let ones = match a.ty {
                    Type::Sized(k) if !k.is_signed() => k.range().1 as i64,
                    t if t.is_int() || t == Type::Unknown => -1,
                    t => return fail(format!("operator '~' not applicable to '{}'", t.name()), span),
                };
                let ty = a.ty;
                let ones = TExpr { kind: TKind::Int(ones), ty, span };
                t(TKind::Binary(BinOp::BitXor, Box::new(a), Box::new(ones)), ty)
            }
            ExprKind::Look(a) => {
                let v = self.value(fr, a)?;
                // what functions use may change under whoever looks at it
                if global_root(&v) && (v.ty.is_text() || v.ty.is_compound()) {
                    return Ok(if v.ty.is_text() { owned(v) } else { copy_of(v) });
                }
                self.look(fr, v)
            }
            ExprKind::Not(a) => {
                let a = self.condition(fr, a)?;
                t(TKind::Not(Box::new(a)), Type::Bool)
            }
            ExprKind::Binary(BinOp::Coalesce, a, b) => self.coalesce(fr, a, b, span),
            // the right side of `&&` and `||` already knows what the left one checked
            ExprKind::Binary(op @ (BinOp::And | BinOp::Or), a, b) => {
                let x = self.value(fr, a)?;
                let before = fr.narrowed.clone();
                let mut names = Vec::new();
                known_some(a, *op == BinOp::And, &mut names);
                let mut facts = Vec::new();
                self.case_facts(fr, a, *op == BinOp::And, &mut facts);
                self.narrow_cases(fr, &facts);
                self.narrow(fr, &names);
                let y = self.value(fr, b)?;
                fr.restore(before);
                if x.ty == Type::Any || y.ty == Type::Any {
                    return self.any_logic(fr, *op, x, y, span);
                }
                let (x, y) = (self.truth(x, a.span)?, self.truth(y, b.span)?);
                t(TKind::Binary(*op, Box::new(x), Box::new(y)), Type::Bool)
            }
            ExprKind::Binary(op, a, b) => {
                if matches!(op, BinOp::Eq | BinOp::Ne) {
                    for (asked, name) in [(a, b), (b, a)] {
                        if let (ExprKind::Call(f, args), ExprKind::Str(name)) = (&asked.kind, &name.kind) {
                            if f == "typeof" && args.len() == 1 {
                                return self.is_kind(fr, asked, &args[0], name, *op, span);
                            }
                        }
                    }
                }
                let nil = matches!(a.kind, ExprKind::Nil) || matches!(b.kind, ExprKind::Nil);
                let (a, b) = if nil {
                    // `x != nil` asks about x itself: only x is taken as not narrowed; in `g.inner != nil`
                    // g stays known not to be nil
                    let asked = if matches!(a.kind, ExprKind::Nil) { b } else { a };
                    let local = match &asked.kind {
                        ExprKind::Var(n) => match fr.scopes.iter().rev().find_map(|s| s.get(n.as_str())) {
                            Some(Var { place: Place::Local(l), .. }) => Some(*l),
                            _ => None,
                        },
                        _ => None,
                    };
                    let known = fr.narrowed.clone();
                    local.iter().for_each(|l| fr.narrowed.remove(l));
                    let r = self.operands(fr, a, b);
                    if let Some(l) = local.filter(|l| !fr.loose.contains(l)) {
                        if known.contains(&l) {
                            fr.narrowed.insert(l);
                        }
                        if let Some(t) = known.cases.get(&l) {
                            fr.narrowed.cases.insert(l, *t);
                        }
                    }
                    r?
                } else {
                    self.operands(fr, a, b)?
                };
                if let (Type::Ptr(..), BinOp::Add | BinOp::Sub) = (a.ty, op) {
                    if fr.unsafe_depth == 0 {
                        return fail("pointer arithmetic is only allowed inside 'unsafe { }'", e.span);
                    }
                    let mut n = coerce(b, Type::Int, e.span)?;
                    if *op == BinOp::Sub {
                        n = TExpr { kind: TKind::Neg(Box::new(n)), ty: Type::Int, span };
                    }
                    let ty = a.ty;
                    return t(TKind::Offset(Box::new(a), Box::new(n)), ty);
                }
                self.binary(*op, a, b, e.span)
            }
            ExprKind::Ternary(c, a, b) => self.ternary(fr, (c, a, b), None, span),
            ExprKind::Block(body) => self.block_value(fr, body, None, span),
            ExprKind::Call(name, args) => self.call(fr, name, args, e.span),
            ExprKind::Is(x, t) => self.is_test(fr, x, t, span),
        }
    }

    /// The type of `x` at this point: a local narrowed by the tests before it.
    fn current(&self, fr: &Frame, x: &Expr) -> Option<(Type, Option<usize>)> {
        let ExprKind::Var(n) = &x.kind else { return None };
        let v = self.variable(fr, n)?;
        let ty = narrowable(v.ty);
        let Place::Local(l) = v.place else { return Some((ty, None)) };
        if let Some(t) = fr.narrowed.cases.get(&l) {
            return Some((*t, Some(l)));
        }
        Some(match ty {
            Type::Optional(inner) if fr.narrowed.contains(&l) => (*inner, Some(l)),
            t => (t, Some(l)),
        })
    }

    /// `x is T`.
    fn is_test(&mut self, fr: &mut Frame, x: &Expr, t: &(String, Span), span: Span) -> R<TExpr> {
        let value = self.raw(fr, x)?;
        let now = self.current(fr, x).map_or(value.ty, |c| c.0);
        let what = match &x.kind {
            ExprKind::Var(n) => format!("'{n}'"),
            _ => "this value".to_string(),
        };
        let (members, nil) = tested(t, &self.names)?;
        if value.ty == Type::Unknown || now == Type::Unknown {
            return Ok(TExpr { kind: TKind::Bool(false), ty: Type::Bool, span });
        }
        let (all, may_nil) = cases(value.ty);
        if !may_nil && all.len() == 1 {
            return fail(format!("'is' tests a union or a value that may be nil; {what} is always {}", value.ty.name()), span);
        }
        let (have, now_nil) = cases(now);
        let never = |m: String| fail(format!("{what} is never {m} here: it is {}", now.name()), t.1);
        if let Some(m) = members.iter().find(|m| !have.contains(m)) {
            return never(member_name(*m));
        }
        if nil && !now_nil {
            return never("nil".to_string());
        }
        let kind = match value.ty {
            _ if members.is_empty() => TKind::Not(Box::new(TExpr { kind: TKind::IsSome(Box::new(value)), ty: Type::Bool, span })),
            Type::Optional(inner) if inner.members().is_none() => TKind::IsSome(Box::new(value)),
            _ => TKind::IsCase(Box::new(value), Box::leak(members.into_boxed_slice()), nil),
        };
        Ok(TExpr { kind, ty: Type::Bool, span })
    }

    /// The type of each local that `cond` tests with `is` or `typeof`, when it is `when`.
    fn case_facts(&self, fr: &Frame, cond: &Expr, when: bool, out: &mut Vec<(usize, Type)>) {
        use BinOp::*;
        match &cond.kind {
            ExprKind::Is(x, t) => {
                if let Ok(t) = tested(t, &self.names) {
                    out.extend(self.case_fact(fr, x, t, when));
                }
            }
            ExprKind::Binary(op @ (Eq | Ne), a, b) => {
                let (x, name) = match (&a.kind, &b.kind) {
                    (ExprKind::Call(f, args), ExprKind::Str(s)) | (ExprKind::Str(s), ExprKind::Call(f, args)) if f == "typeof" && args.len() == 1 => {
                        (&args[0], s)
                    }
                    _ => return,
                };
                let Some((now, _)) = self.current(fr, x) else { return };
                let (have, may_nil) = cases(now);
                let members = have.into_iter().filter(|m| case_name(*m) == *name).collect();
                out.extend(self.case_fact(fr, x, (members, may_nil && name == "nil"), when == (*op == Eq)));
            }
            ExprKind::Not(a) => self.case_facts(fr, a, !when, out),
            ExprKind::Binary(And, a, b) if when => {
                self.case_facts(fr, a, true, out);
                self.case_facts(fr, b, true, out);
            }
            ExprKind::Binary(Or, a, b) if !when => {
                self.case_facts(fr, a, false, out);
                self.case_facts(fr, b, false, out);
            }
            _ => {}
        }
    }

    fn case_fact(&self, fr: &Frame, x: &Expr, (members, nil): (Vec<Type>, bool), when: bool) -> Option<(usize, Type)> {
        let (now, Some(l)) = self.current(fr, x)? else { return None };
        let declared = narrowable(fr.locals[l].1);
        if declared.members().is_none() {
            // a `T?`: what is not `nil`
            return (matches!(declared, Type::Optional(_)) && when != members.is_empty()).then_some((l, now));
        }
        let (have, may_nil) = cases(now);
        if (members.is_empty() && !nil) || members.iter().any(|m| !have.contains(m)) {
            return None;
        }
        let (keep, keep_nil): (Vec<Type>, bool) = if when {
            (members, nil && may_nil)
        } else {
            (have.into_iter().filter(|m| !members.contains(m)).collect(), may_nil && !nil)
        };
        // one member or `nil` is still a cell, which may not be there: it is not the `T?` of that member
        if keep_nil && keep.len() == 1 {
            return Some((l, Type::Optional(intern(Type::Union(Box::leak(keep.into_boxed_slice()))))));
        }
        union_of(&keep, keep_nil).ok().map(|t| (l, t))
    }

    /// From now on these locals have these types.
    fn narrow_cases(&self, fr: &mut Frame, facts: &[(usize, Type)]) {
        for &(l, t) in facts {
            if fr.loose.contains(&l) {
                continue;
            }
            if narrowable(fr.locals[l].1).members().is_none() {
                fr.narrowed.insert(l);
                continue;
            }
            fr.narrowed.cases.insert(l, t);
            if !matches!(t, Type::Optional(_)) {
                fr.narrowed.insert(l);
            }
        }
    }

    fn call(&mut self, fr: &mut Frame, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        if is_builtin(name) {
            if name == "print" {
                return fail("'print' returns no value", span);
            }
            if name == "bytes" {
                return self.make_bytes(fr, args, span);
            }
            if name == "error" && args.len() != 1 && args.len() != 2 {
                return fail("'error' takes a message, and a code if there is one", span);
            }
            if args.len() != 1 && name != "error" {
                return fail(format!("'{name}' takes exactly one argument"), span);
            }
            if name == "parseInt" || name == "parseFloat" {
                // a function of the prelude, which gives the number or an error
                let text = self.value(fr, &args[0])?;
                let text = coerce(self.follow(text), Type::Str, args[0].span)?;
                let to = if name == "parseInt" { "int" } else { "float" };
                return self.prelude(fr, "parse", text, to, &[], span).expect("loaded: the program has 'parseInt('");
            }
            let arg = &args[0];
            if name == "error" {
                let message = self.value_as(fr, arg, Type::Str)?;
                let code = match args.get(1) {
                    Some(c) => Some(Box::new(self.value_as(fr, c, Type::Str)?)),
                    None => None,
                };
                let kind = TKind::MakeError(Box::new(owned(message)), code);
                return Ok(TExpr { kind, ty: Type::Error, span });
            }
            let target = type_from_name(name);
            if target == Some(Type::Error) {
                return fail("'error' takes a message", span);
            }
            // `u64(18446744073709551615)`: the literal only fits in the target type
            let a = match (target, &arg.kind) {
                (Some(t @ Type::Sized(IntKind::U64 | IntKind::Usize)), ExprKind::Int(_)) => self.value_as(fr, arg, t)?,
                _ => self.value(fr, arg)?,
            };
            let from = a.ty;
            if from == Type::Any {
                return any::convert(name, target, a, span);
            }
            if let (Type::Ptr(_, to), Some(Type::Str | Type::String)) = (from, target) {
                if *to != Type::Sized(IntKind::U8) || fr.unsafe_depth == 0 {
                    return fail("only a '*u8' can become text, inside 'unsafe { }'", span);
                }
                return Ok(TExpr { kind: TKind::Convert(Box::new(a)), ty: Type::String, span });
            }
            if matches!(from, Type::Optional(_)) && name != "typeof" {
                return fail(format!("'{name}' does not take {}: check for nil or use '??'", from.name()), span);
            }
            if from.members().is_some() && name != "typeof" && !matches!(target, Some(Type::Str | Type::String)) {
                let first = from.members().unwrap()[0];
                return Err(Diagnostic::new(format!("'{name}' does not take {}", from.name()), span)
                    .with_note(format!("test which it is first: if x is {} {{ ... }}", member_name(first))));
            }
            if from.members().is_some_and(|m| m.iter().any(|m| m.is_compound() || matches!(m, Type::Chan(_) | Type::Fn(_)))) && name != "typeof" {
                return fail(format!("'{name}' does not take {}", from.name()), span);
            }
            if matches!(from, Type::Chan(_) | Type::Task(_)) && name != "typeof" {
                if name == "len" && matches!(from, Type::Chan(_)) && !matches!(from, Type::Chan(Type::Named(..))) {
                    return Ok(TExpr { kind: TKind::Len(Box::new(a)), ty: Type::Int, span });
                }
                return fail(format!("'{name}' does not take {}", from.name()), span);
            }
            if name == "len" && from.inner_ref() == Type::Bytes {
                return Ok(TExpr { kind: TKind::Len(Box::new(self.follow(a))), ty: Type::Int, span });
            }
            if (matches!(from, Type::Ref(..) | Type::Ptr(..) | Type::Fn(_)) || from.is_compound()) && name != "typeof" {
                if name == "len" && (from.element().is_some() || matches!(from, Type::Map(..))) {
                    let (list, _, _) = self.as_indexable(a, arg.span)?;
                    return Ok(TExpr { kind: TKind::Len(Box::new(list)), ty: Type::Int, span });
                }
                if let ("len", Type::Ref(_, t)) = (name, from) {
                    if t.element().is_some() || matches!(*t, Type::Map(..)) {
                        let (list, _, _) = self.as_indexable(a, arg.span)?;
                        return Ok(TExpr { kind: TKind::Len(Box::new(list)), ty: Type::Int, span });
                    }
                }
                if matches!(target, Some(Type::Str | Type::String)) && from.inner_ref().is_compound() {
                    return self.text_from(a, span);
                }
                return fail(format!("'{name}' does not take {}", from.name()), span);
            }
            return match (name, target) {
                ("len", _) if from == Type::Error => fail("'len' does not take error", span),
                (_, Some(to)) if from == Type::Error && !to.is_text() => {
                    fail(format!("cannot convert error to {}", to.name()), span)
                }
                ("len", _) => {
                    let a = coerce(a, Type::Str, arg.span)?;
                    Ok(TExpr { kind: TKind::Len(Box::new(a)), ty: Type::Int, span })
                }
                ("typeof", _) if from.members().is_some() => Ok(TExpr { kind: TKind::TypeName(Box::new(a)), ty: Type::Str, span }),
                ("typeof", _) => Ok(TExpr { kind: TKind::Str(super::modules::demangle(&from.name())), ty: Type::Str, span }),
                (_, Some(to)) => {
                    let ok = match to {
                        _ if from == Type::Duration => to.is_text(),
                        Type::Char => from.is_int() || from == Type::Char,
                        Type::Str | Type::String => true,
                        Type::Float | Type::F32 => from != Type::Char,
                        _ => true,
                    };
                    if !ok && from != Type::Unknown {
                        return fail(format!("cannot convert {} to {}", from.name(), to.name()), span);
                    }
                    Ok(match to {
                        // `str(x)` of a text is a view; of anything else it is new text, hence `String`
                        Type::Str if from.is_text() => borrow(a),
                        Type::Str | Type::String => owned(a),
                        _ if from == to => a,
                        _ => TExpr { kind: TKind::Convert(Box::new(a)), ty: to, span },
                    })
                }
                _ => fail(format!("unknown builtin '{name}'"), span),
            };
        }
        if let Some(f) = self.inner(fr, name) {
            return self.call_inner(fr, f, args, span);
        }
        if self.variable(fr, name).is_some_and(|v| matches!(v.ty.inner_ref().inner(), Type::Fn(_) | Type::Any)) {
            let f = self.expr(fr, &Expr { kind: ExprKind::Var(name.to_string()), span })?;
            return self.call_value(fr, name, f, args, span);
        }
        if let Some(i) = self.externs.iter().position(|f| f.name == name) {
            if fr.unsafe_depth == 0 {
                return fail(format!("'{name}' is a C function: call it inside 'unsafe {{ }}'"), span);
            }
            let f = self.externs[i].clone();
            if f.params.len() != args.len() {
                return fail(format!("'{name}' takes {} argument(s), got {}", f.params.len(), args.len()), span);
            }
            let vals = args.iter().zip(&f.params).map(|(a, &t)| match c_callback(t) {
                Some(want) => self.c_function(fr, a, t, want),
                None => self.value_as(fr, a, t),
            });
            let vals = vals.collect::<R<Vec<_>>>()?;
            return Ok(TExpr { kind: TKind::Extern(i, vals), ty: f.ret, span });
        }
        let Some(idx) = self.prog.functions.iter().position(|f| f.name == name) else {
            if let Some(made) = self.intrinsic(fr, name, args, span) {
                return made;
            }
            // a function of the program may have this name
            if name == "weak" {
                let [arg] = args else { return fail("'weak' takes exactly one argument", span) };
                let v = self.value(fr, arg)?;
                return any::weak(v, span);
            }
            if name == "main" {
                return fail("'main' cannot be called: the program starts there", span);
            }
            return fail(format!("undefined function '{name}'"), span);
        };
        self.user_call(fr, idx, Vec::new(), args, span)
    }
}

/// What an `extern fn` receives in the place of a function: an address, that is only a number for who holds it.
const C_FUNCTION: Type = Type::Ptr(false, &Type::Bool);

/// The function that C receives in a parameter of this type.
pub fn c_callback(t: Type) -> Option<&'static FnType> {
    match t {
        Type::Fn(f) => Some(f),
        Type::Optional(t) => match *t {
            Type::Fn(f) => Some(f),
            _ => None,
        },
        _ => None,
    }
}

/// A name that a function of C, or for C, cannot have here.
fn reserved_in_c(name: &str) -> bool {
    ["main", "exit", "write"].contains(&name)
        // `modules` refuses them in the files that are not of the standard library
        || name.starts_with("fogu_") && !name.starts_with("fogu_bytes_") && !super::stdlib::MODULES.iter().any(|m| name.starts_with(m.prefix))
        || name.starts_with("__")
}

/// Does C have a type with the same content?
fn in_c(t: Type) -> bool {
    matches!(t, Type::Int | Type::Sized(_) | Type::Float | Type::F32 | Type::Char | Type::Bool | Type::Ptr(..))
}

/// `1s + 5ms`, `2 * d`, `d / 3`, `d / 500ms` (how many times, a `float`), `d < 1m`.
fn durations(op: BinOp, a: TExpr, b: TExpr, span: Span) -> R<TExpr> {
    use BinOp::*;
    use Type::{Duration, Float, Int};
    let to = |v: TExpr, ty: Type| if v.ty == ty { v } else { TExpr { kind: TKind::Convert(Box::new(v)), ty, span } };
    let binary = |a: TExpr, b: TExpr, ty: Type| TExpr { kind: TKind::Binary(op, Box::new(a), Box::new(b)), ty, span };
    Ok(match (op, a.ty, b.ty) {
        (Eq | Ne | Lt | Le | Gt | Ge, Duration, Duration) => binary(a, b, Type::Bool),
        (Add | Sub | Rem, Duration, Duration) => binary(a, b, Duration),
        (Div, Duration, Duration) => binary(to(a, Float), to(b, Float), Float),
        (Mul | Div, Duration, Int) | (Mul, Int, Duration) => to(binary(to(a, Int), to(b, Int), Int), Duration),
        (Mul | Div, Duration, Float) | (Mul, Float, Duration) => to(binary(to(a, Float), to(b, Float), Float), Duration),
        (_, x, y) => return fail(format!("operator '{}' not applicable between '{}' and '{}'", op.symbol(), x.name(), y.name()), span),
    })
}

/// `d.seconds`: how many, as a `float`, or the whole ones of the small units.
fn duration_field(d: TExpr, field: &str, span: Span) -> R<TExpr> {
    let (nanos, ty) = match field {
        "ns" => (1, Type::Int),
        "us" => (1_000, Type::Int),
        "ms" => (1_000_000, Type::Int),
        "seconds" => (1_000_000_000, Type::Float),
        "minutes" => (60_000_000_000, Type::Float),
        "hours" => (3_600_000_000_000, Type::Float),
        _ => return fail(format!("a duration has no field '{field}': it has ns, us, ms, seconds, minutes and hours"), span),
    };
    let unit = TExpr { kind: TKind::Int(nanos), ty: Type::Duration, span };
    let to = |v| Box::new(TExpr { kind: TKind::Convert(Box::new(v)), ty, span });
    Ok(TExpr { kind: TKind::Binary(BinOp::Div, to(d), to(unit)), ty, span })
}

/// Does `==` compare values of this type, as a member of a union?
fn comparable(t: Type) -> bool {
    (!t.is_compound() || t == Type::Bytes) && !t.is_shared() && !matches!(t, Type::Ref(..) | Type::Ptr(..))
}

/// `==` and `!=` of a union, with another of the same members or with a member.
fn union_binary(op: BinOp, a: TExpr, b: TExpr, span: Span) -> R<TExpr> {
    let name = |e: &TExpr| e.ty.name();
    let fails = |note: String| {
        Err(Diagnostic::new(format!("operator '{}' not applicable between '{}' and '{}'", op.symbol(), name(&a), name(&b)), span).with_note(note))
    };
    if !matches!(op, BinOp::Eq | BinOp::Ne) {
        let u = if a.ty.members().is_some() { &a } else { &b };
        let first = u.ty.members().unwrap()[0];
        let message = if a.ty.members().is_some() && b.ty.members().is_some() {
            format!("operator '{}' not applicable between '{}' and '{}'", op.symbol(), name(&a), name(&b))
        } else {
            format!("operator '{}' not applicable to {}", op.symbol(), name(u))
        };
        return Err(Diagnostic::new(message, span).with_note(format!("test which it is first: if x is {} {{ ... }}", member_name(first))));
    }
    let result = |kind| {
        let eq = TExpr { kind, ty: Type::Bool, span };
        if op == BinOp::Ne { TExpr { kind: TKind::Not(Box::new(eq)), ty: Type::Bool, span } } else { eq }
    };
    if a.ty.members().is_some() && b.ty.members().is_some() {
        let (mut a, mut b) = (a.clone(), b.clone());
        if fits(a.ty, b.ty) {
            a.ty = b.ty;
        } else if fits(b.ty, a.ty) {
            b.ty = a.ty;
        } else {
            return fails("they are compared when one has the members of the other".to_string());
        }
        if let Some(m) = a.ty.members().unwrap().iter().find(|m| !comparable(**m)) {
            return fails(format!("'==' of a union compares its members, and {} has none", m.name()));
        }
        return Ok(result(TKind::Binary(BinOp::Eq, Box::new(a), Box::new(b))));
    }
    let (u, mut v) = if a.ty.members().is_some() { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) };
    let members = u.ty.members().unwrap();
    // a literal is the only member of its kind
    match v.kind {
        TKind::Int(n) if v.ty == Type::Int && !members.contains(&Type::Int) => {
            let ints: Vec<Type> = members.iter().copied().filter(|t| t.is_int()).collect();
            if ints.len() == 1 {
                v = int_literal(n as i128, ints[0], v.span)?;
            }
        }
        TKind::Float(f) if v.ty == Type::Float && !members.contains(&Type::Float) && members.contains(&Type::F32) => {
            v = TExpr { kind: TKind::Float(f as f32 as f64), ty: Type::F32, span: v.span };
        }
        _ => {}
    }
    let t = if v.ty == Type::Str { Type::String } else { v.ty };
    if !members.contains(&t) {
        return fails(format!("a {} is never a {}", u.ty.name(), v.ty.name()));
    }
    if !comparable(t) {
        return fails(format!("{} has no '=='", t.name()));
    }
    Ok(result(TKind::CaseEq(Box::new(u), Box::new(v))))
}

/// References do not take part in operators: the target is compared.
fn mismatch_refs(op: BinOp, a: Type, b: Type, span: Span) -> R<TExpr> {
    Err(Diagnostic::new(
        format!("operator '{}' not applicable between '{}' and '{}'", op.symbol(), a.name(), b.name()),
        span,
    )
    .with_note("use *r to read the value behind a reference"))
}

/// Adjusts the `return`s to the inferred return type.
fn convert_returns(stmts: &mut [TStmt], ret: Type, span: Span) -> R<()> {
    for s in stmts {
        match s {
            // the `nil` of an inferred `return` adopts the final type
            TStmt::Return(Some(v), _) if matches!(v.kind, TKind::Nil) && matches!(ret, Type::Optional(_) | Type::Error | Type::Any) => v.ty = ret,
            TStmt::Return(Some(v), _) => {
                let dummy = TExpr { kind: TKind::Bool(false), ty: Type::Bool, span };
                let taken = std::mem::replace(v, dummy);
                *v = if ret == Type::String && taken.ty == Type::Str { owned(taken) } else { coerce(taken, ret, span)? };
            }
            TStmt::Return(v @ None, _) if matches!(ret, Type::Optional(_) | Type::Any) => *v = Some(zero(ret, span)),
            TStmt::Return(None, _) if ret != Type::Unit => return fail("missing return value", span),
            TStmt::ReturnPair(Some(v), _, _) => {
                let dummy = TExpr { kind: TKind::Bool(false), ty: Type::Bool, span };
                let taken = std::mem::replace(v, dummy);
                *v = if ret == Type::String && taken.ty == Type::Str { owned(taken) } else { coerce(taken, ret, span)? };
            }
            TStmt::ReturnPair(v @ None, _, _) if ret != Type::Unit => *v = Some(zero(ret, span)),
            TStmt::If(_, a, b) => {
                convert_returns(a, ret, span)?;
                convert_returns(b, ret, span)?;
            }
            TStmt::Loop { body, .. } => convert_returns(body, ret, span)?,
            TStmt::Select { cases, default } => {
                for case in cases {
                    convert_returns(&mut case.body, ret, span)?;
                }
                if let Some(b) = default {
                    convert_returns(b, ret, span)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}


/// The name of a list or map type with `str` for its text, as the program writes it.
pub(crate) fn texts(t: Type) -> String {
    let name = t.name();
    let mut out = String::new();
    let mut rest = name.as_str();
    while let Some(at) = rest.find("String") {
        let before = rest[..at].chars().last();
        let after = rest[at + 6..].chars().next();
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        out.push_str(&rest[..at]);
        out.push_str(if word(before) || word(after) { "String" } else { "str" });
        rest = &rest[at + 6..];
    }
    out + rest
}

/// `l.push(x)` where `l` only reads the list.
fn read_only(method: &str, object: &Expr, span: Span) -> Diagnostic {
    let who = match &object.kind {
        ExprKind::Var(n) => format!("'{n}'"),
        _ => "this".to_string(),
    };
    Diagnostic::new(format!("cannot '{method}' through a read-only reference: {who} only reads what it refers to"), span).with_note(
        "an element of a `for` loop, a parameter without `&mut` and what a function keeps are read-only: change the original where it is (in a loop, by index: `g[i].push(x)`), take a `&mut` parameter, or change a copy made with .clone(); a variable that a function keeps and changes is shared when it has the type any (`let a: any = [1]`), as in Fogu 0.8",
    )
}

/// Why a reference to a top-level variable that functions use, or to a part of it, is refused.
const GLOBAL_BORROW: &str = "a function may replace or grow the top-level variable while the reference is in use: copy the value into a local, change it, and store it back (`let t = xs[0]; t += 1; xs[0] = t`), or make it a variable of main and pass it";
