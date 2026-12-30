//! `any`: a value whose type is known only here. One word: an int of 63 bits (`...1`), `nil`, `false`,
//! `true`, or the address of a `Node` with the rest. A node is shared with a number of references, which is
//! atomic only for what a global `const` froze: no other node is ever in two cores (`frontend/cores.rs`). A value
//! inside itself is freed by `cycles.rs`, which only the programs that may make one have. Lists and maps are those of the language,
//! `list<any>` and `map<str, any>`; the keys of a map are seen in alphabetical order.
//!
//! The functions that the compiler calls borrow their arguments and give a new reference, except those
//! that say `takes`.

pub mod cycles;
pub mod weak;

use crate::per_thread;
use super::bytes::{self, fogu_bytes_copy, fogu_bytes_free};
use super::list::{self, fogu_list_free, fogu_list_grow, fogu_list_new, items};
use super::map::{self, fogu_map_find, fogu_map_free, fogu_map_new, fogu_map_put};
use super::memory::{drop_value, value};
use super::number::{self, Digits};
use super::output::{die, fogu_panic, Stream};
use super::task::{self, several};
use super::text::{self, fogu_err_set, fogu_error_copy, fogu_str_copy, fogu_str_drop, Str};
use std::cmp::Ordering;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicI64, Ordering::*};

pub type Any = i64;

pub const NIL: Any = 2;
const FALSE: Any = 6;
const TRUE: Any = 10;

pub struct Node {
    references: AtomicI64,
    /// Why it never changes again.
    frozen: Frozen,
    /// Its place in the list of `cycles.rs`, from 1, or 0.
    suspect: u32,
    /// `weak.rs` has to know when it is freed.
    watched: bool,
    value: Value,
}

#[derive(Clone, Copy, PartialEq)]
enum Frozen {
    No,
    /// A `const` has it.
    Const,
    /// A `const` that functions use: several cores may have it.
    Global,
    /// What the typed field of a struct has: to change this would not change the field.
    Copy,
}

#[derive(Clone, Copy)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// In nanoseconds.
    Duration(i64),
    Text(Str),
    Bytes(i64),
    /// Its message.
    Error(Str),
    List(i64),
    /// `return value, error` of a function that gives an `any`: a list of two.
    Pair(i64),
    Map(i64),
    Function(*mut Function),
    Struct(*mut Object),
    Channel(*mut Object),
    /// `weak(v)`.
    Weak(*mut weak::Watch),
}

/// A function that takes and gives `any`.
pub struct Function {
    object: i64,
    arity: i64,
    /// The object and the address of `arity` arguments, which it takes.
    call: extern "C" fn(i64, i64) -> Any,
    end: extern "C" fn(i64),
    /// Calls `fogu_any_seen` with the place of each `any` that the object keeps.
    see: extern "C" fn(i64),
}

/// A struct or a channel of the program: what it is, and functions that the compiler made for its type.
pub struct Object {
    /// The methods receive its address.
    handle: i64,
    /// The name of the type.
    name: Str,
    /// "b,a": the order is that of `access`.
    fields: Str,
    /// "add:1:m,sum:0:": the name, the number of arguments, and if it changes the struct; in the order of `call`.
    methods: Str,
    /// Gives a field, or changes it if the last argument, which it takes, is not 0.
    access: extern "C" fn(i64, i64, Any) -> Any,
    /// The address of the handle, the method and the address of the arguments, which it takes.
    call: extern "C" fn(i64, i64, i64) -> Any,
    end: extern "C" fn(i64),
    see: extern "C" fn(i64),
    /// How many references to it are in use that only read it: a call that has `&T` from an `any`, or a
    /// method that does not change it.
    shared: u32,
    /// The task that has a reference that changes it, `&mut T` from an `any` or a method that changes it,
    /// or 0.
    holder: usize,
}

impl Object {
    unsafe fn fields<'a>(&self) -> impl Iterator<Item = &'a [u8]> {
        text::bytes(self.fields).split(|c| *c == b',').filter(|f| !f.is_empty())
    }

    unsafe fn field(&self, name: Str) -> Option<i64> {
        self.fields().position(|f| f == text::bytes(name)).map(|k| k as i64)
    }
}

impl Value {
    pub fn name(self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Duration(_) => "duration",
            Value::Text(_) => "str",
            Value::Bytes(_) => "buffer",
            Value::Error(_) => "error",
            Value::List(_) => "list",
            Value::Pair(_) => "tuple",
            Value::Map(_) => "map",
            Value::Function(_) => "fn",
            Value::Struct(_) => "struct",
            Value::Channel(_) => "chan",
            Value::Weak(_) => "weak",
        }
    }

    pub fn truthy(self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }
}

// structs that the program has a reference to, and if that reference changes them
// (the struct, if the reference changes it, the task that took it, if `lend` raised its `reading`)
per_thread! { static BORROWED: Vec<(Any, bool, usize, bool)> = Vec::new(); }

/// While a reference to a struct of an `any` is in use, no other path to it (another argument, `self`, a
/// global, another task) may change it: what the reference reads (a `str` of a field, a loop over a list)
/// would be freed. Like a `RefCell`: one that changes it, or any number that read it. `strict`: a reference
/// that reads it cannot begin while one that changes it is in use. A method that only reads may: in the
/// task that changes it, it ends before that task goes on; in another task (on the same core: the tasks
/// that share an `any` stay on the first), the one that changes it is waiting, and the method may not wait
/// until it ends (`task::schedule`), so it ends before that one goes on too. Says if it raised the
/// `reading` of the task, which `give_back` undoes.
unsafe fn lend(v: Any, o: *mut Object, exclusive: bool, strict: bool) -> bool {
    let frozen = !matches!((*node(v)).frozen, Frozen::No);
    let me = task::current();
    if exclusive {
        change(v);
        if (*o).holder != 0 || (*o).shared > 0 {
            die([&b"cannot change this "[..], &shown((*o).name), b": a reference to it is in use (a parameter, the self of a method, or another task)"].concat());
        }
        (*o).holder = me;
        false
    } else if (*o).holder != 0 && strict {
        die([&b"cannot take a reference to this "[..], &shown((*o).name), b": a reference that changes it is in use"].concat());
    } else if !frozen {
        // what a const froze never changes, and several cores may read it
        (*o).shared += 1;
        let raised = (*o).holder != 0 && (*o).holder != me;
        if raised {
            (*(me as *mut task::Task)).reading += 1;
        }
        raised
    } else {
        false
    }
}

