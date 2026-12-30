//! `weak(v)`: leads to a list, map, struct or function of an `any` and does not keep it. `.get()` gives the value, or
//! `nil` once it was freed. With it, what leads back (a child to its parent) makes no cycle, and the program needs no
//! collector.
//!
//! All the weak references to a value share one `Watch`, that the first one makes. A node only has a mark, `watched`: the
//! `Watch` is found by its address in `WATCHES`, which is of each core, as the values are.

use super::*;
use crate::per_thread;
use std::collections::BTreeMap;

pub struct Watch {
    /// The node, or null once it was freed.
    target: *mut Node,
    /// How many weak references have this.
    holders: usize,
    /// It keeps the node: a global `const` froze one of them, or the node itself.
    keeps: bool,
}

per_thread! { static WATCHES: BTreeMap<*mut Node, *mut Watch> = BTreeMap::new(); }

#[no_mangle]
pub unsafe extern "C" fn fogu_any_weak(v: Any) -> Any {
    let n = node(v);
    match read(v) {
        // of a weak reference, another one to the same
        Value::Weak(w) => {
            return if (*w).keeps || (*w).target.is_null() { retain(v) } else { fogu_any_weak((*w).target as Any) };
        }
        Value::List(_) | Value::Pair(_) | Value::Map(_) | Value::Struct(_) | Value::Function(_) => {}
        other => die(format!("'weak' is for a list, a map, a struct or a function, got {}", other.name())),
    }
    // the values of a global `const` are read by every core, and `WATCHES` is of one
    let keeps = (*n).frozen == Frozen::Global;
    let watch = match WATCHES.get().get(&n).filter(|_| (*n).watched) {
        Some(w) => *w,
        None => {
            let w: *mut Watch = value(size_of::<Watch>()).cast();
            w.write(Watch { target: n, holders: 0, keeps });
            if keeps {
                retain(v);
            } else {
                (*n).watched = true;
                WATCHES.get().insert(n, w);
            }
            w
        }
    };
    (*watch).holders += 1;
    make(Value::Weak(watch))
}

/// The value, with a new reference, or `nil`.
pub unsafe fn get(w: *mut Watch) -> Any {
    let n = (*w).target;
    if n.is_null() { NIL } else { retain(n as Any) }
}

/// The value without a new reference, only to compare it: `nil` if it was freed.
pub unsafe fn target(w: *mut Watch) -> Any {
    let n = (*w).target;
    if n.is_null() { NIL } else { n as Any }
}

pub unsafe fn same(a: *mut Watch, b: *mut Watch) -> bool {
    a == b || (!(*a).target.is_null() && (*a).target == (*b).target)
}

/// The node is being freed: from now on they give `nil`.
pub unsafe fn freed(n: *mut Node) {
    if let Some(w) = WATCHES.get().remove(&n) {
        (*w).target = null_mut();
    }
}

/// A weak reference ended.
pub unsafe fn end(w: *mut Watch) {
    (*w).holders -= 1;
    if (*w).holders > 0 {
        return;
    }
    let (n, keeps) = ((*w).target, (*w).keeps);
    drop_value(w);
    if n.is_null() {
        return;
    }
    if keeps {
        fogu_any_release(n as Any);
    } else {
        WATCHES.get().remove(&n);
        (*n).watched = false;
    }
}

/// A global `const` has this weak reference: from now on it keeps the value, which has to be frozen too.
pub unsafe fn keep(w: *mut Watch) -> Option<Any> {
    let n = (*w).target;
    if n.is_null() {
        return None;
    }
    if !(*w).keeps {
        (*w).keeps = true;
        WATCHES.get().remove(&n);
        (*n).watched = false;
        retain(n as Any);
    }
    Some(n as Any)
}
