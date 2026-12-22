//! Type checking with inference.
//!
//! A function without annotations is instantiated for each combination of types it is
//! called with (monomorphization). The return type is inferred from the body; with recursion,
//! the program is checked repeatedly until the return types stabilize.

mod any;

use super::ast::*;
use super::own::Share;
use crate::diag::{Diagnostic, Span};
use std::collections::{HashMap, HashSet};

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
    /// `fn(A): B`: a function and what it keeps, shared with reference counting.
    Fn(&'static FnType),
    /// `any`: its type is known only when the program runs; shared with reference counting.
    Any,
    /// `T?`: a `T` or `nil`; `any` already may be `nil`.
    Optional(&'static Type),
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
            Type::Optional(t) => return format!("{}?", t.name()),
            Type::Chan(t) => return format!("chan<{}>", t.name()),
            Type::Fn(f) => {
                let params: Vec<String> = f.params.iter().map(|t| t.name()).collect();
                let ret = if f.ret == Type::Unit { String::new() } else { format!(": {}", f.ret.name()) };
                return format!("fn({}){ret}", params.join(", "));
            }
            _ => {}
        }
        match self {
            Type::Ref(..) | Type::Ptr(..) | Type::List(_) | Type::Array(..) | Type::Map(..) | Type::Fallible(_) | Type::Optional(_) | Type::Chan(_) | Type::Fn(_) => unreachable!(),
            Type::Error => "error",
            Type::Struct(_, n) => n,
            Type::Int => "int",
            Type::Sized(k) => k.name(),
            Type::Float => "float",
            Type::F32 => "float32",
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
        matches!(self, Type::String | Type::Error | Type::Optional(_) | Type::Chan(_) | Type::Fn(_) | Type::Any) || self.is_compound()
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
    pub fn is_number(self) -> bool {
        self.is_int() || self.is_float()
    }
}

/// Type name, with Fogu 0.8's names as synonyms.
fn type_from_name(n: &str) -> Option<Type> {
    named_type(n, &[])
}

fn named_type(n: &str, structs: &[&'static str]) -> Option<Type> {
    use IntKind::*;
    // an element has to be a value: neither a view nor a reference
    // in a container, `str` is owned text
    let element = |t: &str| {
        let t = named_type(t, structs).filter(|t| !matches!(t, Type::Ref(..) | Type::Error))?;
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
            Type::Ref(..) | Type::Ptr(..) | Type::Error | Type::Optional(_) => return None,
            Type::Str => Type::String,
            t => t,
        };
        return Some(Type::Chan(intern(t)));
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
            let t = match named_type(rest, structs)? {
                Type::Ref(..) | Type::Ptr(..) | Type::Error | Type::Optional(_) | Type::Chan(_) => return None,
                Type::Str => Type::String,
                t => t,
            };
            return Some(any::optional(t));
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
                (true, Type::Ref(..) | Type::Str) => None,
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
        "str" => Type::Str,
        "String" => Type::String,
        "error" => Type::Error,
        "bytes" => Type::Bytes,
        _ => match structs.iter().position(|s| *s == n) {
            Some(i) => Type::Struct(i as u32, structs[i]),
            // the name that Fogu 0.8 gives it
            None if n == "buffer" => Type::Bytes,
            None if is_any(n) => Type::Any,
            None => return None,
        },
    })
}

/// `list`, `map` and `fn` without more, as Fogu 0.8 writes them, do not say what is inside.
fn is_any(name: &str) -> bool {
    matches!(name, "any" | "list" | "map" | "fn")
}

fn intern(t: Type) -> &'static Type {
    Box::leak(Box::new(t))
}

#[derive(Debug, Clone, Copy)]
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
    /// A copy with everything inside it, and why it is made.
    Copy(Box<TExpr>, Copied),
    Keys(Box<TExpr>),
    Values(Box<TExpr>),
    /// Key at the given position (for `for`).
    KeyAt(Box<TExpr>, Box<TExpr>),
    /// `nil` of type `error`.
    Nil,
    /// New channel with this buffer.
    /// A function as a value, with what it keeps from where it was made.
    Closure(usize, Vec<TExpr>),
    /// A call of a value that is a function.
    CallValue(Box<TExpr>, Vec<TExpr>),
    MakeChan(Box<TExpr>),
    /// `<-ch`: the value, or `nil` if the channel is closed.
    Recv(Box<TExpr>),
    Close(Box<TExpr>),
    /// A `T` as `T?`.
    Some(Box<TExpr>),
    /// The value of a copyable `T?` known not to be `nil`.
    Unwrap(Box<TExpr>),
    /// Copy of a `T?` read from a variable.
    CloneOpt(Box<TExpr>),
    /// `a ?? b`.
    Coalesce(Box<TExpr>, Box<TExpr>),
    /// `error(message)`: the error is the message itself, which now has this owner.
    MakeError(Box<TExpr>),
    /// `err != nil`.
    IsSome(Box<TExpr>),
    ErrorMessage(Box<TExpr>),
    /// `f()?`: the call and the variables to free if the error propagates.
    Try(Box<TExpr>, Vec<Place>),
    /// Any value as `any`, and back, which is checked when the program runs.
    ToAny(Box<TExpr>),
    /// With the name of the field that it is for, or "".
    /// What comes out of an `any`, the field it is for, and whether the program wrote `str` (shown in errors).
    FromAny(Box<TExpr>, String, bool),
    /// An operation of the runtime with `any`: `fogu_any_` and this name. It only looks at its arguments.
    AnyCall(&'static str, Vec<TExpr>),
    /// An `any` as the two results `(any, error)`.
    Split(Box<TExpr>),
}

/// Why a list, map or struct is copied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Copied {
    /// The program asked for it: `clone()`.
    Clone,
    /// A field or element that goes somewhere else, where the program wrote the type of one of the two places
    /// (`own::copy_part` makes it only there).
    Part,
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
    Send(TExpr, TExpr),
    Select { cases: Vec<TCase>, default: Option<Vec<TStmt>> },
}

