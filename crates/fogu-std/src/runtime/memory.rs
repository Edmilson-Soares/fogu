//! The blocks of memory of a program. A value may be freed by another core than the one that made it, so
//! each core counts its own and only the sum means something. What the tasks discarded at the end of the
//! program still held goes with the process.

use super::output::{die, out_of_memory, Stream};
use super::{task, text};
use std::ptr::write_bytes;

/// Memory that is not a value of the program: it is not counted.
pub unsafe fn raw(size: usize) -> *mut u8 {
    let p: *mut u8 = libc::malloc(size.max(1)).cast();
    if p.is_null() {
        out_of_memory();
    }
    p
}

pub unsafe fn raw_zeroed(size: usize) -> *mut u8 {
    let p = raw(size);
    write_bytes(p, 0, size);
    p
}

pub unsafe fn raw_resize<T>(p: *mut T, count: usize) -> *mut T {
    let Some(size) = count.checked_mul(size_of::<T>()).filter(|n| *n < isize::MAX as usize) else { out_of_memory() };
    let moved: *mut T = libc::realloc(p.cast(), size.max(1)).cast();
    if moved.is_null() {
        out_of_memory();
    }
    moved
}

pub unsafe fn raw_free<T>(p: *mut T) {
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
