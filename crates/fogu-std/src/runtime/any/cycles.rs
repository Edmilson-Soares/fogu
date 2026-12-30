//! Values that are inside themselves, `a.me = a` or an object whose functions keep it: their references never
//! get to 0. The lists and maps that lose a reference and still have others are suspects; from time to time
//! this follows them, and what only has references from what it found is freed.
//!
//! Only a program that may make a cycle has this: its `main` begins with `fogu_any_collector`, the only function that
//! leads to the collector. The compiler does not call it in the others (`frontend/cores.rs`), and the linker leaves
//! all of it out. The rest of the runtime asks `collector()`, never the functions of here.

use super::*;
use crate::per_thread;
use crate::runtime::{memory, task};
use std::collections::HashMap;
use std::sync::atomic::AtomicPtr;

/// What the end of a reference calls, in a program that has the collector.
pub struct Collector {
    pub suspect: unsafe fn(*mut Node),
    pub forget: unsafe fn(*mut Node),
    pub measure: unsafe fn(),
}
/// It has a name outside of the library so that LLVM cannot see that only one value is ever put here: it would call the
/// functions of that value straight from the end of a reference, and every program would have them.
#[export_name = "fogu_any_collects"]
pub static COLLECTOR: AtomicPtr<Collector> = AtomicPtr::new(null_mut());

/// The collector, if the program has one.
#[inline(always)]
pub fn collector() -> Option<&'static Collector> {
    unsafe { COLLECTOR.load(Relaxed).as_ref() }
}

/// The program may make cycles: before its first value, and before any other core.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_collector() {
    static ALL: Collector = Collector { suspect, forget, measure };
    memory::count_held_bytes();
    COLLECTOR.store((&raw const ALL).cast_mut(), Relaxed);
}

/// The fewest suspects that are worth the work.
const FEW: usize = 10_000;
/// The fewest bytes that the program, on all cores, holds more than after the last collection (values, text,
/// bytes, the items of lists and maps) after which one suspect is enough: garbage that holds much memory does
/// not wait for as many suspects as there are values alive.
const BYTES: usize = 4 << 20;
/// After a collection, the program may hold `1 / SHARE` more than it held then before the next one (at least
/// `BYTES`): garbage cycles take about an eighth more memory than what is held (`grown` lowers the base when
/// less is held, so what was alive at a peak does not count). Measured (round 5,
/// FOGU_CORES=1/4/8, two runs each): with 4, 100,000 live rows and 100,000 garbage cycles of 20 KB text took
/// 110-124 MB, over the bound of gc_live_rows (1.2 x (rows alone + garbage alone) + 20 MB, 117-127 MB) once;
/// with 8, 94-112 MB against 126-134 MB. The CPU time of gc_live_cycles went from 4.5-5.2 s to 4.6-6.2 s
/// (load 4-5). Side by side with 0.8.9 (round 6, load 2.4-3): gc_freq takes 1.8-2.0 x its CPU time, gc_small
/// 2.2-2.4 x, gc_big_text 2.5-2.7 x (docs/DYNAMIC.md).
const SHARE: usize = 8;
/// Suspects between two reads of what all cores hold, when a read is fast.
const EVERY: usize = 64;
/// A read of what is held that takes longer than this (in nanoseconds) doubles `every`, up to `EVERY << 12`:
/// with the system malloc it takes about a microsecond, under libgmalloc it walks every block, and reading it
/// every 64 suspects made gc_lost_storm take 450 s.
const SLOW: u128 = 20_000;
/// Bytes made here between two reads of what all cores hold.
const STEP: usize = 1 << 20;

struct State {
    suspects: Vec<*mut Node>,
    /// With how many suspects it begins: more if there was a lot to follow, so that the cost is spread.
    limit: usize,
    /// Bytes held by all cores more than `base` after which any suspect is enough: an eighth of what the program
    /// holds, at least `BYTES`. What is freed as soon as it is dropped does not count: only what stays.
    bytes: usize,
    /// What the program held when `bytes` was set.
    base: isize,
    /// `made` of this core after which `grown` reads the sum of all cores again.
    check: usize,
    /// After how many suspects `grown` reads it again, and how many there were since the last read: 64, more
    /// while a read is slow (under libgmalloc malloc walks every block to say what is held).
    every: usize,
    since: usize,
    working: bool,
    /// A collection ended, and what it found is being freed: `measure` sets `bytes` after it.
    measure: bool,
}
per_thread! { static STATE: State = State { suspects: Vec::new(), limit: FEW, bytes: BYTES, base: 0, check: 0, every: EVERY, since: 0, working: false, measure: false }; }