/// The end of what `lend` began: `raised`, what it said, in the task `me` that took the reference. The
/// one that changes the struct may have ended since: what `lend` raised is lowered all the same.
unsafe fn give_back(v: Any, o: *mut Object, exclusive: bool, me: usize, raised: bool) {
    if exclusive {
        (*o).holder = 0;
    } else if matches!((*node(v)).frozen, Frozen::No) && (*o).shared > 0 {
        (*o).shared -= 1;
    }
    if raised {
        (*(me as *mut task::Task)).reading -= 1;
    }
}

fn node(v: Any) -> *mut Node {
    if v & 7 == 0 { v as *mut Node } else { null_mut() }
}

pub unsafe fn read(v: Any) -> Value {
    if v & 1 == 1 {
        return Value::Int(v >> 1);
    }
    let n = node(v);
    match v {
        FALSE => Value::Bool(false),
        TRUE => Value::Bool(true),
        _ if n.is_null() => Value::Nil,
        _ => (*n).value,
    }
}

/// A new value, which takes what is in it.
pub unsafe fn make(v: Value) -> Any {
    match v {
        Value::Nil => return NIL,
        Value::Bool(b) => return if b { TRUE } else { FALSE },
        Value::Int(i) if i << 1 >> 1 == i => return i << 1 | 1,
        _ => {}
    }
    let n: *mut Node = value(size_of::<Node>()).cast();
    n.write(Node { references: AtomicI64::new(1), frozen: Frozen::No, suspect: 0, watched: false, value: v });
    n as Any
}

pub unsafe fn new_text(s: impl AsRef<[u8]>) -> Any {
    make(Value::Text(text::string([s.as_ref()])))
}

/// A list that takes its elements.
pub unsafe fn new_list(all: &[Any]) -> Any {
    make(Value::List(raw_list(all)))
}

pub unsafe fn raw_list(all: &[Any]) -> i64 {
    let l = fogu_list_new(all.len() as i64);
    for v in all {
        add(l, *v);
    }
    l
}

pub unsafe fn add(list: i64, v: Any) {
    *(fogu_list_grow(list) as *mut Any) = v;
}

/// Takes the value.
pub unsafe fn put(map: i64, key: Str, v: Any) {
    let place = fogu_map_put(map, key as i64) as *mut Any;
    fogu_any_release(place.replace(v));
}

// ---- references ----

unsafe fn count(n: *mut Node, by: i64) -> i64 {
    let references = &(*n).references;
    if (*n).frozen == Frozen::Global && several() {
        return references.fetch_add(by, AcqRel) + by;
    }
    let left = references.load(Relaxed) + by;
    references.store(left, Relaxed);
    left
}

pub unsafe fn retain(v: Any) -> Any {
    let n = node(v);
    if !n.is_null() {
        count(n, 1);
    }
    v
}

#[no_mangle]
pub unsafe extern "C" fn fogu_any_retain(v: Any) -> Any {
    retain(v)
}

/// The places of what is directly inside.
pub unsafe fn inside(v: Value, see: &mut dyn FnMut(*mut Any)) {
    match v {
        Value::List(l) | Value::Pair(l) => items(l).iter().for_each(|v| see((v as *const Any).cast_mut())),
        Value::Map(m) => map::entries(m).for_each(|(_, place)| see(place)),
        _ => {}
    }
}

// what is freed while something else is being freed: the end of a struct or of a function releases what it
// keeps, and that waits here, so that a long chain does not overflow the stack
per_thread! { static FREEING: (bool, Vec<Any>) = (false, Vec::new()); }

/// Takes the value. What is left without references is freed without recursion, also through structs and
/// functions.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_release(v: Any) {
    let freeing = FREEING.get();
    if freeing.0 {
        if !node(v).is_null() {
            freeing.1.push(v);
        }
        return;
    }
    freeing.0 = true;
    let mut next = Some(v);
    while let Some(v) = next {
        let n = node(v);
        if !n.is_null() && count(n, -1) > 0 {
            if let Some(collector) = cycles::collector() {
                (collector.suspect)(n);
            }
        } else if !n.is_null() {
            forget(n);
            if (*n).watched {
                weak::freed(n);
            }
            let value = (*n).value;
            inside(value, &mut |place| freeing.1.push(*place));
            match value {
                Value::Text(s) | Value::Error(s) => fogu_str_drop(s),
                Value::Bytes(b) => fogu_bytes_free(b),
                Value::List(l) | Value::Pair(l) => fogu_list_free(l),
                Value::Map(m) => fogu_map_free(m),
                Value::Function(f) => {
                    ((*f).end)((*f).object);
                    drop_value(f);
                }
                Value::Struct(o) | Value::Channel(o) => {
                    ((*o).end)((*o).handle);
                    drop_value(o);
                }
                Value::Weak(w) => weak::end(w),
                Value::Nil | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Duration(_) => {}
            }
            drop_value(n);
        }
        next = freeing.1.pop();
    }
    freeing.0 = false;
    if let Some(collector) = cycles::collector() {
        (collector.measure)();
    }
}

/// The collector, if there is one, may have the node among those that it will look at.
unsafe fn forget(n: *mut Node) {
    if let Some(collector) = cycles::collector() {
        (collector.forget)(n);
    }
}

