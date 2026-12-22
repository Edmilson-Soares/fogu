//! Values that are inside themselves, `a.me = a` or an object whose functions keep it: their references never
//! get to 0. The lists and maps that lose a reference and still have others are suspects; from time to time
//! this follows them, and what only has references from what it found is freed.

use super::*;
use crate::per_thread;
use crate::runtime::task;
use std::collections::HashMap;

/// The fewest suspects that are worth the work.
const FEW: usize = 10_000;

struct State {
    suspects: Vec<*mut Node>,
    /// With how many suspects it begins: more if there was a lot to follow, so that the cost is spread.
    limit: usize,
    working: bool,
    seen: Vec<*mut Any>,
    /// A function also shows what it keeps when it is in other places: to freeze, not to collect.
    all: bool,
}
per_thread! { static STATE: State = State { suspects: Vec::new(), limit: FEW, working: false, seen: Vec::new(), all: false }; }

/// The node lost a reference, and has others.
pub unsafe fn suspect(n: *mut Node) {
    if (*n).frozen == Frozen::Global || (*n).suspect != 0 || !matches!((*n).value, Value::List(_) | Value::Pair(_) | Value::Map(_) | Value::Struct(_)) {
        return;
    }
    let state = STATE.get();
    if state.working {
        return;
    }
    if state.suspects.is_empty() && task::several() {
        (*task::core()).end = Some(fogu_any_end);
    }
    state.suspects.push(n);
    (*n).suspect = state.suspects.len() as u32;
    if state.suspects.len() >= state.limit {
        collect();
    }
}

pub unsafe fn forget(n: *mut Node) {
    if (*n).suspect != 0 {
        let suspects = &mut STATE.get().suspects;
        let at = (*n).suspect;
        (*n).suspect = 0;
        suspects.swap_remove(at as usize - 1);
        if let Some(moved) = suspects.get(at as usize - 1) {
            (**moved).suspect = at;
        }
    }
}

/// What is being followed has an `any` here.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_seen(place: i64) {
    STATE.get().seen.push(place as *mut Any);
}

/// The places of each `any` that a function or a struct keeps.
pub unsafe fn seen(see: extern "C" fn(i64), object: i64) -> Vec<*mut Any> {
    see(object);
    std::mem::take(&mut STATE.get().seen)
}

/// The same, also of the functions that are in other places.
pub unsafe fn seen_all(see: extern "C" fn(i64), object: i64) -> Vec<*mut Any> {
    let state = STATE.get();
    let before = std::mem::replace(&mut state.all, true);
    see(object);
    state.all = before;
    std::mem::take(&mut state.seen)
}

/// The object of a closure lost a reference and has others: what it keeps is a suspect.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_lost(object: i64, see: i64) {
    let see: extern "C" fn(i64) = std::mem::transmute(see as usize);
    for place in seen_all(see, object) {
        let n = node(*place);
        // one without references is being freed: what it keeps may lead back to it
        if !n.is_null() && (*n).references.load(Relaxed) > 0 {
            suspect(n);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_any_seeing_all() -> i64 {
    STATE.get().all.into()
}

/// The end of the program, on each core: what is left is only of interest to who looks for leaks.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_end() {
    if !libc::getenv(c"FOGU_MEMCHECK".as_ptr()).is_null() {
        collect();
    }
}

/// What the collector follows: a node, or the object of a function that a typed closure made, which
/// several nodes of functions may share (`let g = fn...`, `m.a = g`, `m.b = g`) and typed code may also have.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Vertex {
    Node(*mut Node),
    /// The object and the function that shows what it keeps.
    Closure(i64, extern "C" fn(i64)),
}

impl Vertex {
    /// How many references it has.
    unsafe fn references(self) -> i64 {
        match self {
            Vertex::Node(n) => (*n).references.load(Relaxed),
            // the second word of the object of a closure is its number of references
            Vertex::Closure(object, _) => *(object as *const i64).add(1),
        }
    }
}

/// What is directly inside and may lead back to it.
unsafe fn children(v: Vertex, see: &mut dyn FnMut(Vertex)) {
    let mut follow = |v: Any| {
        let n = node(v);
        let leads = !n.is_null() && matches!((*n).value, Value::List(_) | Value::Pair(_) | Value::Map(_) | Value::Function(_) | Value::Struct(_));
        // another core may have those of a global
        if leads && (*n).frozen != Frozen::Global {
            see(Vertex::Node(n));
        }
    };
    let n = match v {
        Vertex::Node(n) => n,
        Vertex::Closure(object, show) => return seen_all(show, object).into_iter().for_each(|place| follow(*place)),
    };
    match (*n).value {
        // what it keeps is the object's, which is alive while something else has it
        Value::Function(f) if (*f).object != 0 => see(Vertex::Closure((*f).object, (*f).see)),
        Value::Function(_) => {}
        Value::Struct(o) => seen((*o).see, (*o).handle).into_iter().for_each(|place| follow(*place)),
        value => inside(value, &mut |place| follow(*place)),
    }
}

unsafe fn collect() {
    let state = STATE.get();
    state.working = true;
    let mut pending: Vec<Vertex> = std::mem::take(&mut state.suspects).into_iter().map(Vertex::Node).collect();
    // the references that each one has from the others
    let mut found: HashMap<Vertex, i64> = HashMap::new();
    for v in &pending {
        if let Vertex::Node(n) = v {
            (**n).suspect = 0;
        }
        found.insert(*v, 0);
    }
    while let Some(v) = pending.pop() {
        children(v, &mut |child| {
            let known = found.len();
            *found.entry(child).or_insert(0) += 1;
            if found.len() > known {
                pending.push(child);
            }
        });
    }
    // what has references from outside is alive, and what it leads to
    let mut alive: Vec<Vertex> = found.iter().filter(|(v, inner)| v.references() > **inner).map(|(v, _)| *v).collect();
    alive.iter().for_each(|v| {
        found.remove(v);
    });
    let visited = found.len() + alive.len();
    while let Some(v) = alive.pop() {
        children(v, &mut |child| {
            if found.remove(&child).is_some() {
                alive.push(child);
            }
        });
    }
    // what is alive would be walked again: the next time waits for as many suspects. What was freed
    // does not count, or a program that makes much garbage would wait longer and longer.
    let survivors = visited - found.len();
    // the rest is emptied while something holds it; the objects of closures go with the last of their
    // functions
    let dead: Vec<Any> = found.into_keys().filter_map(|v| if let Vertex::Node(n) = v { Some(retain(n as Any)) } else { None }).collect();
    for v in &dead {
        empty(read(*v));
    }
    dead.into_iter().for_each(|v| fogu_any_release(v));
    state.limit = FEW.max(survivors);
    state.working = false;
}

/// Takes everything out of a list or map, and each `any` out of a struct.
pub unsafe fn empty(v: Value) {
    match v {
        Value::List(l) | Value::Pair(l) => {
            while !items(l).is_empty() {
                fogu_any_release(list::remove(l, items(l).len() - 1));
            }
        }
        Value::Map(m) => {
            while let Some((key, _)) = map::entries(m).last() {
                fogu_any_release(*(map::fogu_map_remove(m, key as i64) as *const Any));
            }
        }
        Value::Struct(o) => seen((*o).see, (*o).handle).into_iter().for_each(|place| fogu_any_release(place.replace(NIL))),
        _ => {}
    }
}
