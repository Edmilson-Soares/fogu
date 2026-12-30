//! The methods of an `any`, chosen by its kind when the program runs: those of text, lists, maps and
//! bytes, with the names of Fogu 0.8 (`startsWith`) and of the typed values (`starts_with`).

use super::{json_any, text as methods};
use crate::runtime::any::*;
use crate::runtime::bytes::{self, *};
use crate::runtime::list::{self, items};
use crate::runtime::map::{self, fogu_map_find, fogu_map_remove};
use crate::runtime::output::die;
use crate::runtime::text::{self, Str};
use std::cmp::Ordering;
use std::collections::HashMap;

/// The arguments of a call to a method.
struct Args<'a> {
    method: &'a str,
    all: &'a [Any],
}

impl Args<'_> {
    fn get(&self, i: usize) -> Any {
        *self.all.get(i).unwrap_or_else(|| die(format!("'{}' expects more arguments", self.method)))
    }

    fn wrong(&self, i: usize, wanted: &str) -> ! {
        let got = unsafe { read(self.get(i)) }.name();
        die(format!("'{}': argument {} must be {wanted}, got {got}", self.method, i + 1))
    }

    unsafe fn text(&self, i: usize) -> Str {
        if let Value::Text(s) = read(self.get(i)) { s } else { self.wrong(i, "str") }
    }

    unsafe fn int(&self, i: usize) -> i64 {
        if let Value::Int(n) = read(self.get(i)) { n } else { self.wrong(i, "int") }
    }

    unsafe fn int_or(&self, i: usize, other: i64) -> i64 {
        if i < self.all.len() { self.int(i) } else { other }
    }

    unsafe fn flag(&self, i: usize) -> i64 {
        (i < self.all.len() && read(self.all[i]).truthy()).into()
    }

    /// Calls the function that is the argument `i`.
    unsafe fn call(&self, i: usize, args: &[Any]) -> Any {
        if let Value::Function(f) = read(self.get(i)) { call(f, args) } else { self.wrong(i, "a function") }
    }

    unsafe fn test(&self, i: usize, args: &[Any]) -> bool {
        let result = self.call(i, args);
        let yes = read(result).truthy();
        fogu_any_release(result);
        yes
    }
}

/// `v.name(args)`, with the arguments in a `list<any>`. In a map, a function with that name is called.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_method(v: Any, name: Str, args: i64) -> Any {
    let args = items(args);
    if let Value::Map(m) = read(v) {
        let found = fogu_map_find(m, name as i64) as *const Any;
        if !found.is_null() {
            if let Value::Function(f) = read(*found) {
                // the function may take itself out of the map
                let kept = retain(*found);
                let result = call(f, args);
                fogu_any_release(kept);
                return result;
            }
        }
    }
    if let Value::Struct(o) = read(v) {
        return struct_method(v, o, name, args).unwrap_or_else(|| {
            // a field with a function
            let field = fogu_any_field(v, name);
            let Value::Function(f) = read(field) else { no_member(o, "method", name) };
            let result = call(f, args);
            fogu_any_release(field);
            result
        });
    }
    let written = String::from_utf8_lossy(text::bytes(name));
    let method = snake(&written);
    let args = Args { method: &written, all: args };
    let found = match read(v) {
        Value::Text(s) => of_text(s, &method, &args),
        Value::List(l) | Value::Pair(l) => of_list(v, l, &method, &args),
        Value::Map(m) => of_map(v, m, &method, &args),
        Value::Bytes(b) => of_bytes(v, b, &method, &args),
        Value::Weak(w) if method == "get" => Some(weak::get(w)),
        _ => None,
    };
    let found = match found {
        None => json_any::method(v, &written, args.all),
        found => found,
    };
    found.unwrap_or_else(|| die(format!("'{}' has no method '{written}'", read(v).name())))
}

/// `startsWith` is `starts_with`, and `readU16`, `read_u16`.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn bool(b: bool) -> Any {
    unsafe { make(Value::Bool(b)) }
}
fn int(i: i64) -> Any {
    unsafe { make(Value::Int(i)) }
}

// ---- text ----