/// What a `const` receives never changes again, nor what is inside; what its closures keep only for a
/// global `const`, which functions on any core read.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_freeze(v: Any, global: i64) {
    let wanted = if global != 0 { Frozen::Global } else { Frozen::Const };
    let mut pending = vec![v];
    let mut closures = Vec::new();
    let mut done = std::collections::HashSet::new();
    // a `const` of a function leaves what its closures keep as it is, as 0.8.9 does: only a global one, which
    // tasks on every core read without atomic references, freezes it
    let add = |(places, more): (Vec<*mut Any>, Vec<(i64, extern "C" fn(i64))>), pending: &mut Vec<Any>, closures: &mut Vec<_>| {
        places.into_iter().for_each(|place| pending.push(*place));
        if wanted == Frozen::Global {
            closures.extend(more);
        }
    };
    loop {
        if let Some(v) = pending.pop() {
            let n = node(v);
            if !n.is_null() && !matches!((*n).frozen, f if f == wanted || f == Frozen::Global) {
                forget(n);
                (*n).frozen = wanted;
                match (*n).value {
                    Value::Struct(o) => {
                        // a reference that changes it would change the const
                        if (*o).holder != 0 {
                            die([&b"cannot freeze this "[..], &shown((*o).name), b" in a const: a reference that changes it is in use"].concat());
                        }
                        add(cycles::shown((*o).see, (*o).handle), &mut pending, &mut closures)
                    }
                    // any core may read it: it keeps what it leads to, which never changes either
                    Value::Weak(w) if wanted == Frozen::Global => pending.extend(weak::keep(w)),
                    Value::Function(f) if (*f).object != 0 && wanted == Frozen::Global => closures.push(((*f).object, (*f).see)),
                    value => inside(value, &mut |place| pending.push(*place)),
                }
            }
        } else if let Some((object, see)) = closures.pop() {
            if done.insert(object) {
                add(cycles::shown(see, object), &mut pending, &mut closures);
            }
        } else {
            break;
        }
    }
}

/// A value like this one, with the same values inside.
pub unsafe fn shallow(v: Any) -> Any {
    let copy = |l: i64| raw_list(&items(l).iter().map(|v| retain(*v)).collect::<Vec<_>>());
    match read(v) {
        Value::Text(s) => make(Value::Text(fogu_str_copy(s))),
        Value::Error(s) => make(Value::Error(fogu_error_copy(s))),
        Value::Bytes(b) => make(Value::Bytes(fogu_bytes_copy(b))),
        Value::List(l) => make(Value::List(copy(l))),
        Value::Pair(l) => make(Value::Pair(copy(l))),
        Value::Map(m) => {
            let new = fogu_map_new(1);
            for (key, v) in map::entries(m) {
                put(new, key, retain(*v));
            }
            make(Value::Map(new))
        }
        Value::Float(f) => make(Value::Float(f)),
        Value::Duration(ns) => make(Value::Duration(ns)),
        Value::Int(i) => make(Value::Int(i)),
        Value::Nil | Value::Bool(_) | Value::Function(_) | Value::Struct(_) | Value::Channel(_) | Value::Weak(_) => retain(v),
    }
}

/// The list or map `v` is about to change.
pub unsafe fn change(v: Any) {
    let n = node(v);
    match if n.is_null() { Frozen::No } else { (*n).frozen } {
        Frozen::No => {}
        Frozen::Const | Frozen::Global => die("cannot change a value held by a const"),
        Frozen::Copy => die("cannot change this copy of a field that has a type: change the field in a method of its struct"),
    }
}

/// The fields of a struct, each one a new reference.
pub unsafe fn struct_fields<'a>(v: Any) -> Vec<(&'a [u8], Any)> {
    let Value::Struct(o) = read(v) else { return Vec::new() };
    let field = |name: &'a [u8]| {
        let own = text::string([name]);
        let found = fogu_any_field(v, own);
        fogu_str_drop(own);
        (name, found)
    };
    (*o).fields().map(field).collect()
}

/// What a map has, in the order of its keys.
pub unsafe fn sorted(m: i64) -> Vec<(Str, *mut Any)> {
    let mut all: Vec<_> = map::entries(m).collect();
    all.sort_by_key(|(key, _)| text::bytes(*key));
    all
}

// ---- to any ----

#[no_mangle]
pub unsafe extern "C" fn fogu_any_int(v: i64) -> Any {
    make(Value::Int(v))
}
/// Of 64 bits without sign.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_uint(v: i64) -> Any {
    if v < 0 {
        die(format!("{} does not fit in an any, whose int is i64", v as u64));
    }
    make(Value::Int(v))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_float(v: f64) -> Any {
    make(Value::Float(v))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_duration(ns: i64) -> Any {
    make(Value::Duration(ns))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_bool(v: i64) -> Any {
    make(Value::Bool(v != 0))
}
/// Takes the text.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_text(s: Str) -> Any {
    make(Value::Text(s))
}
/// Takes the error, which may be nil.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_error(e: Str) -> Any {
    if e.is_null() { NIL } else { make(Value::Error(e)) }
}
/// Takes the bytes.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_bytes(b: i64) -> Any {
    make(Value::Bytes(b))
}
/// Takes a `list<any>`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_list(l: i64) -> Any {
    make(Value::List(l))
}
/// Takes a `map<str, any>`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_map(m: i64) -> Any {
    make(Value::Map(m))
}
/// Takes the object of the function. `end` drops it, and the three are addresses.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_function(object: i64, arity: i64, call: i64, end: i64, see: i64) -> Any {
    use std::mem::transmute;
    let f: *mut Function = value(size_of::<Function>()).cast();
    let (call, end, see) = (transmute(call as usize), transmute(end as usize), transmute(see as usize));
    f.write(Function { object, arity, call, end, see });
    make(Value::Function(f))
}
/// Takes the handle of a struct; `name`, `fields` and `methods` are constants, and the rest are the addresses
/// of functions, as `Object` says.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_struct(handle: i64, name: Str, fields: Str, methods: Str, access: i64, call: i64, end: i64, see: i64) -> Any {
    use std::mem::transmute;
    let o: *mut Object = value(size_of::<Object>()).cast();
    let (access, call) = (transmute(access as usize), transmute(call as usize));
    let (end, see) = (transmute(end as usize), transmute(see as usize));
    o.write(Object { handle, name, fields, methods, access, call, end, see, shared: 0, holder: 0 });
    make(Value::Struct(o))
}
/// Takes a channel. `name`: "chan<int>"; `receive` gives what it receives as a new `any`, or 0 when it
/// is closed.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_channel(handle: i64, name: Str, end: i64, receive: i64) -> Any {
    // it has no fields nor methods
    extern "C" fn access(_: i64, _: i64, _: Any) -> Any {
        NIL
    }
    extern "C" fn see(_: i64) {}
    let (access, see) = (access as *const () as i64, see as *const () as i64);
    let v = fogu_any_struct(handle, name, c"".as_ptr(), c"".as_ptr(), access, receive, end, see);
    if let Value::Struct(o) = read(v) {
        (*node(v)).value = Value::Channel(o);
    }
    v
}
/// Takes what a typed field has, as a copy.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_copy(v: Any) -> Any {
    if !node(v).is_null() {
        (*node(v)).frozen = Frozen::Copy;
    }
    v
}
/// `return value, error`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_pair(v: Any, error: Any) -> Any {
    make(Value::Pair(raw_list(&[retain(v), retain(error)])))
}

