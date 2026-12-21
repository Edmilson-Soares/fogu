//! The blocks of memory of a program. A value may be freed by another core than the one that made it, so
//! each core counts its own and only the sum means something. What the tasks discarded at the end of the
//! program still held goes with the process.

use super::output::{die, out_of_memory, Stream};
use super::{task, text};
use crate::per_thread;
use std::ptr::write_bytes;

/// Memory that is not a value of the program: it is not counted as one, but its bytes are, for the
/// collector of cycles (`made`): text, bytes and the items of lists that garbage holds count too.
pub unsafe fn raw(size: usize) -> *mut u8 {
    let p: *mut u8 = libc::malloc(size.max(1)).cast();
    if p.is_null() {
        out_of_memory();
    }
    let c = task::core();
    (*c).made += size;
    (*c).held += usable(p) as isize;
    p
}

/// The bytes that malloc gave for `p`, so that what is freed counts as much as what was made; 0 where the
/// system does not say.
unsafe fn usable(p: *mut u8) -> usize {
    if p.is_null() {
        return 0;
    }
    #[cfg(target_vendor = "apple")]
    return libc::malloc_size(p.cast());
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
    return libc::malloc_usable_size(p.cast());
    #[cfg(windows)]
    return libc::_msize(p.cast());
    #[allow(unreachable_code)]
    0
}

pub unsafe fn raw_zeroed(size: usize) -> *mut u8 {
    let p = raw(size);
    write_bytes(p, 0, size);
    p
}

pub unsafe fn raw_resize<T>(p: *mut T, count: usize) -> *mut T {
    let Some(size) = count.checked_mul(size_of::<T>()).filter(|n| *n < isize::MAX as usize) else { out_of_memory() };
    let before = usable(p.cast());
    let moved: *mut T = libc::realloc(p.cast(), size.max(1)).cast();
    if moved.is_null() {
        out_of_memory();
    }
    let c = task::core();
    (*c).made += size;
    (*c).held += usable(moved.cast()) as isize - before as isize;
    moved
}

pub unsafe fn raw_free<T>(p: *mut T) {
    (*task::core()).held -= usable(p.cast()) as isize;
    libc::free(p.cast());
}

/// A value of the program, which `drop_value` frees.
pub unsafe fn value(size: usize) -> *mut u8 {
    let p = raw(size);
    (*task::core()).live += 1;
    p
}

pub unsafe fn drop_value<T>(p: *mut T) {
    if !p.is_null() {
        (*task::core()).live -= 1;
        raw_free(p);
    }
}

/// A variable whose address is used.
#[no_mangle]
pub unsafe extern "C" fn fogu_cell_new() -> i64 {
    let c: *mut i64 = value(8).cast();
    *c = 0;
    c as i64
}
#[no_mangle]
pub unsafe extern "C" fn fogu_cell_drop(c: i64) {
    drop_value(c as *mut i64);
}

/// Copy of a copyable `T?`: a cell, or 0 for nil.
#[no_mangle]
pub unsafe extern "C" fn fogu_opt_copy(c: i64) -> i64 {
    if c == 0 {
        return 0;
    }
    let r = fogu_cell_new();
    *(r as *mut i64) = *(c as *const i64);
    r
}

/// A struct: a block of `n` fields of 8 bytes.
#[no_mangle]
pub unsafe extern "C" fn fogu_struct_new(n: i64) -> i64 {
    let size = n.max(1) as usize * 8;
    let p = value(size);
    write_bytes(p, 0, size);
    p as i64
}
#[no_mangle]
pub unsafe extern "C" fn fogu_struct_drop(p: i64) {
    drop_value(p as *mut u8);
}

// What may have itself inside, as a list by `next`, is freed and copied without recursion: the stack of a
// task would end long before the memory does.

type Free = extern "C" fn(i64);
type Copy = extern "C" fn(i64) -> i64;

#[derive(Default)]
struct Pending {
    freeing: bool,
    free: Vec<(Free, i64)>,
    /// With the place of each copy.
    copy: Vec<(Copy, i64, *mut i64)>,
}
per_thread! { static PENDING: Pending = Pending { freeing: false, free: Vec::new(), copy: Vec::new() }; }

/// Frees a value with `free`; one that is inside another waits until that one ends.
#[no_mangle]
pub unsafe extern "C" fn fogu_drop_deep(free: Free, v: i64) {
    if v == 0 {
        return;
    }
    if PENDING.get().freeing {
        return PENDING.get().free.push((free, v));
    }
    PENDING.get().freeing = true;
    free(v);
    while let Some((free, v)) = PENDING.get().free.pop() {
        free(v);
    }
    PENDING.get().freeing = false;
}

/// A copy made with `copy`, and then of everything that it left for later.
#[no_mangle]
pub unsafe extern "C" fn fogu_copy_deep(copy: Copy, v: i64) -> i64 {
    let new = copy(v);
    while let Some((copy, v, to)) = PENDING.get().copy.pop() {
        *to = copy(v);
    }
    new
}

/// The copy of a value inside another: `to` does not change its place until it is made.
#[no_mangle]
pub unsafe extern "C" fn fogu_copy_later(copy: Copy, v: i64, to: i64) {
    PENDING.get().copy.push((copy, v, to as *mut i64));
}

/// `String(p)` of a `*u8` coming from C.
#[no_mangle]
pub unsafe extern "C" fn fogu_str_from_ptr(p: i64) -> text::Str {
    if p == 0 {
        die("nil pointer");
    }
    text::fogu_str_copy(p as text::Str)
}

/// Before the main program frees what the tasks can read.
#[no_mangle]
pub unsafe extern "C" fn fogu_tasks_end() {
    if task::several() && !task::stop(!libc::getenv(c"FOGU_MEMCHECK".as_ptr()).is_null()) {
        fogu_mem_report(); // which ends the process: a task is still computing
    }
}

/// The end of the main program.
#[no_mangle]
pub unsafe extern "C" fn fogu_mem_report() {
    let check = !libc::getenv(c"FOGU_MEMCHECK".as_ptr()).is_null();
    Stream::end_line();
    let end = task::discard(check);
    if check {
        let report = |line: String| {
            Stream::Out.flush();
            Stream::Error.write(line);
        };
        let mut live = end.live;
        if end.tasks > 0 {
            report(format!("fogu: reclaimed {live} values of {} discarded tasks\n", end.tasks));
            live = 0;
        }
        report(format!("fogu: {live} strings live\n"));
    }
    if end.running {
        // a task is still computing: nothing of the program can be freed under it
        Stream::Out.flush();
        libc::_exit(0);
    }
}