/// What `shown` found: also freezing uses it, in a program without the collector.
struct Seen {
    places: Vec<*mut Any>,
    /// The objects of closures that what is being followed keeps, and the function that shows what each
    /// keeps: they are followed one by one, never by recursion.
    closures: Vec<(i64, extern "C" fn(i64))>,
}
per_thread! { static SEEN: Seen = Seen { places: Vec::new(), closures: Vec::new() }; }

/// The node lost a reference, and has others.
unsafe fn suspect(n: *mut Node) {
    if (*n).frozen == Frozen::Global || (*n).suspect != 0 || !matches!((*n).value, Value::List(_) | Value::Pair(_) | Value::Map(_) | Value::Struct(_)) {
        return;
    }
    let state = STATE.get();
    if state.suspects.is_empty() && task::several() {
        (*task::core()).end = Some(fogu_any_end);
    }
    // also while it collects: what loses a reference then is looked at the next time
    state.suspects.push(n);
    (*n).suspect = state.suspects.len() as u32;
    // while it collects, what is held is not read: `held` asks malloc, and under libgmalloc that walks every
    // block (gc_lost_storm: 453 s against 34 s when it was read for each suspect found while collecting)
    if state.working {
        return;
    }
    if state.suspects.len() >= state.limit || grown(state) {
        collect();
    }
}

/// Whether the program holds `bytes` more than after the last collection. The sum of all cores is read
/// after each `STEP` bytes made here and every `every` suspects, not at each suspect: a garbage cycle may hold what
/// another core made (a text received from a channel), and what this core makes may be freed by another.
unsafe fn grown(state: &mut State) -> bool {
    // the garbage of the last collection is still being freed, in the release that called it, and `base`
    // is not measured yet: each suspect of that release would walk again what is alive (gc_freq at
    // FOGU_CORES=8, 1 run in 10: hundreds of walks of 177,000 live cycles, over 15 minutes)
    if state.measure {
        return false;
    }
    let made = (*task::core()).made;
    state.since += 1;
    if made < state.check && state.since < state.every {
        return false;
    }
    state.check = made + STEP;
    state.since = 0;
    let started = std::time::Instant::now();
    let held = memory::held();
    let took = started.elapsed().as_nanos();
    if took > SLOW {
        state.every = (state.every * 2).min(EVERY << 12);
    } else if took < SLOW / 8 && state.every > EVERY {
        state.every /= 2;
    }
    // what was alive at the last collection and has been freed since (by reference counting) no longer
    // counts: the next one waits for an eighth more than what is held now, not more than the peak
    // (hw_peak: 400 MB of texts held through a collection and dropped, then garbage cycles of 256 KB)
    if held < state.base {
        state.base = held;
        state.bytes = BYTES.max(held.max(0) as usize / SHARE);
    }
    held - state.base >= state.bytes as isize
}

/// After a collection, once its garbage is freed: the next one waits until the program holds an eighth more
/// than it holds now (at least `BYTES` more). What a collection walks grows with what is alive, and so does
/// the time until the next one: the collector takes a share of the time that does not grow with the live data.
unsafe fn measure() {
    let state = STATE.get();
    if state.measure {
        state.measure = false;
        let held = memory::held();
        state.base = held;
        state.bytes = BYTES.max(held.max(0) as usize / SHARE);
    }
}

unsafe fn forget(n: *mut Node) {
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
    SEEN.get().places.push(place as *mut Any);
}

/// What is being followed keeps the object of a closure, which `see` shows.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_seen_closure(object: i64, see: i64) {
    if object != 0 {
        SEEN.get().closures.push((object, std::mem::transmute::<usize, extern "C" fn(i64)>(see as usize)));
    }
}