unsafe fn of_text(s: Str, method: &str, args: &Args) -> Option<Any> {
    // what the functions of `base/text.rs` leave there
    let out = || new_text(text::bytes(methods::fogu_text_out()));
    // each text of the list goes to its value
    let parts = |fill: &dyn Fn(i64)| {
        let list = list::fogu_list_new(0);
        fill(list);
        let all: Vec<Any> = items(list).iter().map(|s| fogu_any_text(*s as Str)).collect();
        list::fogu_list_free(list);
        new_list(&all)
    };
    Some(match method {
        "len" => int(text::fogu_str_len(s)),
        "upper" | "lower" => {
            methods::fogu_text_case(s, (method == "upper").into());
            out()
        }
        "trim" | "trim_start" | "trim_end" => {
            methods::fogu_text_trim(s, (method != "trim_end").into(), (method != "trim_start").into());
            out()
        }
        "split" => parts(&|to| methods::fogu_text_split(s, args.text(0), to)),
        "lines" => parts(&|to| methods::fogu_text_lines(s, to)),
        "chars" => parts(&|to| methods::fogu_text_chars(s, to)),
        "contains" => bool(methods::fogu_text_find(s, args.text(0)) >= 0),
        "starts_with" => bool(methods::fogu_text_starts(s, args.text(0)) != 0),
        "ends_with" => bool(methods::fogu_text_ends(s, args.text(0)) != 0),
        "index_of" => int(methods::fogu_text_find(s, args.text(0))),
        "last_index_of" => int(methods::fogu_text_find_last(s, args.text(0))),
        "replace" => {
            methods::fogu_text_replace(s, args.text(0), args.text(1));
            out()
        }
        "repeat" => {
            methods::fogu_text_repeat(s, args.int(0));
            out()
        }
        "slice" => {
            methods::fogu_text_slice(s, args.int_or(0, 0), args.int_or(1, i64::MAX));
            out()
        }
        "pad_start" | "pad_end" => {
            methods::fogu_text_pad(s, args.int(0), args.text(1), (method == "pad_start").into());
            out()
        }
        _ => return None,
    })
}

// ---- lists ----

/// Values that a method goes through while the functions it calls may change the list.
struct Held(Vec<Any>);