// ---- from any ----

/// The name of a type as the program has it: the compiler adds the module, `Point$m1`.
unsafe fn shown(name: Str) -> Vec<u8> {
    let mut parts = text::bytes(name).split(|c| *c == b'$');
    let mut out = parts.next().unwrap_or_default().to_vec();
    parts.for_each(|p| out.extend(p.strip_prefix(b"m").unwrap_or(p).iter().skip_while(|c| c.is_ascii_digit())));
    out
}

/// The end of the program: the value is not what `wanted` says.
fn mismatch(wanted: Str, v: Value) -> ! {
    let got = match v {
        Value::Struct(o) | Value::Channel(o) => unsafe { shown((*o).name) },
        _ => v.name().into(),
    };
    die([&b"type mismatch: expected "[..], &unsafe { shown(wanted) }, b", got ", &got].concat())
}

/// From `lo` to `hi`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_int(v: Any, lo: i64, hi: i64, wanted: Str) -> i64 {
    match read(v) {
        Value::Int(i) if (lo..=hi).contains(&i) => i,
        Value::Int(i) => {
            // an `any` has no int above i64::MAX, but the type goes further
            let unsigned = matches!(text::bytes(wanted).split(|c| !c.is_ascii_alphanumeric()).next(), Some(b"u64" | b"usize"));
            let range = if unsigned { format!("0..{}", u64::MAX) } else { format!("{lo}..{hi}") };
            die([format!("{i} does not fit in ").as_bytes(), text::bytes(wanted), format!(" ({range})").as_bytes()].concat())
        }
        v => mismatch(wanted, v),
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_float(v: Any, wanted: Str) -> f64 {
    match read(v) {
        Value::Float(f) => f,
        Value::Int(i) => i as f64,
        v => mismatch(wanted, v),
    }
}
/// A `float32`: a number that is finite but beyond its range does not fit.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_float32(v: Any, wanted: Str) -> f64 {
    let f = fogu_any_to_float(v, wanted);
    if f.is_finite() && (f as f32).is_infinite() {
        die([format!("{f:e} does not fit in ").as_bytes(), text::bytes(wanted)].concat());
    }
    f
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_duration(v: Any, wanted: Str) -> i64 {
    if let Value::Duration(ns) = read(v) { ns } else { mismatch(wanted, read(v)) }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_bool(v: Any, wanted: Str) -> i64 {
    if let Value::Bool(b) = read(v) { b.into() } else { mismatch(wanted, read(v)) }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_char(v: Any, wanted: Str) -> i64 {
    if let Value::Text(s) = read(v) {
        let s = String::from_utf8_lossy(text::bytes(s));
        let mut all = s.chars();
        if let (Some(c), None) = (all.next(), all.next()) {
            return u32::from(c).into();
        }
        die(format!("'{s}' is not one character"));
    }
    mismatch(wanted, read(v))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_text(v: Any, wanted: Str) -> Str {
    if let Value::Text(s) = read(v) { fogu_str_copy(s) } else { mismatch(wanted, read(v)) }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_error(v: Any, wanted: Str) -> Str {
    match read(v) {
        Value::Nil => null(),
        Value::Error(s) => fogu_error_copy(s),
        v => mismatch(wanted, v),
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_bytes(v: Any, wanted: Str) -> i64 {
    if let Value::Bytes(b) = read(v) { fogu_bytes_copy(b) } else { mismatch(wanted, read(v)) }
}
/// The elements, which are still of `v`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_list(v: Any, wanted: Str) -> i64 {
    if let Value::List(l) | Value::Pair(l) = read(v) { l } else { mismatch(wanted, read(v)) }
}
/// The same, of an array.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_array(v: Any, length: i64, wanted: Str) -> i64 {
    let list = fogu_any_to_list(v, wanted);
    if items(list).len() as i64 != length {
        die([&b"type mismatch: expected "[..], text::bytes(wanted), format!(", got a list of {}", items(list).len()).as_bytes()].concat());
    }
    list
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_map(v: Any, wanted: Str) -> i64 {
    if let Value::Map(m) = read(v) { m } else { mismatch(wanted, read(v)) }
}
/// The address of the handle of a struct `wanted`, for a reference; `fogu_any_returned` ends it.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_borrow(v: Any, changes: i64, wanted: Str) -> i64 {
    match read(v) {
        Value::Struct(o) if text::bytes((*o).name) == text::bytes(wanted) => {
            let raised = lend(v, o, changes != 0, true);
            BORROWED.get().push((retain(v), changes != 0, task::current(), raised));
            &raw mut (*o).handle as i64
        }
        other => mismatch(wanted, other),
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_returned(address: i64) {
    // the tasks of a core share the list: the reference of this one
    let me = task::current();
    let same = |(v, _, by, _): &(Any, bool, usize, bool)| *by == me && matches!(read(*v), Value::Struct(o) if &raw mut (*o).handle as i64 == address);
    if let Some(i) = BORROWED.get().iter().rposition(same) {
        let (v, exclusive, by, raised) = BORROWED.get().remove(i);
        if let Value::Struct(o) = read(v) {
            give_back(v, o, exclusive, by, raised);
        }
        fogu_any_release(v);
    }
}
/// The channel of a value, `wanted`: "chan<any>".
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_channel(v: Any, wanted: Str) -> i64 {
    match read(v) {
        Value::Channel(o) if text::bytes((*o).name) == text::bytes(wanted) => (*o).handle,
        other => mismatch(wanted, other),
    }
}
/// A function that can be called with `count` arguments, as a new reference to `v`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_to_function(v: Any, count: i64, wanted: Str) -> Any {
    match read(v) {
        Value::Function(f) if count <= (*f).arity => retain(v),
        Value::Function(f) => die(format!("expected a function of {count} argument(s), got one of {}", (*f).arity)),
        other => mismatch(wanted, other),
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_is_nil(v: Any) -> i64 {
    matches!(read(v), Value::Nil).into()
}

/// The two results of a function that gives an `any`: the value, and the error where a function that
/// returns `(T, error)` leaves it.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_split(v: Any) -> Any {
    let (v, error) = match read(v) {
        Value::Pair(l) => (items(l)[0], read(items(l)[1])),
        e @ Value::Error(_) => (NIL, e),
        _ => (v, Value::Nil),
    };
    fogu_err_set(if let Value::Error(s) = error { fogu_error_copy(s) } else { null() });
    retain(v)
}

// ---- conversions that the program writes: `int(x)`, `str(x)` ----

fn cannot_convert(v: Any, to: &str) -> ! {
    die(format!("cannot convert {} to {to}", unsafe { read(v) }.name()))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_any_convert_int(v: Any) -> i64 {
    match read(v) {
        Value::Int(i) => i,
        Value::Float(f) => number::fogu_float_to_int(f, null()),
        Value::Bool(b) => b.into(),
        Value::Text(s) => number::fogu_str_to_int(s, null()),
        _ => cannot_convert(v, "int"),
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_convert_float(v: Any) -> f64 {
    match read(v) {
        Value::Int(i) => i as f64,
        Value::Float(f) => f,
        Value::Text(s) => number::fogu_str_to_float(s, null()),
        _ => cannot_convert(v, "float"),
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_convert_bytes(v: Any) -> i64 {
    match read(v) {
        Value::Bytes(b) => fogu_bytes_copy(b),
        Value::Text(s) => bytes::new(text::bytes(s)),
        Value::Int(n) => bytes::fogu_bytes_zeros(n),
        Value::List(l) => {
            let all: Vec<u8> = items(l).iter().map(|v| fogu_any_to_int(*v, 0, 255, c"a byte".as_ptr()) as u8).collect();
            bytes::new(&all)
        }
        _ => cannot_convert(v, "bytes"),
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_str(v: Any) -> Str {
    if let Value::Text(s) = read(v) {
        return fogu_str_copy(s);
    }
    let mut out = Vec::new();
    write(v, &mut out);
    text::string([&out])
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_print(v: Any) {
    let mut out = Vec::new();
    write(v, &mut out);
    Stream::Out.write(out);
}

/// The value as `print` shows it.
pub unsafe fn write(v: Any, out: &mut Vec<u8>) {
    write_inside(v, out);
}

/// What is left to write, last first.
enum Step {
    Value(Any),
    Text(Vec<u8>),
    /// The end of a list, map or struct that was open.
    Close(Any),
    /// A field that was read for this.
    Release(Any),
}

/// Without recursion. A list, map or struct that is inside itself is written `[...]`, `{...}`, `P{...}`.
unsafe fn write_inside(v: Any, out: &mut Vec<u8>) {
    // the lists, maps and structs that this value is in
    let mut open: std::collections::HashMap<Any, u32> = std::collections::HashMap::new();
    let mut steps = vec![Step::Value(v)];
    while let Some(step) = steps.pop() {
        let v = match step {
            Step::Value(v) => v,
            Step::Text(t) => {
                out.extend_from_slice(&t);
                continue;
            }
            Step::Close(v) => {
                if let Some(n) = open.get_mut(&v) {
                    *n -= 1;
                }
                continue;
            }
            Step::Release(v) => {
                fogu_any_release(v);
                continue;
            }
        };
        let again = open.get(&v).is_some_and(|n| *n > 0);
        let separate = |steps: &mut Vec<Step>, i: usize, then: Vec<u8>| {
            steps.push(Step::Text(if i > 0 { [&b", "[..], &then].concat() } else { then }));
        };
        match read(v) {
            Value::List(_) | Value::Pair(_) if again => out.extend_from_slice(b"[...]"),
            Value::Map(_) if again => out.extend_from_slice(b"{...}"),
            Value::Nil => out.extend_from_slice(b"nil"),
            Value::Bool(b) => out.extend_from_slice(if b { b"true" } else { b"false" }),
            Value::Int(i) => out.extend_from_slice(Digits::of(i).as_ref()),
            Value::Float(f) => out.extend_from_slice(number::float(f).as_ref()),
            Value::Duration(ns) => out.extend_from_slice(number::duration(ns).as_ref()),
            Value::Text(s) => out.extend_from_slice(text::bytes(s)),
            Value::Error(s) => out.extend_from_slice(&[b"error: ", text::bytes(s)].concat()),
            Value::Bytes(b) => out.extend_from_slice(bytes::preview(b).as_bytes()),
            Value::Function(_) => out.extend_from_slice(b"<fn>"),
            Value::Channel(_) => out.extend_from_slice(b"<chan>"),
            Value::Weak(_) => out.extend_from_slice(b"<weak>"),
            Value::Struct(o) if again => out.extend_from_slice(&[&shown((*o).name)[..], b"{...}"].concat()),
            Value::Struct(o) => {
                *open.entry(v).or_insert(0) += 1;
                out.extend(shown((*o).name));
                out.push(b'{');
                steps.push(Step::Close(v));
                steps.push(Step::Text(b"}".to_vec()));
                let mut fields: Vec<_> = (*o).fields().zip(0..).collect();
                fields.sort();
                for (i, (name, k)) in fields.into_iter().enumerate().rev() {
                    let field = ((*o).access)((*o).handle, k, 0);
                    steps.push(Step::Release(field));
                    steps.push(Step::Value(field));
                    separate(&mut steps, i, [name, b": "].concat());
                }
            }
            Value::List(l) | Value::Pair(l) => {
                *open.entry(v).or_insert(0) += 1;
                out.push(b'[');
                steps.push(Step::Close(v));
                steps.push(Step::Text(b"]".to_vec()));
                for (i, v) in items(l).iter().enumerate().rev() {
                    steps.push(Step::Value(*v));
                    if i > 0 {
                        steps.push(Step::Text(b", ".to_vec()));
                    }
                }
            }
            Value::Map(m) => {
                *open.entry(v).or_insert(0) += 1;
                out.push(b'{');
                steps.push(Step::Close(v));
                steps.push(Step::Text(b"}".to_vec()));
                for (i, (key, v)) in sorted(m).into_iter().enumerate().rev() {
                    steps.push(Step::Value(*v));
                    separate(&mut steps, i, [text::bytes(key), b": "].concat());
                }
            }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_any_typeof(v: Any) -> Str {
    match read(v) {
        Value::Nil => c"nil",
        Value::Bool(_) => c"bool",
        Value::Int(_) => c"int",
        Value::Float(_) => c"float",
        Value::Duration(_) => c"duration",
        Value::Text(_) => c"str",
        Value::Bytes(_) => c"buffer",
        Value::Error(_) => c"error",
        Value::List(_) => c"list",
        Value::Pair(_) => c"tuple",
        Value::Map(_) => c"map",
        Value::Function(_) => c"fn",
        Value::Struct(_) => c"struct",
        Value::Channel(_) => c"chan",
        Value::Weak(_) => c"weak",
    }
    .as_ptr()
}

// ---- operators ----

/// Only `false` and `nil` are not.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_truthy(v: Any) -> i64 {
    read(v).truthy().into()
}

#[no_mangle]
pub unsafe extern "C" fn fogu_any_equal(a: Any, b: Any) -> i64 {
    equal(a, b).into()
}

pub unsafe fn equal(a: Any, b: Any) -> bool {
    // what a list or map has is taken when it is reached, with a reference: the `equals` of a struct may
    // change or free it. Without recursion, so that a long chain does not overflow the stack.
    let mut held = Vec::new();
    let same = equal_all(a, b, &mut held);
    held.into_iter().for_each(|v| fogu_any_release(v));
    same
}

/// `held`: the values that it took. A pair of lists or maps that is already being compared is equal if
/// nothing else says the opposite.
unsafe fn equal_all(a: Any, b: Any, held: &mut Vec<Any>) -> bool {
    use Value::*;
    let mut open: std::collections::HashSet<(Any, Any)> = std::collections::HashSet::new();
    let mut pending = vec![(a, b)];
    let mut take = |v: Any, pending_side: &mut Vec<Any>| {
        held.push(retain(v));
        pending_side.push(v);
    };
    while let Some((a, b)) = pending.pop() {
        if a == b {
            if matches!(read(a), Float(f) if f.is_nan()) {
                return false;
            }
            continue;
        }
        let same = match (read(a), read(b)) {
            (Nil, Nil) => true,
            (Int(a), Int(b)) => a == b,
            (Float(a), Float(b)) => a == b,
            (Duration(a), Duration(b)) => a == b,
            (Int(a), Float(b)) | (Float(b), Int(a)) => a as f64 == b,
            (Text(a), Text(b)) | (Error(a), Error(b)) => text::bytes(a) == text::bytes(b),
            (Bytes(a), Bytes(b)) => bytes::view(a) == bytes::view(b),
            (List(_) | Pair(_), List(_) | Pair(_)) | (Map(_), Map(_)) if !open.insert((a, b)) => true,
            (List(x) | Pair(x), List(y) | Pair(y)) => {
                let (x, y) = (items(x), items(y));
                if x.len() != y.len() {
                    return false;
                }
                let (mut left, mut right) = (Vec::new(), Vec::new());
                for (a, b) in x.iter().zip(y) {
                    take(*a, &mut left);
                    take(*b, &mut right);
                }
                // the first elements are compared first
                pending.extend(left.into_iter().zip(right).rev());
                true
            }
            (Map(x), Map(y)) => {
                if map::entries(x).len() != map::entries(y).len() {
                    return false;
                }
                let (mut left, mut right) = (Vec::new(), Vec::new());
                for (key, v) in map::entries(x) {
                    let other = fogu_map_find(y, key as i64) as *const Any;
                    if other.is_null() {
                        return false;
                    }
                    take(*v, &mut left);
                    take(*other, &mut right);
                }
                pending.extend(left.into_iter().zip(right).rev());
                true
            }
            (Struct(o), Struct(_)) => {
                let result = struct_method(a, o, c"equals".as_ptr(), &[b]);
                let same = result.is_some_and(|v| read(v).truthy());
                result.into_iter().for_each(|v| fogu_any_release(v));
                same
            }
            (Channel(x), Channel(y)) => (*x).handle == (*y).handle,
            (Weak(x), Weak(y)) => weak::same(x, y),
            _ => false,
        };
        if !same {
            return false;
        }
    }
    true
}

/// `None` if one is NaN.
pub unsafe fn order(a: Any, b: Any) -> Option<Ordering> {
    use Value::*;
    match (read(a), read(b)) {
        (Int(a), Int(b)) | (Duration(a), Duration(b)) => Some(a.cmp(&b)),
        (Float(a), Float(b)) => a.partial_cmp(&b),
        (Int(a), Float(b)) => (a as f64).partial_cmp(&b),
        (Float(a), Int(b)) => a.partial_cmp(&(b as f64)),
        (Text(a), Text(b)) => Some(text::bytes(a).cmp(text::bytes(b))),
        (a, b) => die(format!("cannot compare '{}' with '{}'", a.name(), b.name())),
    }
}

/// 0 `<`, 1 `<=`, 2 `>`, 3 `>=`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_compare(a: Any, b: Any, operator: i64) -> i64 {
    let order = order(a, b);
    order.is_some_and(|o| match operator {
        0 => o.is_lt(),
        1 => o.is_le(),
        2 => o.is_gt(),
        _ => o.is_ge(),
    })
    .into()
}

/// `symbol` is the first character of the operator, and `^` is the power.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_binary(a: Any, b: Any, symbol: i64) -> Any {
    use Value::*;
    let symbol = symbol as u8 as char;
    let (x, y) = match (read(a), read(b)) {
        (Int(a), Int(b)) => return make(Int(whole(symbol, a, b))),
        (Float(a), Float(b)) => (a, b),
        (Int(a), Float(b)) => (a as f64, b),
        (Float(a), Int(b)) => (a, b as f64),
        // as in typed code: a time by a number is a time, and by another, how many times
        (Duration(a), Duration(b)) if matches!(symbol, '+' | '-' | '%') => return make(Duration(whole(symbol, a, b))),
        (Duration(a), Duration(b)) if symbol == '/' => (a as f64, b as f64),
        (Duration(a), Int(b)) if matches!(symbol, '*' | '/') => return make(Duration(whole(symbol, a, b))),
        (Int(a), Duration(b)) if symbol == '*' => return make(Duration(whole(symbol, a, b))),
        (Duration(a), Float(b)) if symbol == '*' => return make(Duration(number::fogu_float_to_int(a as f64 * b, null()))),
        (Duration(a), Float(b)) if symbol == '/' => return make(Duration(number::fogu_float_to_int(a as f64 / b, null()))),
        (Float(a), Duration(b)) if symbol == '*' => return make(Duration(number::fogu_float_to_int(a * b as f64, null()))),
        (Text(a), Text(b)) if symbol == '+' => return make(Text(text::fogu_str_concat(a, b))),
        (List(a), List(b)) if symbol == '+' => {
            let all: Vec<Any> = items(a).iter().chain(items(b)).map(|v| retain(*v)).collect();
            return new_list(&all);
        }
        (a, b) => {
            let symbol = if symbol == '^' { "**".into() } else { symbol.to_string() };
            die(format!("operator '{symbol}' not applicable between '{}' and '{}'", a.name(), b.name()))
        }
    };
    make(Float(match symbol {
        '+' => x + y,
        '-' => x - y,
        '*' => x * y,
        '/' => x / y,
        '%' => number::fogu_fmod(x, y),
        _ => number::fogu_fpow(x, y),
    }))
}

fn whole(symbol: char, a: i64, b: i64) -> i64 {
    if matches!(symbol, '/' | '%') && b == 0 {
        fogu_panic(0, null());
    }
    let result = match symbol {
        '+' => a.checked_add(b),
        '-' => a.checked_sub(b),
        '*' => a.checked_mul(b),
        '/' => a.checked_div(b),
        '%' => Some(a.wrapping_rem(b)),
        _ => Some(number::fogu_ipow(a, b, null())),
    };
    result.unwrap_or_else(|| {
        fogu_panic(1, null());
        0
    })
}

#[no_mangle]
pub unsafe extern "C" fn fogu_any_negative(v: Any) -> Any {
    match read(v) {
        Value::Int(i) => make(Value::Int(whole('-', 0, i))),
        Value::Float(f) => make(Value::Float(-f)),
        Value::Duration(ns) => make(Value::Duration(whole('-', 0, ns))),
        v => die(format!("operator '-' not applicable to '{}'", v.name())),
    }
}

// ---- parts ----

#[no_mangle]
pub unsafe extern "C" fn fogu_any_len(v: Any) -> i64 {
    match read(v) {
        Value::Text(s) => text::fogu_str_len(s),
        Value::List(l) | Value::Pair(l) => items(l).len() as i64,
        Value::Map(m) => map::entries(m).len() as i64,
        Value::Bytes(b) => bytes::view(b).len() as i64,
        v => die(format!("'len' does not take {}", v.name())),
    }
}

/// A struct only has what its declaration says.
pub unsafe fn no_member(o: *mut Object, what: &str, name: Str) -> ! {
    die([what.as_bytes(), b" '", text::bytes(name), b"' does not exist on '", &shown((*o).name), b"'"].concat())
}

/// Calls a method of a struct, if it has it.
pub unsafe fn struct_method(v: Any, o: *mut Object, name: Str, args: &[Any]) -> Option<Any> {
    for (k, method) in text::bytes((*o).methods).split(|c| *c == b',').enumerate() {
        let mut parts = method.split(|c| *c == b':');
        if parts.next() != Some(text::bytes(name)) {
            continue;
        }
        let wants = parts.next().and_then(|n| std::str::from_utf8(n).ok()?.parse().ok()).unwrap_or(0);
        let changes = parts.next() == Some(b"m");
        let args = arguments(args, wants);
        let (me, raised) = (task::current(), lend(v, o, changes, false));
        // it may be the last one that has the struct
        retain(v);
        let result = ((*o).call)(&raw mut (*o).handle as i64, k as i64, args.as_ptr() as i64);
        give_back(v, o, changes, me, raised);
        fogu_any_release(v);
        return Some(result);
    }
    None
}

/// `v.name`; a map without the key gives `nil`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_field(v: Any, name: Str) -> Any {
    match read(v) {
        Value::Map(m) => {
            let found = fogu_map_find(m, name as i64) as *const Any;
            if found.is_null() { NIL } else { retain(*found) }
        }
        Value::Struct(o) => match (*o).field(name) {
            Some(k) => ((*o).access)((*o).handle, k, 0),
            None => no_member(o, "field", name),
        },
        Value::Duration(ns) => match text::bytes(name) {
            b"ns" => make(Value::Int(ns)),
            b"us" => make(Value::Int(ns / 1_000)),
            b"ms" => make(Value::Int(ns / 1_000_000)),
            b"seconds" => make(Value::Float(ns as f64 / 1e9)),
            b"minutes" => make(Value::Float(ns as f64 / 6e10)),
            b"hours" => make(Value::Float(ns as f64 / 3.6e12)),
            _ => die([b"a duration has no field '", text::bytes(name), b"'"].concat()),
        },
        Value::Error(s) if text::bytes(name) == b"message" => make(Value::Text(fogu_str_copy(s))),
        Value::Error(s) if text::bytes(name) == b"code" => make(Value::Text(fogu_str_copy(text::fogu_error_code(s)))),
        v => die([b"access '.", text::bytes(name), b"' not applicable to '", v.name().as_bytes(), b"'"].concat()),
    }
}
// ---- a map that becomes a struct ----

#[no_mangle]
pub unsafe extern "C" fn fogu_any_is_struct(v: Any) -> i64 {
    matches!(read(v), Value::Struct(_)).into()
}

/// A map, or `nil` for an empty one, whose keys are all in `fields`: "a, b".
#[no_mangle]
pub unsafe extern "C" fn fogu_any_options(v: Any, name: Str, fields: Str) -> Any {
    let m = match read(v) {
        Value::Nil => return NIL,
        Value::Map(m) => m,
        Value::Struct(o) if text::bytes((*o).name) == text::bytes(name) => {
            let name = shown(name);
            die([b"the ", &name[..], b" stays in the any: take a reference to it, '&", &name, b"'"].concat());
        }
        other => mismatch(name, other),
    };
    let known = || text::bytes(fields).split(|c| *c == b',').map(|f| f.trim_ascii());
    if let Some((key, _)) = sorted(m).into_iter().find(|(key, _)| !known().any(|f| f == text::bytes(*key))) {
        die([&b"'"[..], &shown(name), b"' has no field '", text::bytes(key), b"'; it has: ", text::bytes(fields)].concat());
    }
    retain(v)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_has(v: Any, name: Str) -> i64 {
    matches!(read(v), Value::Map(m) if fogu_map_find(m, name as i64) != 0).into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_option(v: Any, name: Str, whole: Str) -> Any {
    if fogu_any_has(v, name) == 0 {
        die([&b"'"[..], text::bytes(name), b"' of '", &shown(whole), b"' is missing, and it has no default value"].concat());
    }
    fogu_any_field(v, name)
}

/// `v.name = x`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_set_field(v: Any, name: Str, x: Any) {
    if let Value::Struct(o) = read(v) {
        let Some(k) = (*o).field(name) else { no_member(o, "field", name) };
        let raised = lend(v, o, true, false);
        give_back(v, o, true, task::current(), raised);
        // 0 is the sign to read
        ((*o).access)((*o).handle, k, if x == 0 { NIL } else { retain(x) });
        return;
    }
    let Value::Map(m) = read(v) else {
        die([b"cannot set the field '", text::bytes(name), b"' of '", read(v).name().as_bytes(), b"'"].concat())
    };
    change(v);
    put(m, name, retain(x));
}

/// The position in something with `length`; a negative one counts from the end.
fn position(i: i64, length: usize) -> usize {
    let k = if i < 0 { i + length as i64 } else { i };
    if k as u64 >= length as u64 {
        die(format!("index {i} out of bounds (length {length})"));
    }
    k as usize
}

/// `v[key]`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_index(v: Any, key: Any) -> Any {
    match (read(v), read(key)) {
        (Value::Map(_), Value::Text(name)) => fogu_any_field(v, name),
        (Value::List(l) | Value::Pair(l), Value::Int(i)) => retain(items(l)[position(i, items(l).len())]),
        (Value::Bytes(b), Value::Int(i)) => make(Value::Int(bytes::fogu_bytes_get(b, i, null()))),
        (Value::Text(s), Value::Int(i)) => {
            let all: Vec<char> = String::from_utf8_lossy(text::bytes(s)).chars().collect();
            new_text(all[position(i, all.len())].to_string())
        }
        (v, key) => die(format!("cannot index '{}' with '{}'", v.name(), key.name())),
    }
}
/// `v[key] = x`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_set_index(v: Any, key: Any, x: Any) {
    match (read(v), read(key)) {
        (Value::Map(_), Value::Text(name)) => fogu_any_set_field(v, name, x),
        (Value::List(l), Value::Int(i)) => {
            change(v);
            let place = (&raw const items(l)[position(i, items(l).len())]).cast_mut();
            fogu_any_release(place.replace(retain(x)));
        }
        (Value::Bytes(b), Value::Int(i)) => {
            change(v);
            bytes::fogu_bytes_set(b, i, fogu_any_to_int(x, 0, 255, c"a byte".as_ptr()), null());
        }
        (v, key) => die(format!("cannot set an index '{}' of '{}'", key.name(), v.name())),
    }
}

/// What `for x in v` goes through, as a new `list<any>`: elements, characters, or the keys of a map.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_items(v: Any) -> i64 {
    let all: Vec<Any> = match read(v) {
        Value::List(l) | Value::Pair(l) => items(l).iter().map(|v| retain(*v)).collect(),
        Value::Map(m) => sorted(m).iter().map(|(key, _)| new_text(text::bytes(*key))).collect(),
        Value::Text(s) => String::from_utf8_lossy(text::bytes(s)).chars().map(|c| new_text(c.to_string())).collect(),
        Value::Bytes(b) => bytes::view(b).iter().map(|b| make(Value::Int((*b).into()))).collect(),
        v => die(format!("cannot go through a value of type '{}'", v.name())),
    };
    raw_list(&all)
}
/// What `for x in v` goes through: `v` if it is a channel, or a new list as `fogu_any_items` gives it.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_iterable(v: Any) -> Any {
    if let Value::Channel(_) = read(v) {
        return retain(v);
    }
    make(Value::List(fogu_any_items(v)))
}
/// The element `i` of what `fogu_any_iterable` gave, or what the channel receives: a new reference, or 0
/// at the end.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_next(v: Any, i: i64) -> Any {
    match read(v) {
        Value::List(l) => items(l).get(i as usize).map_or(0, |v| retain(*v)),
        Value::Channel(o) => ((*o).call)((*o).handle, 0, 0),
        _ => 0,
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_ended(v: Any) -> i64 {
    (v == 0).into()
}
/// The second of `for a, b in v`: the same, but the values of a map.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_seconds(v: Any) -> i64 {
    if let Value::Map(m) = read(v) {
        return raw_list(&sorted(m).iter().map(|(_, v)| retain(**v)).collect::<Vec<_>>());
    }
    fogu_any_items(v)
}
/// The first of `for a, b in v`: the positions, or the keys of a map.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_firsts(v: Any) -> i64 {
    if let Value::Map(_) = read(v) {
        return fogu_any_items(v);
    }
    raw_list(&(0..fogu_any_len(v)).map(|i| make(Value::Int(i))).collect::<Vec<_>>())
}

// ---- calls ----

/// The arguments, for who takes them: those that are missing are `nil`, and one too many is an error.
unsafe fn arguments(args: &[Any], wants: usize) -> Vec<Any> {
    if args.len() > wants {
        die(format!("this function takes {wants} argument(s), got {}", args.len()));
    }
    let mut all: Vec<Any> = args.iter().map(|v| retain(*v)).collect();
    all.resize(wants, NIL);
    all
}

pub unsafe fn call(f: *mut Function, args: &[Any]) -> Any {
    let all = arguments(args, (*f).arity as usize);
    ((*f).call)((*f).object, all.as_ptr() as i64)
}

/// `f(args)`, with the arguments in a `list<any>`.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_call(f: Any, args: i64) -> Any {
    let Value::Function(target) = read(f) else { die(format!("a value of type '{}' cannot be called", read(f).name())) };
    // the function may change the variable that it came from
    retain(f);
    let result = call(target, items(args));
    fogu_any_release(f);
    result
}