#[derive(Debug, Clone)]
pub enum TOp {
    Receive(TExpr, Place),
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
    /// Locals whose type the program did not write: parameters and `let`s without a type.
    pub inferred: HashSet<usize>,
    /// The program wrote the type of what it returns.
    pub written_ret: bool,
    /// The function of the program that this is an instance of (not for `main` and functions without a name).
    pub origin: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct TExtern {
    pub name: String,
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
    /// Types of the fields of each struct.
    pub structs: Vec<Vec<Type>>,
    /// The structs that are in an `any` somewhere.
    pub classes: HashMap<u32, Class>,
    /// The names of the fields of each struct.
    pub field_names: Vec<Vec<String>>,
    /// The fields (struct, field) of a struct type that the program did not write (`p = new P()`).
    pub inferred_fields: HashSet<(usize, usize)>,
    /// The top-level variables declared with a `let` without a type.
    pub inferred_globals: HashSet<usize>,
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
    /// A parameter without a type.
    inferred: bool,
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
    /// Compound results that are only valid after the error is checked.
    unchecked: Vec<(usize, usize)>,
    /// `T?` locals known not to be `nil` at this point.
    narrowed: HashSet<usize>,
    /// What comes before a `?.`, already checked, by its place.
    tried: Vec<(Span, TExpr)>,
    /// What was known at each `break` and `continue` of the loop being checked.
    exits: Vec<HashSet<usize>>,
    /// Locals whose type the program did not write.
    inferred: HashSet<usize>,
}

/// A function that is also a value: its first parameters are what it keeps.
#[derive(Debug, Clone)]
pub struct Closure {
    pub function: usize,
    pub kept: Vec<Type>,
    /// The type of the value: the other parameters.
    pub ty: Type,
}

/// A function without a name; the first parameters are what it uses from around it.
#[derive(Clone)]
struct Lambda {
    function: Function,
    kept: usize,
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
    /// Declarations that receive owned text and are therefore `String`, or values of several types, `any`.
    promoted: any::Promoted,
    /// Variables that the function looks at with `typeof`, or compares with `nil`.
    examined: HashSet<String>,
    /// The `let`s without a type of a list or map literal: they may take the type of a `&` or `&mut` parameter.
    fresh: HashSet<Span>,
    /// For each block being checked: what each of its statements uses and declares, the first statement
    /// that comes after the one being checked (the loop itself, inside a loop, which comes back to it), and
    /// the frame and scope depth of the block.
    later: Vec<Later>,
    /// Inside what `fg` starts or `<-` sends: it goes to another task.
    sending: bool,
    /// The declarations of the lists and maps that `let b = a` gave a second name: each with the others.
    second: HashMap<Span, HashSet<Span>>,
    /// The `let`s without a type of a list or map, by name: one that `own` finds used after it was moved
    /// has a second name, and is an `any`, as in 0.8.9.
    untyped: Vec<(String, Span)>,
    /// Parameters without a type, (function, position), that are `any`: their function looks at what they are,
    /// and it is not correct with the type of the argument, or it gives a part of the argument somewhere else,
    /// which Fogu 0.8 shares (`own` says so: `Shared`).
    dynamic: HashSet<(usize, usize)>,
    /// The top-level variables declared with a `let` without a type.
    inferred_globals: HashSet<usize>,
    /// Inside the value of a `let` with a written type, which is a variable: `let b: list<int> = a` copies it.
    written_let: bool,
    externs: Vec<TExtern>,
    structs: Vec<StructInfo>,
    names: Vec<&'static str>,
}

#[derive(Clone)]
struct StructInfo {
    name: &'static str,
    fields: Vec<(String, Type, Option<Expr>)>,
    ctor: Option<usize>,
    /// Name -> (function, changes `self`).
    methods: HashMap<String, (usize, bool)>,
    /// The fields of text whose type the program did not write as `String` (`name = ""`, `name: str`): they
    /// take a `str` too, of which they keep a copy, as a `let` does.
    texts: Vec<String>,
    /// The fields whose type the program did not write.
    inferred: HashSet<usize>,
}

const BUILTINS: [&str; 4] = ["print", "len", "typeof", "error"];

/// Bytes for a native function, which takes an `i64` on every system; only the standard modules have them.
const HANDLE: Type = Type::Sized(IntKind::U64);

/// Builtin functions: `print`, `len`, `typeof` and one conversion per type name.
pub fn is_builtin(name: &str) -> bool {
    BUILTINS.contains(&name) || (name != "bool" && name != "buffer" && !is_any(name) && type_from_name(name).is_some())
}

/// The types that a pass may find for one declaration: `any`, `String` and one written list or map type
/// (with one of these, `promotion` gives the variable a type that is not promoted again); one more for safety.
const PROMOTIONS: usize = 4;

pub fn check(source: &Program, notes: &super::Seen) -> R<TProgram> {
    checked(source, notes).map(|(p, _)| p)
}

/// `check`, and how many passes it took.
fn checked(source: &Program, notes: &super::Seen) -> R<(TProgram, usize)> {
    let mut type_names = HashSet::new();
    for st in &source.structs {
        if is_builtin(&st.name) || st.name == "bool" || st.name == "String" || !type_names.insert(st.name.as_str()) {
            return fail(format!("'{}' is already declared", st.name), st.span);
        }
    }
    let names: Vec<&'static str> = source.structs.iter().map(|s| &*Box::leak(s.name.clone().into_boxed_str())).collect();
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
        let reserved = ["main", "exit", "write"].contains(&f.name.as_str())
            // `modules` refuses them in the files that are not of the standard library
            || f.name.starts_with("fogu_") && !f.name.starts_with("fogu_bytes_") && !super::stdlib::MODULES.iter().any(|m| f.name.starts_with(m.prefix))
            || f.name.starts_with("__");
        if reserved || !seen.insert(f.name.as_str()) || is_builtin(&f.name) {
            return fail(format!("'{}' is already declared or reserved", f.name), f.span);
        }
        let mut params = Vec::new();
        for p in &f.params {
            let t = p.ty.as_ref().expect("parser: extern parameters are typed");
            let ty = annotation(t, &names)?;
            if ty.is_owned() || matches!(ty, Type::Ref(..)) {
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
        externs.push(TExtern { name: f.name.clone(), params, ret });
    }
    let mut shared = HashSet::new();
    for f in &prog.functions {
        names_in(&f.body, f.params.iter().map(|p| p.name.clone()).collect(), &mut shared);
    }
    // `new` uses the default values in any place
    for d in prog.structs.iter().flat_map(|s| &s.fields).filter_map(|f| f.default.as_ref()) {
        names_in_expr(d, &HashSet::new(), &mut shared);
    }
    shared.extend(prog.inner_names.iter().cloned());
    let mut hints = HashMap::new();
    let mut promoted = any::Promoted::default();
    // parameters without a type that `own` found to be shared: `any` in every pass after
    let mut shared_params: HashSet<(usize, usize)> = HashSet::new();
    // passes that settle the return types (at most 16); a pass that fails is repeated only if it found
    // a new (declaration, type), and there are at most `PROMOTIONS` for each `let` without a type
    let mut passes = 0;
    let mut reruns = 0;
    let limit = 16 + PROMOTIONS * untyped_lets(prog);
    loop {
        if passes >= 16 {
            return fail("type inference did not converge: annotate the return types", Span::default());
        }
        if reruns > limit {
            let message = format!("internal error: the types of the variables did not settle after {limit} passes");
            return Err(Diagnostic::new(message, Span::default()).with_note("please report it, with the program"));
        }
        reruns += 1;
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
            promoted: promoted.clone(),
            examined: HashSet::new(),
            fresh: HashSet::new(),
            later: Vec::new(),
            sending: false,
            second: HashMap::new(),
            untyped: Vec::new(),
            dynamic: shared_params.clone(),
            inferred_globals: HashSet::new(),
            written_let: false,
            externs: externs.clone(),
            structs: structs.clone(),
            names: names.clone(),
        };
        let main = match c.run() {
            Ok(m) => m,
            // a promotion may fix the error: repeat
            Err(_) if c.promoted.len() > promoted.len() => {
                promoted = c.promoted;
                continue;
            }
            Err(e) => return Err(e),
        };
        let classes = c.classes(&main.body);
        let next: HashMap<_, _> = c.instances.iter().map(|(k, &i)| (k.clone(), c.functions[i].ret)).collect();
        if next == hints && c.promoted.len() == promoted.len() {
            if let Some((k, _)) = next.iter().find(|(_, t)| matches!(t, Type::Unknown | Type::Fallible(Type::Unknown))) {
                let f = c.lambdas.get(&k.0).map_or_else(|| &prog.functions[k.0], |l| &l.function);
                return fail(format!("cannot infer the return type of '{}': annotate it", f.name), f.span);
            }
            let structs = c.structs.iter().map(|s| s.fields.iter().map(|f| f.1).collect()).collect();
            let field_names = c.structs.iter().map(|s| s.fields.iter().map(|f| f.0.clone()).collect()).collect();
            let inferred_fields = c.structs.iter().enumerate().flat_map(|(i, s)| s.inferred.iter().map(move |&k| (i, k))).collect();
            let (mut more, untyped) = (c.promoted.clone(), std::mem::take(&mut c.untyped));
            let mut p = TProgram {
                closures: c.closures.into_values().collect(),
                classes,
                functions: c.functions,
                main,
                globals: c.globals,
                constants: c.constants,
                fixed: c.fixed,
                externs: c.externs,
                structs,
                field_names,
                inferred_fields,
                inferred_globals: c.inferred_globals,
            };
            match super::own::check(&mut p) {
                Ok(()) => return Ok((p, reruns)),
                Err(super::own::Error::Shared(Share::Parameter(function, k))) if shared_params.insert((function, k)) => {
                    // a part of a parameter without a type goes somewhere else: Fogu 0.8 shares it, so the
                    // parameter is an `any` (`own::copy_part`)
                    reruns += 1;
                    continue;
                }
                Err(super::own::Error::Shared(Share::Let(name, at, part))) => {
                    // the same of a `let` without a type: it is an `any`
                    let decl = untyped.iter().filter(|(n, d)| *n == name && d.start <= at.start).max_by_key(|(_, d)| d.start);
                    match decl {
                        Some((_, decl)) if !more.made_any(*decl) => {
                            more.insert(*decl, Type::Any);
                            promoted = more;
                            reruns += 1;
                            continue;
                        }
                        _ => return Err(super::own::unshared(&name, at, &part)),
                    }
                }
                Err(super::own::Error::Shared(Share::Parameter(..))) => {
                    return Err(Diagnostic::new("internal error: a part of a parameter without a type would be copied", Span::default())
                        .with_note("please report it, with the program"));
                }
                Err(super::own::Error::Refused(e)) => {
                    // a list or map without a type used after it went somewhere else (`let outer = [a]`, a
                    // closure): it has a second name, and is an `any`
                    // but not one that went to another task (`fg f(a)`, `c <- a`): it cannot be shared with it
                    let sent = e.note.as_deref().is_some_and(|n| n.contains(", to another task"));
                    let moved = e.message.strip_prefix("use of moved value '").and_then(|m| m.strip_suffix('\'')).filter(|_| !sent);
                    let at = e.related.unwrap_or(e.span);
                    let decl = moved.and_then(|name| untyped.iter().filter(|(n, d)| n == name && d.start <= at.start).max_by_key(|(_, d)| d.start));
                    let before = more.len();
                    if let Some((_, decl)) = decl {
                        more.insert(*decl, Type::Any);
                    }
                    if more.len() == before {
                        return Err(moved_message(e));
                    }
                    promoted = more;
                    reruns += 1;
                    continue;
                }
            }
        }
        hints = next;
        promoted = c.promoted;
        passes += 1;
    }
}

/// "use of moved value 'a'", where Fogu 0.8 shares the value: what is wrong, and what to write.
fn moved_message(e: Diagnostic) -> Diagnostic {
    let Some(name) = e.message.strip_prefix("use of moved value '").and_then(|m| m.strip_suffix('\'')) else { return e };
    let note = e.note.as_deref().unwrap_or("");
    if note.contains("String(") {
        return e;
    }
    let message = if note.contains(", to another task") {
        format!("use of moved value '{name}': it was sent to another task, which gets it, where Fogu 0.8 shares it; send {name}.clone() to send a copy, or do not use '{name}' after sending it")
    } else {
        format!("use of moved value '{name}': Fogu 0.8 shares it here; give '{name}' the type any to share it, or write {name}.clone() where it is moved to keep it here")
    };
    Diagnostic { message, ..e }
}

/// The `let`s without a type in the program: only their variables are promoted.
fn untyped_lets(prog: &Program) -> usize {
    fn stmts(v: &[Stmt]) -> usize {
        v.iter().map(stmt).sum()
    }
    fn stmt(s: &Stmt) -> usize {
        match &s.kind {
            StmtKind::Let { ty, init, .. } => usize::from(ty.is_none()) + expr(init),
            StmtKind::Assign { value: e, .. } | StmtKind::Expr(e) | StmtKind::Spawn(e) | StmtKind::LetPair { init: e, .. } => expr(e),
            StmtKind::Return(e) => e.as_ref().map_or(0, expr),
            StmtKind::ReturnPair(a, b) | StmtKind::Send { channel: a, value: b } | StmtKind::AssignThrough { target: a, value: b, .. } => expr(a) + expr(b),
            StmtKind::AssignField { object, value, .. } => expr(object) + expr(value),
            StmtKind::AssignIndex { object, index, value, .. } => expr(object) + expr(index) + expr(value),
            StmtKind::If { cond, then, els } => expr(cond) + stmts(then) + stmts(els),
            StmtKind::While { cond, body } => expr(cond) + stmts(body),
            StmtKind::For { start, end, body, .. } => expr(start) + expr(end) + stmts(body),
            StmtKind::ForIn { list, body, .. } => expr(list) + stmts(body),
            StmtKind::Loop { body } | StmtKind::Block(body) | StmtKind::Unsafe(body) => stmts(body),
            StmtKind::Select { cases, default } => {
                let op = |c: &SelectCase| match &c.op {
                    SelectOp::Receive { channel: e, .. } | SelectOp::Timeout(e) => expr(e),
                    SelectOp::Send { channel, value } => expr(channel) + expr(value),
                };
                cases.iter().map(|c| op(c) + stmts(&c.body)).sum::<usize>() + default.as_deref().map_or(0, stmts)
            }
            StmtKind::Break | StmtKind::Continue => 0,
        }
    }
    fn exprs(v: &[Expr]) -> usize {
        v.iter().map(expr).sum()
    }
    fn expr(e: &Expr) -> usize {
        match &e.kind {
            ExprKind::Lambda(f) => stmts(&f.body),
            ExprKind::Template(v) | ExprKind::Call(_, v) | ExprKind::New(_, v) | ExprKind::List(v) => exprs(v),
            ExprKind::Map(v) => v.iter().map(|(k, a)| expr(k) + expr(a)).sum(),
            ExprKind::Neg(a) | ExprKind::Not(a) | ExprKind::Ref(_, a) | ExprKind::Deref(a) | ExprKind::Field(a, _) => expr(a),
            ExprKind::Try(a) | ExprKind::Recv(a) => expr(a),
            ExprKind::MakeChan(_, a) => a.as_deref().map_or(0, expr),
            ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => expr(a) + expr(b),
            ExprKind::Ternary(a, b, c) => expr(a) + expr(b) + expr(c),
            ExprKind::MethodCall(o, _, v) | ExprKind::CallValue(o, v) => expr(o) + exprs(v),
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bool(_) | ExprKind::Var(_) => 0,
            ExprKind::Nil | ExprKind::Duration(_) => 0,
        }
    }
    let functions = prog.functions.iter().chain(prog.structs.iter().flat_map(|s| s.methods.iter().chain(&s.ctor)));
    let defaults = prog.structs.iter().flat_map(|s| &s.fields).filter_map(|f| f.default.as_ref());
    functions.map(|f| stmts(&f.body)).sum::<usize>() + stmts(&prog.main) + defaults.map(expr).sum::<usize>()
}

/// Turns methods and constructors into functions `Name.method(self: &Name, ...)` and
/// determines the type of each field.
fn methods(source: &Program, names: &[&'static str]) -> R<(Program, Vec<StructInfo>)> {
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
        let mut texts = Vec::new();
        let mut inferred = HashSet::new();
        for f in &st.fields {
            if fields.iter().any(|x| x.0 == f.name) {
                return fail(format!("duplicate field '{}'", f.name), f.span);
            }
            let ty = match (&f.ty, &f.default) {
                (Some(t), _) => match annotation(t, names)? {
                    // the struct owns its text
                    Type::Str => Type::String,
                    t => t,
                },
                (None, Some(d)) => match &d.kind {
                    ExprKind::Int(_) => Type::Int,
                    ExprKind::Neg(a) if matches!(a.kind, ExprKind::Int(_)) => Type::Int,
                    ExprKind::Neg(a) if matches!(a.kind, ExprKind::Float(_)) => Type::Float,
                    ExprKind::Float(_) => Type::Float,
                    ExprKind::Bool(_) => Type::Bool,
                    ExprKind::Str(_) | ExprKind::Template(_) => Type::String,
                    ExprKind::New(n, _) => named_type(n, names).unwrap_or(Type::Unknown),
                    _ => Type::Any,
                },
                (None, None) => Type::Any,
            };
            match ty {
                Type::Ref(..) | Type::Unknown => {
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
                _ => {}
            }
            let written_string = matches!(&f.ty, Some(t) if annotation(t, names)? == Type::String);
            if ty == Type::String && !written_string {
                texts.push(f.name.clone());
            }
            if f.ty.is_none() {
                inferred.insert(fields.len());
            }
            fields.push((f.name.clone(), ty, f.default.clone()));
        }
        let mut add = |f: &Function, mutable: bool| {
            let mut f = f.clone();
            f.name = format!("{}.{}", st.name, f.name);
            let this = format!("&{}{}", if mutable { "mut " } else { "" }, st.name);
            f.params.insert(0, Param { name: "self".into(), ty: Some((this, f.span)), span: f.span });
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
        infos.push(StructInfo { name: names[i], fields, ctor, methods: table, texts, inferred });
    }
    Ok((prog, infos))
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
            ExprKind::Try(a) | ExprKind::Ref(false, a) | ExprKind::Neg(a) | ExprKind::Not(a) | ExprKind::Deref(a) | ExprKind::Field(a, _) => self.expr(a),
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
            StmtKind::Assign { value, .. } => e(value),
            StmtKind::AssignThrough { target, value, .. } => e(target) || e(value),
            StmtKind::Expr(x) => e(x),
            StmtKind::If { cond, then, els } => e(cond) || any(then) || any(els),
            StmtKind::While { cond, body } => e(cond) || any(body),
            StmtKind::Loop { body } | StmtKind::Block(body) | StmtKind::Unsafe(body) => any(body),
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
            names_in(&f.body, bound.iter().cloned().chain(f.params.iter().map(|p| p.name.clone())).collect(), out)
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
        | ExprKind::Try(a)
        | ExprKind::Neg(a)
        | ExprKind::Not(a)
        | ExprKind::Ref(_, a)
        | ExprKind::Deref(a) => expr(a, bound, out),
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

/// Names that a function uses without declaring them (`bound` are those declared so far):
/// only these refer to top-level variables, which become globals.
pub fn names_in(stmts: &[Stmt], mut bound: HashSet<String>, out: &mut HashSet<String>) {
    use names_in_expr as expr;
    for s in stmts {
        match &s.kind {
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
            StmtKind::Expr(e) => expr(e, &bound, out),
            StmtKind::If { cond, then, els } => {
                expr(cond, &bound, out);
                names_in(then, bound.clone(), out);
                names_in(els, bound.clone(), out);
            }
            StmtKind::While { cond, body } => {
                expr(cond, &bound, out);
                names_in(body, bound.clone(), out);
            }
            StmtKind::Loop { body } | StmtKind::Block(body) | StmtKind::Unsafe(body) => names_in(body, bound.clone(), out),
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
                        SelectOp::Receive { var, channel } => {
                            expr(channel, &bound, out);
                            inner.extend(var.clone());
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
    stmts.iter().any(|s| match &s.kind {
        StmtKind::ReturnPair(..) => true,
        StmtKind::Select { cases, default } => {
            cases.iter().any(|c| has_return_pair(&c.body)) || default.as_ref().is_some_and(|b| has_return_pair(b))
        }
        StmtKind::If { then, els, .. } => has_return_pair(then) || has_return_pair(els),
        StmtKind::While { body, .. }
        | StmtKind::Loop { body }
        | StmtKind::For { body, .. }
        | StmtKind::ForIn { body, .. }
        | StmtKind::Block(body)
        | StmtKind::Unsafe(body) => has_return_pair(body),
        _ => false,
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
    narrowed: HashSet<usize>,
    unchecked: Vec<(usize, usize)>,
    exits: Vec<HashSet<usize>>,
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
        fr.narrowed.retain(|l| end.contains(l) && exits.iter().all(|e| e.contains(l)));
        fr.unchecked = self.unchecked;
    }
}

/// Names of variables that the block assigns to.
fn assigned(stmts: &[Stmt], out: &mut HashSet<String>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Assign { name, .. } => {
                out.insert(name.clone());
            }
            StmtKind::Select { cases, default } => {
                cases.iter().for_each(|c| assigned(&c.body, out));
                default.iter().for_each(|b| assigned(b, out));
            }
            StmtKind::If { then, els, .. } => {
                assigned(then, out);
                assigned(els, out);
            }
            StmtKind::While { body, .. }
            | StmtKind::Loop { body }
            | StmtKind::For { body, .. }
            | StmtKind::ForIn { body, .. }
            | StmtKind::Block(body)
            | StmtKind::Unsafe(body) => assigned(body, out),
            _ => {}
        }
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

/// The type of what a function returns, when it returns values of these two.
fn joined(a: Type, b: Type) -> Option<Type> {
    use Type::*;
    Some(match (a, b) {
        (a, b) if a == b => a,
        (Any, b) if any::convertible(b) => Any,
        (a, Any) if any::convertible(a) => Any,
        (a, b) if a.is_text() && b.is_text() => String,
        (a, Unknown) | (Unknown, a) => a,
        (Optional(Unknown), b @ Optional(_)) => b,
        (a @ Optional(_), Optional(Unknown)) => a,
        (Optional(Unknown), b) => Optional(intern(b)),
        (a, Optional(Unknown)) => Optional(intern(a)),
        (a @ Optional(t), b) if *t == b || (*t == String && b == Str) => a,
        (a, b @ Optional(t)) if *t == a || (*t == String && a == Str) => b,
        (a, b) if any::convertible(a) && any::convertible(b) => Any,
        _ => return None,
    })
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
    let d = Diagnostic::new(format!("{what} no method '{name}'"), span);
    // `startsWith` of other languages
    let snake: String = name.chars().flat_map(|c| if c.is_uppercase() { vec!['_', c.to_ascii_lowercase()] } else { vec![c] }).collect();
    let known = super::stdlib::METHODS.contains(&snake.as_str()) && snake != name;
    Err(if known { d.with_note(format!("it is called '{snake}'")) } else { d })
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
fn return_type(t: &(String, Span), structs: &[&'static str]) -> R<Type> {
    let Some(inner) = t.0.strip_prefix('(').and_then(|r| r.strip_suffix(",error)")) else {
        return annotation(t, structs);
    };
    let value = annotation(&(inner.to_string(), t.1), structs)?;
    if matches!(value, Type::Ref(..) | Type::Error) {
        return fail(format!("a function cannot return ({}, error)", value.name()), t.1);
    }
    Ok(Type::Fallible(intern(value)))
}

fn annotation(t: &(String, Span), structs: &[&'static str]) -> R<Type> {
    match named_type(&t.0, structs) {
        Some(ty) => Ok(ty),
        None => fail(
            format!("unknown or unsupported type '{}' (int, i8..i64, u8..u64, float, float32, char, bool, str, String, &T, &mut T, *T, *mut T)", t.0),
            t.1,
        ),
    }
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
    if let Type::Optional(inner) = want {
        if e.ty == *inner || (*inner == Type::String && e.ty == Type::Str) {
            let e = if e.ty == Type::Str { owned(e) } else { e };
            return Ok(TExpr { kind: TKind::Some(Box::new(e)), ty: want, span });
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
    Err(d)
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

/// Structs, functions and references are not printed, nor what has them.
fn printable(t: Type) -> bool {
    match t {
        Type::Ref(..) | Type::Ptr(..) | Type::Struct(..) | Type::Chan(_) | Type::Fn(_) => false,
        Type::Map(_, v) => printable(*v),
        Type::Optional(t) => printable(*t),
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
        _ => TExpr { kind: TKind::Copy(Box::new(e), Copied::Clone), ty, span },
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

/// An error is not ignored: the pair can only be received with `v, err` or `?`.
fn not_fallible(t: &TExpr) -> R<()> {
    if matches!(t.ty, Type::Fallible(_)) {
        return fail("this call can fail: receive it with 'const v, err = ...' or propagate with '?'", t.span);
    }
    Ok(())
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

impl<'a> Checker<'a> {
    fn run(&mut self) -> R<TFunction> {
        let prog = self.prog;
        let mut fr = Frame { scopes: vec![HashMap::new()], ..Frame::default() };
        let mut body = self.stmts(&mut fr, &prog.main)?;
        body.push(TStmt::Drop { places: scoped(&fr, 0), end: true });
        // functions with all parameters annotated are checked even without calls
        for (i, f) in prog.functions.iter().enumerate() {
            if f.params.iter().all(|p| p.ty.is_some()) {
                let types = f.params.iter().map(|p| annotation(p.ty.as_ref().unwrap(), &self.names)).collect::<R<Vec<_>>>()?;
                self.instantiate(i, types, f.span)?;
            }
        }
        let (locals, boxed, inferred) = (fr.locals, fr.boxed, fr.inferred);
        Ok(TFunction { name: "main".into(), params: Vec::new(), ret: Type::Unit, locals, boxed, body, inferred, written_ret: false, origin: None })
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
        self.depth += 1;
        if self.depth > 100 || self.functions.len() > 2000 {
            return fail("too many function instances: annotate the parameter types", span);
        }
        let lambda = self.lambdas.get(&idx).cloned();
        let f = lambda.as_ref().map_or_else(|| &self.prog.functions[idx], |l| &l.function);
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
            params: key.1.clone(),
            ret: initial,
            locals: Vec::new(),
            boxed: HashSet::new(),
            body: Vec::new(),
            inferred: HashSet::new(),
            written_ret: declared.is_some(),
            origin: lambda.is_none().then_some(idx),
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
            ..Frame::default()
        };
        for (k, (p, ty)) in f.params.iter().zip(&key.1).enumerate() {
            let place = Place::Local(fr.locals.len());
            fr.locals.push((p.name.clone(), *ty));
            if p.ty.is_none() {
                fr.inferred.insert(fr.locals.len() - 1);
            }
            self.note(&p.name, p.span, *ty);
            // what it keeps is a copy: to change it would do nothing outside
            fr.scopes[0].insert(p.name.clone(), Var { place, ty: *ty, mutable: k >= kept, decl: None, constant: false, inferred: p.ty.is_none() });
        }
        let outside = std::mem::take(&mut self.examined);
        let mut body = self.stmts(&mut fr, &f.body)?;
        self.examined = outside;
        body.push(TStmt::Drop { places: scoped(&fr, 0), end: true });

        let mut ret = fr.declared_ret;
        let mut ends_with_nil = false;
        if ret.is_none() {
            let none = Type::Optional(&Type::Unknown);
            let some = fr.returns.iter().any(|r| r.0 != Type::Unit);
            if some && !fallible && !always_returns(&f.body) {
                // the paths without `return` give `nil`
                ends_with_nil = true;
                fr.returns.push((none, f.span));
            }
            for &(t, at) in &fr.returns {
                let t = if some && t == Type::Unit { none } else { t };
                ret = Some(match ret {
                    None => t,
                    Some(a) => joined(a, t).ok_or_else(|| Diagnostic::new(format!("'{}' returns both {} and {}", f.name, a.name(), t.name()), at))?,
                });
            }
        }
        match ret {
            Some(Type::Optional(Type::Unknown)) => ret = Some(Type::Any),
            Some(Type::Optional(Type::Str)) => ret = Some(Type::Optional(&Type::String)),
            Some(Type::Any) if !always_returns(&f.body) => ends_with_nil = true,
            _ => {}
        }
        let value = ret.unwrap_or(Type::Unit);
        if let Type::Ref(_, to) = value {
            // a parameter without a type is lent by the caller: returned, Fogu 0.8 gives the same value back,
            // so the call is checked again with those parameters as `any`, which share it (`user_call`)
            for (p, t) in f.params.iter().zip(&key.1) {
                if p.ty.is_none() && matches!(t, Type::Ref(..)) {
                    self.examined.insert(p.name.clone());
                }
            }
            let what = if lambda.is_some() { "what the function keeps, or a parameter, is only lent to it".to_string() } else { format!("'{}' only borrows what it returns (a parameter without a type, or what it keeps)", f.name) };
            let note = if lambda.is_some() {
                // Fogu 0.8 gives back the variable that the function keeps, shared: an any shares it too
                "give what the function keeps the type any (`let a: any = [1]`) to share it, as Fogu 0.8 does, or return a .clone() of it".to_string()
            } else {
                format!(
                    "write the types, as in `fn {}(a: {}): {}`, to take and give back the value itself, or return a .clone() of it",
                    f.name.rsplit('.').next().unwrap_or(&f.name),
                    texts(*to),
                    texts(*to)
                )
            };
            return Err(Diagnostic::new(format!("references cannot be returned: {what}"), f.span).with_note(note));
        }
        let ret = if fallible { Type::Fallible(intern(value)) } else { value };
        if ends_with_nil {
            body.push(TStmt::Return(Some(any::nil(f.span)), Vec::new()));
        } else if ret != Type::Unit && !always_returns(&f.body) {
            return fail(format!("'{}' does not return a value on every path", f.name), f.span);
        }
        convert_returns(&mut body, value, f.span)?;
        let t = &mut self.functions[id];
        t.ret = ret;
        t.locals = fr.locals;
        t.boxed = fr.boxed;
        t.body = body;
        t.inferred = fr.inferred;
        self.depth -= 1;
        Ok((id, ret))
    }

    fn stmts(&mut self, fr: &mut Frame, stmts: &[Stmt]) -> R<Vec<TStmt>> {
        let mut out = Vec::new();
        // the first error that a promotion may cure: the pass goes on to find the other promotions that the
        // next pass would need, so a program does not take a pass for each one
        let mut cured = None;
        let names: std::rc::Rc<Vec<(HashSet<String>, Vec<String>)>> = std::rc::Rc::new(
            stmts
                .iter()
                .map(|s| {
                    let mut used = HashSet::new();
                    names_in(std::slice::from_ref(s), HashSet::new(), &mut used);
                    let declares = match &s.kind {
                        StmtKind::Let { name, .. } => vec![name.clone()],
                        StmtKind::LetPair { value, error, .. } => vec![value.clone(), error.clone()],
                        _ => vec![],
                    };
                    (used, declares)
                })
                .collect(),
        );
        let (frame, depth) = (fr as *const Frame as usize, fr.scopes.len());
        for (i, s) in stmts.iter().enumerate() {
            let before = self.promoted.len();
            let repeats = matches!(s.kind, StmtKind::While { .. } | StmtKind::Loop { .. } | StmtKind::For { .. } | StmtKind::ForIn { .. });
            self.later.push(Later { names: names.clone(), from: if repeats { i } else { i + 1 }, frame, depth });
            let r = self.stmt(fr, s, &mut out);
            self.later.pop();
            if let Err(e) = r {
                let declares = !matches!(s.kind, StmtKind::Expr(_) | StmtKind::Assign { .. } | StmtKind::AssignField { .. } | StmtKind::AssignIndex { .. });
                if self.promoted.len() == before || declares {
                    return Err(cured.unwrap_or(e));
                }
                cured.get_or_insert(e);
                continue;
            }
            // receiving an error and never looking at it is the same as ignoring it
            if let StmtKind::LetPair { error, .. } = &s.kind {
                if error != "_" && !self.shared.contains(error) {
                    let mut used = HashSet::new();
                    names_in(&stmts[i + 1..], HashSet::new(), &mut used);
                    if !used.contains(error) {
                        return fail(format!("the error '{error}' is never used: check it, or write '_' to discard it"), s.span);
                    }
                }
            }
        }
        match cured {
            Some(e) => Err(e),
            None => Ok(out),
        }
    }

    /// Is this variable used after the statement being checked, in its block or in one around it? Only
    /// where the name is this variable: not in the blocks around the one that declares it, nor after
    /// another variable of the same name is declared. In another frame (a function value) any use counts.
    fn used_later(&self, fr: &Frame, e: &Expr) -> bool {
        let ExprKind::Var(name) = &e.kind else { return false };
        let here = fr as *const Frame as usize;
        // the depth of the block that declares it: its scope is at `depth - 1`
        let declared = fr.scopes.iter().rposition(|s| s.contains_key(name)).map_or(0, |at| at + 1);
        self.later.iter().any(|l| {
            if l.frame == here && l.depth < declared {
                return false;
            }
            for (used, declares) in &l.names[l.from..] {
                if used.contains(name) {
                    return true;
                }
                if l.frame == here && declares.contains(name) {
                    break;
                }
            }
            false
        })
    }

    fn block(&mut self, fr: &mut Frame, stmts: &[Stmt]) -> R<Vec<TStmt>> {
        fr.scopes.push(HashMap::new());
        let r = self.stmts(fr, stmts).map(|mut body| {
            let places = scoped(fr, fr.scopes.len() - 1);
            if !places.is_empty() {
                body.push(TStmt::Drop { places, end: true });
            }
            body
        });
        fr.scopes.pop();
        r
    }

    fn declare(&mut self, fr: &mut Frame, name: &str, ty: Type, mutable: bool, span: Span) -> R<Place> {
        let top = !fr.in_function && fr.scopes.len() == 1;
        if fr.scopes.last().unwrap().contains_key(name) || (top && self.prog.functions.iter().any(|f| f.name == name))
        {
            return fail(format!("'{name}' is already declared in this scope"), span);
        }
        let constant = ty == Type::String && !mutable && self.prog.constants.contains(name);
        let place = if top && (constant || self.shared.contains(name)) {
            self.globals.push(ty);
            let place = Place::Global(self.globals.len() - 1);
            if constant {
                self.constants.insert(self.globals.len() - 1);
            }
            if !mutable {
                self.fixed.insert(self.globals.len() - 1);
            }
            self.global_names.insert(name.to_string(), Var { place, ty, mutable, decl: None, constant: !mutable, inferred: false });
            place
        } else {
            fr.locals.push((name.to_string(), ty));
            Place::Local(fr.locals.len() - 1)
        };
        fr.scopes.last_mut().unwrap().insert(name.to_string(), Var { place, ty, mutable, decl: None, constant: !mutable, inferred: false });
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
            if w.params.len() != params.len() {
                return fail(format!("this function takes {} argument(s), but its place wants {}", params.len(), w.params.len()), span);
            }
        }
        params.iter().enumerate().map(|(i, p)| match (&p.ty, want) {
            (Some(t), _) => annotation(t, &self.names),
            (None, Some(w)) => Ok(w.params[i]),
            (None, None) => Ok(Type::Any),
        }).collect()
    }

    fn closure(&mut self, idx: usize, kept: Vec<TExpr>, types: Vec<Type>, params: Vec<Type>, want: Option<&FnType>, span: Span) -> R<TExpr> {
        let (id, ret) = self.instantiate(idx, types, span)?;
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
        let mut used = HashSet::new();
        names_in(&f.body, f.params.iter().map(|p| p.name.clone()).collect(), &mut used);
        let mut used: Vec<String> = used.into_iter().collect();
        used.sort();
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
                _ if matches!(v.kind, TKind::Deref(_)) => return refused("which belongs to something else"),
                Type::Optional(t) => {
                    let ty = v.ty;
                    let copy = is_place(&v) && *t == Type::String;
                    (if copy { TExpr { kind: TKind::CloneOpt(Box::new(v)), ty, span } } else { v }, Type::Ref(false, intern(ty)))
                }
                ty if ty.is_compound() => (v, Type::Ref(false, intern(ty))),
                ty => (v, ty),
            };
            names.push(Param { name, ty: None, span });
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
        self.lambdas.insert(idx, Lambda { function, kept: count, ret });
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
        fail(format!("undefined variable '{name}'"), span)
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
            return fail("'?' already takes the error: write 'const v = f()?'", init.span);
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
        if ty.is_compound() && !matches!(ty, Type::Optional(_)) && value != "_" {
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
            StmtKind::Let { name, mutable, ty, init } => {
                let want = ty.as_ref().map(|t| annotation(t, &self.names)).transpose()?;
                let promote = if want.is_none() { self.promotion(s.span) } else { None };
                if want.is_none() && matches!(&init.kind, ExprKind::List(_) | ExprKind::Map(_)) {
                    self.fresh.insert(s.span);
                }
                let v = match want {
                    // `let b: list<int> = a`: the program wrote the type of `b`, which asks for a copy
                    Some(t) if matches!(init.kind, ExprKind::Var(_)) => {
                        self.written_let = true;
                        let v = self.value_as(fr, init, t);
                        self.written_let = false;
                        v?
                    }
                    Some(t) => self.value_as(fr, init, t)?,
                    None => {
                        let v = self.value(fr, init)?;
                        // `let r = g[0]` of a list of lists without a written type: in Fogu 0.8 `r` is that
                        // row, so `g` is an `any`, and so is `r`; with a written type it is a copy
                        if matches!(v.ty, Type::List(_) | Type::Map(..) | Type::Struct(..)) {
                            self.share_root(fr, init);
                        }
                        // `let b = a`: if `a` is used after it, the two are the same list, as in Fogu 0.8; if not,
                        // it is a move, and the list keeps its type
                        if matches!(v.ty, Type::List(_) | Type::Map(..) | Type::Any) && self.used_later(fr, init) {
                            if matches!(v.ty, Type::List(_) | Type::Map(..)) {
                                self.loosen_variable(fr, init);
                            }
                            self.second_name(fr, init, s.span);
                        }
                        match promote {
                            Some(to) => self.value_as(fr, init, to)?,
                            None => v,
                        }
                    }
                };
                let mut v = v;
                if want.is_none() && v.ty == Type::String && matches!(v.kind, TKind::Index(..) | TKind::Field(..)) {
                    // `let t = a.name` of a `String` field or element is a copy, as the specification says: `t`
                    // does not change with `a.name`, and does not keep `a` borrowed
                    v = owned(v);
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
                let place = self.declare(fr, name, vty, *mutable, s.span)?;
                if want.is_none() && matches!(vty, Type::List(_) | Type::Map(..)) && any::convertible(vty) {
                    self.untyped.push((name.clone(), s.span));
                }
                if matches!((vty, place), (Type::Ref(..), Place::Global(_))) {
                    return fail("a reference cannot be a variable that functions use", s.span);
                }
                if want.is_none() {
                    match place {
                        Place::Local(l) => {
                            fr.inferred.insert(l);
                        }
                        Place::Global(g) => {
                            self.inferred_globals.insert(g);
                        }
                    }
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
            StmtKind::Spawn(e) => {
                self.sending = true;
                let call = self.spawn(fr, e);
                self.sending = false;
                let call = call?;
                out.push(TStmt::Spawn(call));
            }
            StmtKind::Send { channel, value } => {
                let (c, element) = self.channel(fr, channel)?;
                self.sending = true;
                let v = self.message(fr, value, element);
                self.sending = false;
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
                    out.push(TStmt::Return(Some(pair), scoped(fr, 0)));
                    return Ok(());
                }
                if !fr.fallible {
                    return fail("this function does not return (T, error)", s.span);
                }
                let v = match (&first.kind, fr.declared_ret) {
                    // `return nil, nil` is a success whose value is `nil`
                    (ExprKind::Nil, Some(want)) if matches!(second.kind, ExprKind::Nil) && !takes_nil(want) => {
                        return fail(format!("'nil' does not fit in {}: only an optional (T?), an any, an error or a pointer can be nil", want.name()), first.span);
                    }
                    (ExprKind::Nil, _) => None,
                    (_, Some(want)) => Some(self.value_as(fr, first, want)?),
                    (_, None) => Some(self.value(fr, first)?),
                };
                let err = self.value_as(fr, second, Type::Error)?;
                if let Some(v) = &v {
                    fr.returns.push((v.ty, s.span));
                }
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
                let may_promote = var.ty == Type::Str && var.decl.is_some();
                // `nil` into a variable whose type was inferred, not written: it is an `any`, as in 0.8.9
                let nil_widens = op.is_none() && matches!(value.kind, ExprKind::Nil) && var.decl.is_some() && !takes_nil(var.ty);
                if matches!(var.ty, Type::List(_) | Type::Map(..)) {
                    self.loosen_variable(fr, value);
                }
                let v = match op {
                    Some(op) => {
                        let lhs = self.value(fr, &Expr { kind: ExprKind::Var(name.clone()), span: s.span })?;
                        let rhs = self.adopt(fr, value, lhs.ty)?;
                        self.binary(*op, lhs, rhs, s.span)?
                    }
                    None if may_promote => self.value(fr, value)?,
                    None if nil_widens => any::nil(value.span),
                    None => self.value_as(fr, value, var.ty)?,
                };
                // what comes out of an `any` may be of any type: so is the variable
                if v.ty == Type::Any || matches!(v.kind, TKind::FromAny(..)) {
                    if let Some(decl) = var.decl.filter(|_| any::convertible(var.ty)) {
                        self.promote(decl, Type::Any);
                    }
                }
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
                if may_promote && v.ty == Type::String {
                    self.promote(var.decl.unwrap(), Type::String);
                    out.push(TStmt::Assign(var.place, v));
                } else {
                    out.push(TStmt::Assign(var.place, coerce(v, var.ty, value.span)?));
                }
            }
            StmtKind::AssignField { object, field, op, value } => {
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
                    // a field of text without a written `String` keeps a copy of any text, as a `let` does
                    None if want == Type::String && self.structs[id as usize].texts.contains(field) => {
                        let v = self.value_as(fr, value, Type::Str)?;
                        if v.ty == Type::Str { owned(v) } else { v }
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
                        self.binary(*op, lhs, rhs, span).inspect_err(|_| self.loosen(fr, object))?
                    }
                    None => self.value_into(fr, object, value, want)?,
                };
                out.push(TStmt::SetIndex(obj, at, coerce(v, want, value.span)?));
            }
            StmtKind::ForIn { index, var, list, body } => {
                let before = Known::of(fr);
                self.widen(fr, body);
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
                        let instead = if matches!(a.ty, Type::Fn(_)) { "call it" } else { "print its fields or '*r'" };
                        return fail(format!("cannot print a {}: {instead}", a.ty.name()), a.span);
                    }
                    out.push(TStmt::Print(args));
                }
                _ => {
                    let t = self.expr(fr, e)?;
                    not_fallible(&t)?;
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
                let before = fr.unchecked.clone();
                let narrowed = fr.narrowed.clone();
                self.checked(fr, &yes);
                self.narrow(fr, &some_yes);
                let a = self.block(fr, then)?;
                let after_then = std::mem::replace(&mut fr.narrowed, narrowed);
                fr.unchecked = before.clone();
                self.checked(fr, &no);
                self.narrow(fr, &some_no);
                let b = self.block(fr, els)?;
                fr.unchecked = before;
                // what is known after the `if` is what the branches that continue guarantee
                if always_exits(els) {
                    fr.narrowed = after_then;
                } else if !always_exits(then) {
                    fr.narrowed.retain(|l| after_then.contains(l));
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
                    fr.scopes.last_mut().unwrap().insert(var.clone(), Var { place, ty: ity, mutable: false, decl: None, constant: false, inferred: false });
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
                    out.push(TStmt::Return(v.map(|v| coerce(v, want, s.span)).transpose()?, scoped(fr, 0)));
                } else {
                    out.push(TStmt::Return(v, scoped(fr, 0)));
                }
                fr.returns.push((t, s.span));
            }
        }
        Ok(())
    }

    /// Expression whose type is required by the context: literals adopt it.
    fn value_as(&mut self, fr: &mut Frame, e: &Expr, want: Type) -> R<TExpr> {
        let v = self.value_as_of(fr, e, want)?;
        // a part of a list or map without a written type into an `any` (a parameter without a type): shared, as
        // in Fogu 0.8, and not a copy
        if let TKind::ToAny(inner) = &v.kind {
            if matches!(inner.ty, Type::List(_) | Type::Map(..)) {
                self.share_root(fr, e);
            }
        }
        if matches!(v.kind, TKind::FromAny(..)) && matches!(v.ty, Type::List(_) | Type::Map(..)) {
            self.copied_out(fr, e, v.ty)?;
        }
        Ok(v)
    }

    /// `g[0]`, `m["k"]`, `g[0][1]`, given where Fogu 0.8 would share it: the variable `g`, if it is a list or
    /// map whose type was inferred (not written), is an `any`, whose parts are shared.
    fn share_root(&mut self, fr: &Frame, e: &Expr) {
        let mut root = e;
        let mut part = false;
        while let ExprKind::Index(a, _) | ExprKind::Field(a, _) = &root.kind {
            root = a;
            part = true;
        }
        let ExprKind::Var(name) = &root.kind else { return };
        if !part {
            return;
        }
        if let Some(Var { ty: Type::List(_) | Type::Map(..), decl: Some(_), .. }) = self.variable(fr, name) {
            self.loosen(fr, root);
        }
    }

    /// `let b = a`, and `a` is used after it: the two names are the same list.
    fn second_name(&mut self, fr: &Frame, a: &Expr, b: Span) {
        let ExprKind::Var(name) = &a.kind else { return };
        let Some(Var { decl: Some(a), .. }) = self.variable(fr, name) else { return };
        let mut all: HashSet<Span> = self.second.get(&a).cloned().unwrap_or_default();
        all.extend([a, b]);
        all.extend(self.second.get(&b).cloned().unwrap_or_default());
        for d in &all {
            self.second.insert(*d, all.clone());
        }
    }

    /// A list or map that is an `any` (a literal without a type, or one with a second name) given to a place of
    /// a type (a parameter, a field, an element), which keeps a copy: if it, or another name of it, is used
    /// after it, Fogu 0.8 would have shared it there, and the copy would go unseen. So it is refused.
    fn copied_out(&mut self, fr: &Frame, e: &Expr, to: Type) -> R<()> {
        let ExprKind::Var(name) = &e.kind else { return Ok(()) };
        if self.written_let && !self.sending {
            return Ok(());
        }
        let Some(Var { ty: Type::Any, decl: Some(decl), .. }) = self.variable(fr, name) else { return Ok(()) };
        if !self.fresh.contains(&decl) && !self.promoted.made_any(decl) && !self.second.contains_key(&decl) {
            return Ok(());
        }
        // the names that are this list here: this one, and those that `let b = a` gave it
        let mut names = vec![name.clone()];
        if let Some(group) = self.second.get(&decl) {
            for (n, v) in fr.scopes.iter().flat_map(|s| s.iter()) {
                if n != name && v.decl.is_some_and(|d| group.contains(&d)) && self.variable(fr, n).and_then(|v| v.decl) == v.decl {
                    names.push(n.clone());
                }
            }
        }
        names.sort();
        names.dedup();
        let probe = |n: &String| Expr { kind: ExprKind::Var(n.clone()), span: e.span };
        let Some(later) = names.iter().find(|n| self.used_later(fr, &probe(n))) else { return Ok(()) };
        let kind = if matches!(to, Type::Map(..)) { "map" } else { "list" };
        let message = match (self.sending, later == name) {
            (true, true) => format!("'{name}' is used after it was sent to another task, which gets a copy: send {name}.clone() to send a copy, or do not use '{name}' after sending it"),
            (true, false) => format!("'{name}' shares its {kind} with '{later}': a task cannot get a shared {kind}; send {name}.clone() to send a copy, or do not use '{later}' after sending"),
            (false, true) => format!("'{name}' is used after it was given to a {} (which keeps a copy): write {name}.clone() to give a copy, or give it the type any", texts(to)),
            (false, false) => format!("'{name}' shares its {kind} with '{later}', which is used after '{name}' was given to a {} (which keeps a copy): write {name}.clone() to give a copy, or give it the type any", texts(to)),
        };
        fail(message, e.span)
    }

    fn value_as_of(&mut self, fr: &mut Frame, e: &Expr, want: Type) -> R<TExpr> {
        use BinOp::*;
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
        self.promote_to(fr, e, want)?;
        if let Some(made) = self.options(fr, e, want) {
            return made;
        }
        if want == Type::Any && matches!(e.kind, ExprKind::Var(_)) {
            let v = self.value(fr, e)?;
            self.share(fr, e, v.ty)?;
            return coerce(v, want, e.span);
        }
        if want == Type::Any {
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
            ExprKind::Binary(op @ (Add | Sub | Mul | Div | Rem | Pow), a, b) if want.is_number() => {
                let a = self.value_as(fr, a, want)?;
                let b = self.value_as(fr, b, want)?;
                self.binary(*op, a, b, e.span)
            }
            ExprKind::Ternary(c, a, b) => {
                let c = self.condition(fr, c)?;
                let a = self.value_as(fr, a, want)?;
                let b = self.value_as(fr, b, want)?;
                let ty = if a.ty == Type::String || b.ty == Type::String { Type::String } else { want };
                // a `String` result has to be owned on both sides
                let own = |v: TExpr| if ty == Type::String && v.ty == Type::Str { owned(v) } else { v };
                let (a, b) = (own(a), own(b));
                Ok(TExpr { kind: TKind::Ternary(Box::new(c), Box::new(a), Box::new(b)), ty, span: e.span })
            }
            _ => {
                let v = self.value(fr, e)?;
                coerce(v, want, e.span)
            }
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
    /// Only the variable itself: in `g.inner != nil`, `g` stays checked.
    fn raw(&mut self, fr: &mut Frame, e: &Expr) -> R<TExpr> {
        let ExprKind::Var(n) = &e.kind else { return self.value(fr, e) };
        let local = match fr.scopes.iter().rev().find_map(|s| s.get(n.as_str())) {
            Some(Var { place: Place::Local(l), .. }) => Some(*l),
            _ => None,
        };
        let was = local.is_some_and(|l| fr.narrowed.remove(&l));
        let r = self.value(fr, e);
        if was {
            fr.narrowed.insert(local.unwrap());
        }
        r
    }

    /// From now on the variables in `names` are known not to be `nil`.
    fn narrow(&self, fr: &mut Frame, names: &[&str]) {
        for n in names {
            let found = fr.scopes.iter().rev().find_map(|s| s.get(*n));
            if let Some(Var { place: Place::Local(l), ty, .. }) = found {
                if matches!(ty.inner_ref(), Type::Optional(_)) {
                    fr.narrowed.insert(*l);
                }
            }
        }
    }

    /// Before a loop (and after it) nothing is known about the variables it changes.
    fn widen(&self, fr: &mut Frame, body: &[Stmt]) {
        let mut names = HashSet::new();
        assigned(body, &mut names);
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
        match c.ty {
            Type::Chan(t) => Ok((c, *t)),
            Type::Any => Ok((any::from_any(c, Type::Chan(&Type::Any), e.span)?, Type::Any)),
            t => fail(format!("expected a channel, got {}", t.name()), e.span),
        }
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
        if let ExprKind::Duration(ns) = e.kind {
            let ns = i64::try_from(ns).map_err(|_| Diagnostic::new("duration is too long", span))?;
            return Ok(TExpr { kind: TKind::Int(ns), ty: Type::Int, span });
        }
        let ms = self.value_as(fr, e, Type::Int)?;
        let million = TExpr { kind: TKind::Int(1_000_000), ty: Type::Int, span };
        Ok(TExpr { kind: TKind::Binary(BinOp::Mul, Box::new(ms), Box::new(million)), ty: Type::Int, span })
    }

    fn spawn(&mut self, fr: &mut Frame, e: &Expr) -> R<TExpr> {
        let ExprKind::Call(name, args) = &e.kind else {
            return fail("'fg' launches a function call: fg f(...)", e.span);
        };
        if self.variable(fr, name).is_some_and(|v| v.ty == Type::Any) {
            let f = self.value(fr, &Expr { kind: ExprKind::Var(name.clone()), span: e.span })?;
            let ty = Type::Fn(Box::leak(Box::new(FnType { params: vec![Type::Any; args.len()], ret: Type::Any })));
            return self.call_value(fr, name, any::from_any(f, ty, e.span)?, args, e.span);
        }
        if self.variable(fr, name).is_some_and(|v| matches!(v.ty.inner_ref(), Type::Fn(_))) {
            let call = self.call(fr, name, args, e.span)?;
            let TKind::CallValue(f, _) = &call.kind else { unreachable!("a value") };
            let Type::Fn(f) = f.ty else { unreachable!("checked: a function") };
            if let Some(t) = f.params.iter().find(|t| matches!(t, Type::Ref(..) | Type::Str | Type::Ptr(..))) {
                return fail(format!("a task cannot take {}: it would borrow from its creator", t.name()), e.span);
            }
            if matches!(f.ret, Type::Fallible(_)) {
                return fail(format!("the error of '{name}' would be lost: handle it in the task and send the result on a channel"), e.span);
            }
            return Ok(call);
        }
        let Some(idx) = self.prog.functions.iter().position(|f| f.name == *name) else {
            return fail(format!("'fg' needs a function of the program, not '{name}'"), e.span);
        };
        let f = self.prog.functions[idx].clone();
        let all = self.with_missing(&f.params, args, e.span)?;
        let args = &all[..];
        if f.params.len() != args.len() {
            return fail(format!("'{name}' takes {} argument(s), got {}", f.params.len(), args.len()), e.span);
        }
        // a task does not borrow: it receives copies or becomes the owner of the values
        let mut values = Vec::new();
        let mut types = Vec::new();
        for (p, a) in f.params.iter().zip(args) {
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
        let (id, ret) = self.instantiate(idx, types, e.span)?;
        if matches!(ret, Type::Fallible(_)) {
            return fail(format!("the error of '{name}' would be lost: handle it in the task and send the result on a channel"), e.span);
        }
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
            let op = match &case.op {
                SelectOp::Receive { var, channel } => {
                    let (c, element) = self.channel(fr, channel)?;
                    let ty = any::optional(element);
                    let name = var.as_deref().filter(|n| *n != "_").unwrap_or("$received");
                    fr.locals.push((name.to_string(), ty));
                    let place = Place::Local(fr.locals.len() - 1);
                    fr.scopes.last_mut().unwrap().insert(name.to_string(), Var { place, ty, mutable: false, decl: None, constant: false, inferred: false });
                    TOp::Receive(c, place)
                }
                SelectOp::Send { channel, value } => {
                    let (c, element) = self.channel(fr, channel)?;
                    TOp::Send(c, {
                        self.sending = true;
                        let v = self.message(fr, value, element);
                        self.sending = false;
                        v?
                    })
                }
                SelectOp::Timeout(d) => TOp::Timeout(self.duration(fr, d)?),
            };
            let body = self.stmts(fr, &case.body).map(|mut body| {
                let places = scoped(fr, fr.scopes.len() - 1);
                if !places.is_empty() {
                    body.push(TStmt::Drop { places, end: true });
                }
                (body, span)
            });
            fr.scopes.pop();
            typed.push(TCase { op, body: body?.0 });
            fr.narrowed = narrowed.clone();
            fr.unchecked = unchecked.clone();
        }
        let default = default.map(|b| self.block(fr, b)).transpose()?;
        fr.narrowed = narrowed;
        fr.unchecked = unchecked;
        out.push(TStmt::Select { cases: typed, default });
        Ok(())
    }

    fn coalesce(&mut self, fr: &mut Frame, a: &Expr, b: &Expr, span: Span) -> R<TExpr> {
        self.examine(a);
        let x = self.raw(fr, a)?;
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
            return fail("this call returns no value", e.span);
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
        if a.ty.is_shared() || b.ty.is_shared() {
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
        let holds = matches!(v.ty, Type::Struct(..) | Type::Map(..)) || v.ty.element().is_some();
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
        if is_place(&v) {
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
            if field != "message" {
                return fail("an error only has '.message'", span);
            }
            return Ok(TExpr { kind: TKind::ErrorMessage(Box::new(obj)), ty: Type::Str, span });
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
        Some(self.user_call(fr, f, Some(this), args, span))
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
            return fail(format!("{} cannot be part of a text", e.ty.name()), span);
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
                if let Some(call) = self.dynamic_method(fr, object, &obj, name, args, span) {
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
                self.examine(object);
                return Err(read_only("remove", object, span));
            }
            if !matches!(ty, Type::Ref(..)) {
                self.writable(fr, object)?;
            }
        }
        if (value.is_compound() || matches!(value, Type::Optional(_))) && matches!(name, "get" | "values") {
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
            self.loosen(fr, object);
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
                        return call.inspect_err(|_| self.loosen(fr, object)).map_err(|e| e.with_note(format!("'index_of' on a {list} looks for {}: a list without a written type takes any value", texts(elem))));
                    }
                    Some(call) => return call,
                    None => return fail(format!("{} has no method '{name}'", obj.ty.name()), span),
                }
            }
            _ => {
                self.loosen_for(fr, object, name);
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
                self.examine(object);
                return Err(read_only(name, object, span));
            }
            if !matches!(ty, Type::Ref(..)) {
                self.writable(fr, object)?;
            }
        }
        let obj = Box::new(obj);
        let (kind, ret) = match name {
            "push" => (TKind::Push(obj, Box::new(self.value_into(fr, object, &args[0], elem)?)), Type::Unit),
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
                let v = v.inspect_err(|_| self.loosen(fr, object)).map_err(|e| e.with_note(format!("'contains' on a {list} looks for {}: a list without a written type takes any value", texts(elem))))?;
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
        let changes = matches!(name, "push" | "append" | "clear" | "fill") || name.starts_with("write_");
        if changes {
            match ty {
                Type::Ref(true, _) => {}
                Type::Ref(..) => {
                    self.examine(object);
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
        if name == "sort" && args.is_empty() && !(elem.is_number() || elem.is_text() || elem == Type::Char) {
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
            "sort" => FnType { params: vec![item, item], ret: Type::Int },
            "map" => FnType { params: vec![item], ret: Type::Unknown },
            "each" => FnType { params: vec![item], ret: Type::Unit },
            _ => FnType { params: vec![item], ret: Type::Bool },
        };
        if let Some(f) = args.first() {
            let f = self.callback(fr, f, &wants, name)?;
            values.push(f);
        }
        values.extend(initial);
        let module = self.prog.prelude.expect("loaded: the name is in METHODS");
        let suffix = if name == "sort" && !args.is_empty() { "_by" } else { "" };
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
            // an element as `for x in l` gives it
            "fogu_view" => self.expr(fr, arg).and_then(|v| match viewed(v.ty) {
                Type::Ref(..) => self.address_of(fr, v, false),
                Type::Str => Ok(TExpr { ty: Type::Str, ..v }),
                ty if ty.is_owned() => Ok(TExpr { kind: TKind::CloneOpt(Box::new(v)), ty, span }),
                _ => Ok(v),
            }),
            // what the native functions receive and give: the bytes stay with their owner, and what is
            // given is new
            "fogu_handle" => self.value(fr, arg).map(|v| TExpr { kind: TKind::Convert(Box::new(self.follow(v))), ty: HANDLE, span }),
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
        fr.scopes.last_mut().unwrap().insert(name.into(), Var { place, ty, mutable: false, decl: None, constant: true, inferred: false });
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
        if let Type::Chan(element) = l.ty {
            if index.is_some() {
                return fail("'for' over a channel has a single variable", span);
            }
            return self.for_channel(fr, var, l, *element, body, span, out);
        }
        // a temporary list lives in a hidden local until the end of the loop
        let mut temporaries = Vec::new();
        let mut hold = |fr: &mut Frame, name: &str, v: TExpr| {
            let (ty, place) = (v.ty, Place::Local(fr.locals.len()));
            fr.locals.push((name.into(), ty));
            fr.scopes.last_mut().unwrap().insert(name.into(), Var { place, ty, mutable: false, decl: None, constant: false, inferred: false });
            out.push(TStmt::Store(place, v));
            temporaries.push(place);
            TExpr { kind: TKind::Load(place), ty, span }
        };
        if l.ty == Type::Any && index.is_none() {
            return self.for_any(fr, var, l, body, span, out);
        }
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
        let cond = test(TKind::Binary(BinOp::And, Box::new(below(int(TKind::Load(first_len)))), Box::new(below(len))));
        let next = int(TKind::Binary(BinOp::Add, Box::new(int(TKind::Load(counter))), Box::new(int(TKind::Int(1)))));

        fr.scopes.push(HashMap::new());
        let mut inner = Vec::new();
        let bind = |fr: &mut Frame, name: &str, value: TExpr, inner: &mut Vec<TStmt>| {
            if name != "_" {
                let ty = value.ty;
                let place = Place::Local(fr.locals.len());
                fr.locals.push((name.to_string(), ty));
                fr.scopes.last_mut().unwrap().insert(name.to_string(), Var { place, ty, mutable: false, decl: None, constant: false, inferred: false });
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
            let at = TExpr { kind: TKind::Index(Box::new(l.clone()), Box::new(position)), ty: elem, span };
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
            fr.scopes.last_mut().unwrap().insert(name.into(), Var { place, ty, mutable: false, decl: None, constant: false, inferred: false });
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
        fr.scopes.last_mut().unwrap().insert("$chan".into(), Var { place: held, ty, mutable: false, decl: None, constant: false, inferred: false });
        out.push(TStmt::Store(held, channel));

        fr.scopes.push(HashMap::new());
        let item_ty = any::optional(element);
        let name = if var == "_" { "$item" } else { var };
        let slot = fr.locals.len();
        fr.locals.push((name.to_string(), item_ty));
        let item = Place::Local(slot);
        fr.scopes.last_mut().unwrap().insert(name.to_string(), Var { place: item, ty: item_ty, mutable: false, decl: None, constant: false, inferred: false });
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
                        self.examine(e);
                        fail(format!("cannot change the struct '{n}' through a read-only reference: change the original where it is (in a loop over a list, by index: `l[i].x = v`), or take a `&mut` parameter"), e.span)
                    }
                    // a loop variable, or what a function keeps, is the same value as outside
                    Type::Any if !var.constant => Ok(()),
                    _ if !var.mutable => fail(format!("cannot change the constant '{n}'"), e.span),
                    _ => Ok(()),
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
                let call = self.user_call(fr, f, Some(this), args, span)?;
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
                _ => zero(TKind::Int(0)),
            });
        };
        self.depth += 1;
        if self.depth > 100 {
            return fail("default values are nested too deeply", span);
        }
        // it is of the place of the struct: the variables around `new` are not seen there
        let scopes = std::mem::replace(&mut fr.scopes, vec![HashMap::new()]);
        let in_function = std::mem::replace(&mut fr.in_function, true);
        let v = self.value_as(fr, d, ty);
        fr.scopes = scopes;
        fr.in_function = in_function;
        self.depth -= 1;
        v
    }

    fn method_call(&mut self, fr: &mut Frame, object: &Expr, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        let mut binds = Vec::new();
        let v = self.method_of(fr, object, name, args, span, &mut binds)?;
        self.release(v, binds)
    }

    fn method_of(&mut self, fr: &mut Frame, object: &Expr, name: &str, args: &[Expr], span: Span, binds: &mut Vec<(usize, TExpr)>) -> R<TExpr> {
        let obj = self.object(fr, object, binds)?;
        if obj.ty == Type::Any {
            return self.any_method(fr, obj, name, args, span);
        }
        let target = match obj.ty {
            Type::Ref(_, t) => *t,
            t => t,
        };
        if target.is_text() {
            return self.text_method(fr, obj, name, args, span);
        }
        if target == Type::Bytes {
            return self.bytes_method(fr, object, obj, name, args, span);
        }
        if target.element().is_some() {
            return self.list_method(fr, object, obj, name, args, span);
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
                self.examine(object);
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
        self.user_call(fr, f, Some(this), args, span)
    }

    /// Call to a user function or method; `self` is the receiver, already prepared.
    fn user_call(&mut self, fr: &mut Frame, idx: usize, this: Option<TExpr>, args: &[Expr], span: Span) -> R<TExpr> {
        let outside = std::mem::take(&mut self.examined);
        let call = self.call_once(fr, idx, this.clone(), args, span);
        let examined = std::mem::replace(&mut self.examined, outside);
        let Err(error) = call else { return call };
        let params = self.prog.functions[idx].params.iter().enumerate();
        let any: Vec<_> = params.filter(|(_, p)| p.ty.is_none() && examined.contains(&p.name)).map(|(k, _)| (idx, k)).collect();
        if any.is_empty() || any.iter().all(|p| self.dynamic.contains(p)) || self.is_standard(self.prog.functions[idx].span) {
            return Err(error);
        }
        self.dynamic.extend(any.iter().copied());
        let again = self.call_once(fr, idx, this, args, span);
        if again.is_err() {
            self.dynamic.retain(|p| !any.contains(p));
        }
        again.map_err(|_| error)
    }

    fn call_once(&mut self, fr: &mut Frame, idx: usize, this: Option<TExpr>, args: &[Expr], span: Span) -> R<TExpr> {
        let f = self.prog.functions[idx].clone();
        let skip = usize::from(this.is_some());
        let all = self.with_missing(&f.params[skip..], args, span)?;
        let args = &all[..];
        if f.params.len() - skip != args.len() {
            return fail(format!("'{}' takes {} argument(s), got {}", f.name, f.params.len() - skip, args.len()), span);
        }
        let mut vals: Vec<TExpr> = this.into_iter().collect();
        for (k, (p, a)) in f.params.iter().enumerate().skip(skip).zip(args).map(|((k, p), a)| (k, (p, a))) {
            vals.push(match &p.ty {
                None if self.dynamic.contains(&(idx, k)) => self.value_as(fr, a, Type::Any)?,
                Some(t) => {
                    let want = annotation(t, &self.names)?;
                    if want == Type::Ref(false, &Type::Bytes) && self.is_standard(f.span) {
                        vals.push(self.bytes_argument(fr, a)?);
                        continue;
                    }
                    self.value_as(fr, a, want)?
                }
                None => self.value(fr, a)?,
            });
        }
        // a parameter without annotation borrows: it receives `str` or `&Name`, never becomes the owner
        let mut types = Vec::new();
        for (k, (p, v)) in f.params.iter().zip(&mut vals).enumerate() {
            if k >= skip && p.ty.is_none() && v.ty == Type::String {
                if is_place(v) {
                    v.ty = Type::Str;
                }
                types.push(Type::Str);
            } else if k >= skip && p.ty.is_none() && (v.ty.is_compound() || v.ty == Type::Error || matches!(v.ty, Type::Optional(t) if t.is_owned())) {
                *v = self.address_of(fr, v.clone(), false)?;
                types.push(v.ty);
            } else if let Some(t) = &p.ty {
                types.push(annotation(t, &self.names)?);
            } else {
                types.push(v.ty);
            }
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
                if let Some(idx) = self.named_function(fr, n) {
                    return self.function_value(idx, None, span);
                }
                let v = self.lookup(fr, n, e.span)?;
                if v.ty == Type::Error && matches!(v.place, Place::Global(_)) {
                    return fail("an error cannot be a variable that functions use", e.span);
                }
                // a borrowed error or `T?` (untyped parameter) is used like the value itself
                let r = match v.ty {
                    Type::Ref(_, to) if matches!(*to, Type::Error | Type::Optional(_) | Type::Any) => {
                        let load = TExpr { kind: TKind::Load(v.place), ty: v.ty, span };
                        TExpr { kind: TKind::Deref(Box::new(load)), ty: *to, span }
                    }
                    _ => TExpr { kind: TKind::Load(v.place), ty: v.ty, span },
                };
                match (r.ty, v.place) {
                    (Type::Optional(inner), Place::Local(l)) if fr.narrowed.contains(&l) => Ok(if inner.is_owned() {
                        TExpr { ty: *inner, ..r }
                    } else {
                        TExpr { kind: TKind::Unwrap(Box::new(r)), ty: *inner, span }
                    }),
                    _ => Ok(r),
                }
            }
            ExprKind::Recv(channel) => {
                let (ch, element) = self.channel(fr, channel)?;
                t(TKind::Recv(Box::new(ch)), any::optional(element))
            }
            ExprKind::MakeChan(Some(element), capacity) => {
                let ty = annotation(&(format!("chan<{}>", element.0), element.1), &self.names)?;
                self.make_chan(fr, ty, capacity.as_deref(), span)
            }
            ExprKind::MakeChan(None, capacity) => self.make_chan(fr, Type::Chan(&Type::Any), capacity.as_deref(), span),
            ExprKind::Duration(_) => fail("a duration is only used in 'timeout(...)' for now", e.span),
            ExprKind::Try(inner) => {
                let before = fr.tried.iter().find(|t| t.0 == inner.span).map(|t| t.1.clone());
                if let Some(TExpr { ty: Type::Any, .. }) = before {
                    return Ok(before.expect("it has a type"));
                }
                if fr.in_function && !fr.fallible {
                    return fail("'?' needs a function that returns (T, error)", e.span);
                }
                let call = match before {
                    Some(call) => call,
                    None => split(self.expr(fr, inner)?),
                };
                let Type::Fallible(ty) = call.ty else {
                    return fail("'?' needs a call that returns (T, error)", e.span);
                };
                let ty = *ty;
                t(TKind::Try(Box::new(call), scoped(fr, 0)), ty)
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
                if !(a.ty.is_number() && signed || a.ty == Type::Unknown) {
                    return fail(format!("operator '-' not applicable to '{}'", a.ty.name()), e.span);
                }
                let ty = a.ty;
                t(TKind::Neg(Box::new(a)), ty)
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
                self.narrow(fr, &names);
                let y = self.value(fr, b)?;
                fr.narrowed = before;
                if x.ty == Type::Any || y.ty == Type::Any {
                    return self.any_logic(fr, *op, x, y, span);
                }
                let (x, y) = (self.truth(x, a.span)?, self.truth(y, b.span)?);
                t(TKind::Binary(*op, Box::new(x), Box::new(y)), Type::Bool)
            }
            ExprKind::Binary(op, a, b) => {
                if matches!(b.kind, ExprKind::Nil) {
                    self.examine(a);
                }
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
                    let was = local.is_some_and(|l| fr.narrowed.remove(&l));
                    let r = self.operands(fr, a, b);
                    if was {
                        fr.narrowed.insert(local.unwrap());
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
            ExprKind::Ternary(cond, a, b) => {
                let c = self.condition(fr, cond)?;
                let before = fr.narrowed.clone();
                let (mut yes, mut no) = (Vec::new(), Vec::new());
                known_some(cond, true, &mut yes);
                known_some(cond, false, &mut no);
                self.narrow(fr, &yes);
                self.narrow(fr, &no);
                if !yes.is_empty() && !no.is_empty() {
                    return fail("'?:' cannot check two values for nil: use 'if'", e.span);
                }
                let (a, b) = if yes.is_empty() && no.is_empty() {
                    self.operands(fr, a, b)?
                } else {
                    // each branch sees only what the condition guarantees it
                    fr.narrowed = before.clone();
                    self.narrow(fr, &yes);
                    let x = self.value(fr, a)?;
                    fr.narrowed = before.clone();
                    self.narrow(fr, &no);
                    let y = if is_literal(b) { self.adopt(fr, b, x.ty)? } else { self.value(fr, b)? };
                    (x, y)
                };
                fr.narrowed = before;
                if matches!(a.ty, Type::Ref(..)) || matches!(b.ty, Type::Ref(..)) {
                    return fail("references cannot be chosen with '?:'", e.span);
                }
                if a.ty != b.ty && !(a.ty.is_text() && b.ty.is_text()) && any::convertible(a.ty) && any::convertible(b.ty) && a.ty != Type::Unknown && b.ty != Type::Unknown {
                    let (a, b) = (any::into_any(a, span)?, any::into_any(b, span)?);
                    return t(TKind::Ternary(Box::new(c), Box::new(a), Box::new(b)), Type::Any);
                }
                if a.ty.is_compound() || b.ty.is_compound() {
                    return fail("structs and lists cannot be chosen with '?:' yet", e.span);
                }
                let ty = match (a.ty, b.ty) {
                    (x, y) if x == y => x,
                    (x, y) if x.is_text() && y.is_text() => Type::String,
                    (Type::Unknown, y) => y,
                    (x, Type::Unknown) => x,
                    _ => return fail("both branches of '?:' must have the same type", e.span),
                };
                let text = |v: TExpr| if ty == Type::String && v.ty == Type::Str { Ok(owned(v)) } else { coerce(v, ty, span) };
                let a = text(a)?;
                let b = text(b)?;
                t(TKind::Ternary(Box::new(c), Box::new(a), Box::new(b)), ty)
            }
            ExprKind::Call(name, args) => self.call(fr, name, args, e.span),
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
            if args.len() != 1 {
                return fail(format!("'{name}' takes exactly one argument"), span);
            }
            let arg = &args[0];
            if name == "typeof" {
                self.examine(arg);
            }
            if name == "error" {
                let message = self.value_as(fr, arg, Type::Str)?;
                let kind = TKind::MakeError(Box::new(owned(message)));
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
            if matches!(from, Type::Chan(_)) && name != "typeof" {
                if name == "len" {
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
                ("typeof", _) => Ok(TExpr { kind: TKind::Str(super::modules::demangle(&from.name())), ty: Type::Str, span }),
                (_, Some(to)) => {
                    let ok = match to {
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
            let vals = args.iter().zip(&f.params).map(|(a, &t)| self.value_as(fr, a, t)).collect::<R<Vec<_>>>()?;
            return Ok(TExpr { kind: TKind::Extern(i, vals), ty: f.ret, span });
        }
        let Some(idx) = self.prog.functions.iter().position(|f| f.name == name) else {
            if let Some(made) = self.intrinsic(fr, name, args, span) {
                return made;
            }
            if name == "main" {
                return fail("'main' cannot be called: the program starts there", span);
            }
            return fail(format!("undefined function '{name}'"), span);
        };
        self.user_call(fr, idx, None, args, span)
    }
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
            TStmt::Return(Some(v), _) if matches!(v.kind, TKind::Nil) && matches!(ret, Type::Optional(_) | Type::Any) => v.ty = ret,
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

/// See `Checker::later`.
struct Later {
    names: std::rc::Rc<Vec<(HashSet<String>, Vec<String>)>>,
    from: usize,
    frame: usize,
    depth: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(src: &str) -> Program {
        super::super::lexer::lex(src).and_then(super::super::parser::parse).expect("the test program parses")
    }

    #[test]
    fn a_promotion_is_counted_once() {
        let mut p = any::Promoted::default();
        let (a, b) = (Span::new(0, 1), Span::new(2, 3));
        p.insert(a, Type::Any);
        p.insert(a, Type::Any);
        p.insert(a, Type::String);
        p.insert(b, Type::String);
        p.insert(b, Type::String);
        assert_eq!(p.len(), 3);
        // `any` goes before a type that a `&mut` parameter asked for, and that before `String`: a variable
        // with a second name stays shared, and is never a copy that the other name does not see
        assert_eq!(p.of(a), Some(Type::Any));
        p.insert(a, Type::List(&Type::Int));
        assert_eq!(p.of(a), Some(Type::Any));
        p.insert(b, Type::List(&Type::Int));
        assert_eq!(p.of(b), Some(Type::List(&Type::Int)));
        let c = Span::new(6, 7);
        p.insert(c, Type::String);
        assert_eq!(p.of(c), Some(Type::String));
        assert_eq!(p.of(Span::new(4, 5)), None);
    }

    #[test]
    fn counts_the_lets_without_a_type() {
        let src = "fn f(x: int) {\n    let a = 1\n    let b: int = 2\n    if x > 0 {\n        let c = 3\n    }\n    let g = fn() {\n        let d = 4\n    }\n}\nfn main() {\n    let e = [1]\n    for i in 0..2 {\n        let h = i\n    }\n}\n";
        assert_eq!(untyped_lets(&program(src)), 6);
    }

    /// A failed pass goes on past an error that a promotion cures, so one pass finds the promotions of all
    /// the lists: the passes do not grow with the program (a few, not one for each list), and stay within
    /// the limit, which grows with it.
    #[test]
    fn a_failed_pass_is_repeated_only_while_it_promotes() {
        let n = 60;
        let mut src = String::from("fn main() {\n");
        for i in 0..n {
            src += &format!("    let a{i} = [{i}]\n    a{i}.push(\"x\")\n");
        }
        src += "}\n";
        let prog = program(&src);
        let (_, passes) = checked(&prog, &Default::default()).expect("the program is correct");
        assert!(passes <= 4, "{passes} passes: one for each list would be quadratic");
        assert!(passes <= 16 + PROMOTIONS * untyped_lets(&prog), "{passes} passes");
    }
}