/// Where `x` is in a typed `list<any>`, as `index_of` of an `any` finds it.
unsafe fn find(l: i64, x: Any) -> Option<usize> {
    let held = Held::of(l);
    held.0.iter().position(|v| equal(x, *v))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_list_contains(l: i64, x: Any) -> i64 {
    find(l, x).is_some().into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_any_list_index_of(l: i64, x: Any) -> i64 {
    find(l, x).map_or(-1, |i| i as i64)
}

impl Held {
    unsafe fn of(l: i64) -> Held {
        Held(items(l).iter().map(|v| retain(*v)).collect())
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        self.0.iter().for_each(|v| unsafe { fogu_any_release(*v) });
    }
}

/// Where `slice` starts and ends: what is outside is left out.
unsafe fn range(args: &Args, length: usize) -> std::ops::Range<usize> {
    let length = length as i64;
    let place = |i: i64| if i < 0 { i.saturating_add(length).max(0) } else { i.min(length) } as usize;
    let (from, to) = (place(args.int_or(0, 0)), place(args.int_or(1, length)));
    from..to.max(from)
}

unsafe fn of_list(v: Any, l: i64, method: &str, args: &Args) -> Option<Any> {
    let all = items(l);
    let shared = |all: &[Any]| new_list(&all.iter().map(|v| retain(*v)).collect::<Vec<_>>());
    let found = |v: Option<&Any>| v.map_or(NIL, |v| retain(*v));
    Some(match method {
        "len" => int(all.len() as i64),
        "push" | "unshift" => {
            for (i, x) in args.all.iter().enumerate() {
                change(v);
                list::insert(l, if method == "push" { items(l).len() } else { i }, retain(*x));
            }
            retain(v)
        }
        "insert" => {
            let (at, x) = (args.int(0), args.get(1));
            let at = usize::try_from(at).ok().filter(|i| *i <= all.len());
            let at = at.unwrap_or_else(|| die(format!("insert: index {} out of bounds (length {})", args.int(0), all.len())));
            change(v);
            list::insert(l, at, retain(x));
            retain(v)
        }
        "pop" | "shift" => {
            change(v);
            match all.len() {
                0 => NIL,
                n => list::remove(l, if method == "pop" { n - 1 } else { 0 }),
            }
        }
        "remove" => {
            change(v);
            let i = args.int(0);
            let at = if i < 0 { i + all.len() as i64 } else { i };
            if at as u64 >= all.len() as u64 {
                die(format!("remove: index {i} out of bounds (length {})", all.len()));
            }
            list::remove(l, at as usize)
        }
        "clear" => {
            change(v);
            cycles::empty(read(v));
            NIL
        }
        "first" => found(all.first()),
        "last" => found(all.last()),
        // as in 0.8.9: `x.equals(element)` of the argument, until one is equal. The `equals` of a struct
        // may change the list
        "contains" | "index_of" => {
            let first = find(l, args.get(0));
            if method == "contains" { bool(first.is_some()) } else { int(first.map_or(-1, |i| i as i64)) }
        }
        "join" => {
            let by = if args.all.is_empty() { &[] } else { text::bytes(args.text(0)) };
            let mut out = Vec::new();
            for (i, v) in all.iter().enumerate() {
                if i > 0 {
                    out.extend_from_slice(by);
                }
                write(*v, &mut out);
            }
            new_text(out)
        }
        "reverse" => new_list(&all.iter().rev().map(|v| retain(*v)).collect::<Vec<_>>()),
        "slice" => shared(&all[range(args, all.len())]),
        "concat" => {
            let Value::List(other) = read(args.get(0)) else { args.wrong(0, "list") };
            shared(&[all, items(other)].concat())
        }
        "clone" => shared(all),
        "deep_clone" => deep_clone(v),
        "sort" => sort(l, args),
        "map" | "filter" | "find" | "find_index" | "any" | "all" | "each" | "reduce" => with_function(l, method, args),
        _ => return None,
    })
}

unsafe fn with_function(l: i64, method: &str, args: &Args) -> Any {
    let held = Held::of(l);
    let all = &held.0;
    let at = |wanted: bool| all.iter().position(|v| args.test(0, &[*v]) == wanted);
    match method {
        "map" => new_list(&all.iter().map(|v| args.call(0, &[*v])).collect::<Vec<_>>()),
        "filter" => {
            let chosen: Vec<Any> = all.iter().filter(|v| args.test(0, &[**v])).map(|v| retain(*v)).collect();
            new_list(&chosen)
        }
        "find" => at(true).map_or(NIL, |i| retain(all[i])),
        "find_index" => int(at(true).map_or(-1, |i| i as i64)),
        "any" => bool(at(true).is_some()),
        "all" => bool(at(false).is_none()),
        "each" => {
            all.iter().for_each(|v| fogu_any_release(args.call(0, &[*v])));
            NIL
        }
        _ => {
            // without an initial value, the first element
            let (first, rest) = match (args.all.get(1), all.split_first()) {
                (Some(initial), _) => (*initial, &all[..]),
                (None, Some((first, rest))) => (*first, rest),
                (None, None) => return NIL,
            };
            rest.iter().fold(retain(first), |sum, v| {
                let next = args.call(0, &[sum, *v]);
                fogu_any_release(sum);
                next
            })
        }
    }
}

/// A new list, in the order of the values or of `(a, b) => int`, where `(a, b) => a < b` is also accepted.
/// Equal elements keep their order. Not the sort of Rust, which refuses a function that contradicts itself.
unsafe fn sort(l: i64, args: &Args) -> Any {
    let after = |a: Any, b: Any| {
        if args.all.is_empty() {
            return order(a, b) == Some(Ordering::Greater);
        }
        let result = args.call(0, &[a, b]);
        let after = match read(result) {
            Value::Bool(true) => false,
            Value::Bool(false) => args.test(0, &[b, a]),
            Value::Int(n) => n > 0,
            Value::Float(n) => n > 0.0,
            other => die(format!("'sort': the function must give an int, got {}", other.name())),
        };
        fogu_any_release(result);
        after
    };
    let held = Held::of(l);
    let mut all = held.0.clone();
    let mut width = 1;
    while width < all.len() {
        let mut next = Vec::with_capacity(all.len());
        for both in all.chunks(width * 2) {
            let (mut a, mut b) = both.split_at(width.min(both.len()));
            while let (Some(x), Some(y)) = (a.first(), b.first()) {
                let from = if after(*x, *y) { &mut b } else { &mut a };
                next.push(from[0]);
                *from = &from[1..];
            }
            next.extend_from_slice(a);
            next.extend_from_slice(b);
        }
        all = next;
        width *= 2;
    }
    all.iter().for_each(|v| {
        retain(*v);
    });
    new_list(&all)
}

/// A copy that shares nothing that can change; what is twice inside is copied once. A weak reference to what was copied
/// leads to the copy: a child of the new tree has the new parent.
unsafe fn deep_clone(v: Any) -> Any {
    let mut copies: HashMap<Any, Any> = HashMap::new();
    let mut whole = retain(v);
    let mut pending = vec![&raw mut whole];
    let mut weaks: Vec<*mut Any> = Vec::new();
    while let Some(place) = pending.pop() {
        let old = *place;
        if matches!(read(old), Value::Weak(_)) {
            weaks.push(place);
            continue;
        }
        if !matches!(read(old), Value::List(_) | Value::Pair(_) | Value::Map(_) | Value::Bytes(_)) {
            continue;
        }
        *place = match copies.get(&old) {
            Some(copy) => retain(*copy),
            None => {
                let copy = shallow(old);
                copies.insert(old, copy);
                inside(read(copy), &mut |place| pending.push(place));
                copy
            }
        };
        fogu_any_release(old);
    }
    for place in weaks {
        let Value::Weak(w) = read(*place) else { continue };
        if let Some(copy) = copies.get(&weak::target(w)) {
            fogu_any_release(place.replace(weak::fogu_any_weak(*copy)));
        }
    }
    whole
}

// ---- maps ----

unsafe fn of_map(v: Any, m: i64, method: &str, args: &Args) -> Option<Any> {
    Some(match method {
        "len" => int(map::entries(m).len() as i64),
        "keys" if args.all.is_empty() => make(Value::List(fogu_any_items(v))),
        "values" => make(Value::List(fogu_any_seconds(v))),
        "entries" => {
            let all = sorted(m).into_iter().map(|(key, v)| new_list(&[new_text(text::bytes(key)), retain(*v)]));
            new_list(&all.collect::<Vec<_>>())
        }
        "has" => bool(fogu_map_find(m, args.text(0) as i64) != 0),
        "get" => {
            let found = fogu_map_find(m, args.text(0) as i64) as *const Any;
            retain(if found.is_null() { args.all.get(1).copied().unwrap_or(NIL) } else { *found })
        }
        "set" => {
            fogu_any_set_field(v, args.text(0), args.get(1));
            retain(v)
        }
        "remove" => {
            change(v);
            let found = fogu_map_remove(m, args.text(0) as i64) as *const Any;
            if found.is_null() { NIL } else { *found }
        }
        "clear" => {
            change(v);
            cycles::empty(read(v));
            NIL
        }
        "merge" => {
            let Value::Map(other) = read(args.get(0)) else { args.wrong(0, "map") };
            let copy = shallow(v);
            if let Value::Map(new) = read(copy) {
                map::entries(other).for_each(|(key, v)| put(new, key, retain(*v)));
            }
            copy
        }
        "clone" => shallow(v),
        "deep_clone" => deep_clone(v),
        _ => return None,
    })
}

// ---- bytes ----

/// The bytes of what `append` and the searches take: bytes, text, a list of ints or one byte.
unsafe fn data(v: Any) -> Vec<u8> {
    match read(v) {
        Value::Int(_) => vec![fogu_any_to_int(v, 0, 255, c"a byte".as_ptr()) as u8],
        _ => {
            let b = fogu_any_convert_bytes(v);
            let data = bytes::view(b).to_vec();
            fogu_bytes_free(b);
            data
        }
    }
}

unsafe fn of_bytes(v: Any, b: i64, method: &str, args: &Args) -> Option<Any> {
    let all = &*bytes::view(b);
    let new = |data: &[u8]| make(Value::Bytes(bytes::new(data)));
    let find = |part: &[u8], from: i64| {
        let part = bytes::new(part);
        let at = fogu_bytes_find(b, part, from);
        fogu_bytes_free(part);
        at
    };
    Some(match method {
        "len" => int(all.len() as i64),
        "is_empty" => bool(all.is_empty()),
        "text" | "to_string" => {
            let encoding = if args.all.is_empty() { c"utf8".as_ptr() } else { args.text(0) };
            new_text(text::bytes(fogu_bytes_text(b, encoding)))
        }
        "hex" => new_text(to_hex(all)),
        "base64" => new_text(to_base64(all, false)),
        "to_list" => make(Value::List(fogu_any_items(v))),
        "get" => {
            let i = args.int(0);
            let i = if i < 0 { i + all.len() as i64 } else { i };
            usize::try_from(i).ok().and_then(|i| all.get(i)).map_or(NIL, |b| int((*b).into()))
        }
        "push" | "append" | "write" => {
            change(v);
            for x in args.all {
                let more = bytes::new(&data(*x));
                fogu_bytes_append(b, more);
                fogu_bytes_free(more);
            }
            retain(v)
        }
        "concat" => {
            let mut whole = all.to_vec();
            args.all.iter().for_each(|x| whole.extend(data(*x)));
            new(&whole)
        }
        "slice" => new(&all[range(args, all.len())]),
        "copy" | "clone" | "deep_clone" => new(all),
        "index_of" => int(find(&data(args.get(0)), args.int_or(1, 0))),
        "contains" | "includes" => bool(find(&data(args.get(0)), 0) >= 0),
        "starts_with" => bool(all.starts_with(&data(args.get(0)))),
        "ends_with" => bool(all.ends_with(&data(args.get(0)))),
        "equals" => bool(all == data(args.get(0))),
        "split" => {
            let by = data(args.get(0));
            let mut parts = Vec::new();
            let mut from = 0;
            while !by.is_empty() {
                let at = find(&by, from as i64);
                if at < 0 {
                    break;
                }
                parts.push(new(&all[from..at as usize]));
                from = at as usize + by.len();
            }
            parts.push(new(&all[from..]));
            new_list(&parts)
        }
        "fill" => {
            change(v);
            let byte = fogu_any_to_int(args.get(0), 0, 255, c"a byte".as_ptr()) as u8;
            let rest = Args { method: args.method, all: &args.all[1..] };
            let part = range(&rest, all.len());
            bytes::view_mut(b)[part].fill(byte);
            retain(v)
        }
        "reverse" => {
            change(v);
            bytes::view_mut(b).reverse();
            retain(v)
        }
        "clear" => {
            change(v);
            fogu_bytes_clear(b);
            NIL
        }
        _ => return number(v, b, method, args),
    })
}

/// `read_u16(at, big)`, `write_f32(at, value, big)`.
unsafe fn number(v: Any, b: i64, method: &str, args: &Args) -> Option<Any> {
    let (action, kind) = method.split_once('_')?;
    let size = match kind.get(1..)? {
        "8" => 1,
        "16" => 2,
        "32" => 4,
        "64" => 8,
        _ => return None,
    };
    let signed = match (&kind[..1], size) {
        ("u", 1 | 2 | 4) => 0,
        ("i", _) => 1,
        ("f", 4 | 8) => 2,
        _ => return None,
    };
    Some(match (action, signed) {
        ("read", 2) => make(Value::Float(fogu_bytes_read_float(b, args.int(0), size, args.flag(1)))),
        ("read", _) => int(fogu_bytes_read(b, args.int(0), size, signed, args.flag(1))),
        ("write", 2) => {
            change(v);
            fogu_bytes_write_float(b, args.int(0), size, fogu_any_to_float(args.get(1), c"float".as_ptr()), args.flag(2));
            NIL
        }
        ("write", _) => {
            change(v);
            fogu_bytes_write(b, args.int(0), size, signed, args.int(1), args.flag(2));
            NIL
        }
        _ => return None,
    })
}