/// The places of each `any` that a function or a struct keeps directly, and the objects of the closures
/// that it keeps.
pub unsafe fn shown(see: extern "C" fn(i64), object: i64) -> (Vec<*mut Any>, Vec<(i64, extern "C" fn(i64))>) {
    see(object);
    let seen = SEEN.get();
    (std::mem::take(&mut seen.places), std::mem::take(&mut seen.closures))
}

/// Only the places.
pub unsafe fn seen(see: extern "C" fn(i64), object: i64) -> Vec<*mut Any> {
    shown(see, object).0
}

/// The object of a closure lost a reference and has others: what it keeps is a suspect.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_lost(object: i64, see: i64) {
    let see: extern "C" fn(i64) = std::mem::transmute(see as usize);
    // the closures that it keeps did not lose a reference
    for place in seen(see, object) {
        let n = node(*place);
        // one without references is being freed: what it keeps may lead back to it
        if !n.is_null() && (*n).references.load(Relaxed) > 0 {
            suspect(n);
        }
    }
}


/// The end of the program, on each core: what is left is only of interest to who looks for leaks.
#[no_mangle]
pub unsafe extern "C" fn fogu_any_end() {
    if !libc::getenv(c"FOGU_MEMCHECK".as_ptr()).is_null() {
        // what a collection frees may leave other cycles without outside references
        let state = STATE.get();
        for _ in 0..1000 {
            collect();
            if state.suspects.is_empty() {
                break;
            }
        }
    }
}

/// What the collector follows: a node, or the object of a function that a typed closure made, which
/// several nodes of functions may share (`let g = fn...`, `m.a = g`, `m.b = g`) and typed code may also have.
#[derive(Clone, Copy)]
enum Vertex {
    Node(*mut Node),
    /// The object and the function that shows what it keeps.
    Closure(i64, extern "C" fn(i64)),
}

// the object alone tells a closure: its function that shows is the same for every vertex of it
impl PartialEq for Vertex {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Vertex::Node(a), Vertex::Node(b)) => a == b,
            (Vertex::Closure(a, _), Vertex::Closure(b, _)) => a == b,
            _ => false,
        }
    }
}
impl Eq for Vertex {}
impl std::hash::Hash for Vertex {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            Vertex::Node(n) => (0u8, *n as usize).hash(state),
            Vertex::Closure(object, _) => (1u8, *object).hash(state),
        }
    }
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
    let (places, closures) = match v {
        Vertex::Closure(object, show) => shown(show, object),
        Vertex::Node(n) => match (*n).value {
            // what it keeps is the object's, which is alive while something else has it
            Value::Function(f) if (*f).object != 0 => return see(Vertex::Closure((*f).object, (*f).see)),
            Value::Function(_) => return,
            Value::Struct(o) => shown((*o).see, (*o).handle),
            value => return inside(value, &mut |place| follow(*place)),
        },
    };
    places.into_iter().for_each(|place| follow(*place));
    closures.into_iter().for_each(|(object, show)| see(Vertex::Closure(object, show)));
}

#[inline(never)]
unsafe fn collect() {
    let state = STATE.get();
    state.working = true;
    (*task::core()).made = 0;
    state.check = 0;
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
    let (mut dead, mut closures) = (Vec::new(), Vec::new());
    for v in found.into_keys() {
        match v {
            Vertex::Node(n) => dead.push(retain(n as Any)),
            Vertex::Closure(object, show) => closures.push((object, show)),
        }
    }
    for v in &dead {
        empty(read(*v));
    }
    // a closure that is garbage lets go of what it keeps, or a struct whose function field keeps the
    // struct would keep itself
    for (object, show) in closures {
        seen(show, object).into_iter().for_each(|place| fogu_any_release(place.replace(NIL)));
    }
    dead.into_iter().for_each(|v| fogu_any_release(v));
    state.limit = FEW.max(survivors);
    // the garbage is freed when the release that called the collector is done: then `measure`
    state.measure = true;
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
            // from the last one, whose place is found without going through the others
            while map::fogu_map_len(m) > 0 {
                let key = *(map::fogu_map_key_addr(m, map::fogu_map_len(m) - 1) as *const i64);
                fogu_any_release(*(map::fogu_map_remove(m, key) as *const Any));
            }
        }
        Value::Struct(o) => seen((*o).see, (*o).handle).into_iter().for_each(|place| fogu_any_release(place.replace(NIL))),
        _ => {}
    }
}
