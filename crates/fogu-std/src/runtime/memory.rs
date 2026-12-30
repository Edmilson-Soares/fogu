//! The blocks of memory of a program. A value may be freed by another core than the one that made it, so
//! each core counts its own and only the sum means something. What the tasks discarded at the end of the
//! program still held goes with the process.

use super::output::{die, out_of_memory, Stream};
use super::small::{self, Heap};
use super::{task, text};
use crate::per_thread;
use std::ptr::write_bytes;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Does the program have the collector of cycles, which asks how much memory is held?
static COUNTING: AtomicBool = AtomicBool::new(false);

/// To ask malloc for the size of each block costs more than what the program does with a small one: only a
/// program with the collector does it, and none on Apple systems, where malloc keeps the count.
#[inline(always)]
fn counting() -> bool {
    cfg!(not(target_vendor = "apple")) && COUNTING.load(Relaxed)
}

/// Before the first value of the program.
pub fn count_held_bytes() {
    COUNTING.store(true, Relaxed);
}

/// Memory that is not a value of the program: it is not counted as one, but its bytes are, for the
/// collector of cycles (`made`): text, bytes and the items of lists that garbage holds count too.
pub unsafe fn raw(size: usize) -> *mut u8 {
    raw_on(task::core(), size)
}

#[inline(always)]
unsafe fn raw_on(c: *mut task::Core, size: usize) -> *mut u8 {
    let size = size.max(1);
    let p: *mut u8 = if size <= small::LARGEST && (*c).small { Heap::take(&raw mut (*c).heap, size) } else { libc::malloc(size).cast() };
    if p.is_null() {
        out_of_memory();
    }
    (*c).made += size;
    if counting() {
        count_held(usable(p) as isize);
    }
    p
}

/// The bytes that the program holds, on all cores (what one core made may be freed by another, so only the
/// whole tells what stays). On Apple systems malloc keeps the count itself, for all threads, and nothing is
/// counted block by block (`malloc_size` looks the block up: about a tenth of the time of a program that makes
/// and frees millions of small values). Elsewhere each core counts the usable size of what it makes and frees.
pub unsafe fn held() -> isize {
    #[cfg(target_vendor = "apple")]
    {
        #[repr(C)]
        struct Statistics {
            blocks_in_use: libc::c_uint,
            size_in_use: libc::size_t,
            max_size_in_use: libc::size_t,
            size_allocated: libc::size_t,
        }
        extern "C" {
            fn malloc_zone_statistics(zone: *mut libc::c_void, stats: *mut Statistics);
        }
        let mut s = Statistics { blocks_in_use: 0, size_in_use: 0, max_size_in_use: 0, size_allocated: 0 };
        malloc_zone_statistics(std::ptr::null_mut(), &mut s);
        s.size_in_use as isize + task::held_small()
    }
    #[cfg(not(target_vendor = "apple"))]
    task::held()
}

/// Malloc gave `bytes` here (or took them back, below 0), where malloc does not count them itself.
#[inline(always)]
unsafe fn count_held(bytes: isize) {
    #[cfg(not(target_vendor = "apple"))]
    task::count_held(bytes);
    #[cfg(target_vendor = "apple")]
    let _ = bytes;
}

/// The bytes that malloc gave for `p`, so that what is freed counts as much as what was made; 0 where the
/// system does not say, or where `held` does not need it.
#[inline(always)]
unsafe fn usable(p: *mut u8) -> usize {
    if p.is_null() {
        return 0;
    }
    #[cfg(target_vendor = "apple")]
    return 0;
    #[cfg(not(target_vendor = "apple"))]
    if small::is_small(p) {
        return small::size(p);
    }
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

/// A number of the program as a size. With 32 bits, one that no memory has is a size that is refused, and not its rest.
pub fn size(n: i64) -> usize {
    if size_of::<usize>() < 8 && n > isize::MAX as i64 { usize::MAX } else { n as usize }
}

pub unsafe fn raw_resize<T>(p: *mut T, count: usize) -> *mut T {
    let Some(size) = count.checked_mul(size_of::<T>()).filter(|n| *n < isize::MAX as usize) else { out_of_memory() };
    if small::is_small(p.cast()) {
        let new = raw(size);
        new.copy_from_nonoverlapping(p.cast(), size.min(small::size(p.cast())));
        raw_free(p);
        return new.cast();
    }
    if p.is_null() {
        return raw(size).cast();
    }
    let before = if counting() { usable(p.cast()) } else { 0 };
    let moved: *mut T = libc::realloc(p.cast(), size.max(1)).cast();
    if moved.is_null() {
        out_of_memory();
    }
    (*task::core()).made += size;
    if counting() {
        count_held(usable(moved.cast()) as isize - before as isize);
    }
    moved
}

pub unsafe fn raw_free<T>(p: *mut T) {
    raw_free_on(task::core(), p.cast());
}

#[inline(always)]
unsafe fn raw_free_on(c: *mut task::Core, p: *mut u8) {
    if counting() {
        count_held(-(usable(p) as isize));
    }
    if small::is_small(p) {
        Heap::give(&raw mut (*c).heap, p);
    } else {
        libc::free(p.cast());
    }
}

/// A value of the program, which `drop_value` frees.
pub unsafe fn value(size: usize) -> *mut u8 {
    let c = task::core();
    (*c).live += 1;
    raw_on(c, size)
}

pub unsafe fn drop_value<T>(p: *mut T) {
    if !p.is_null() {
        let c = task::core();
        (*c).live -= 1;
        raw_free_on(c, p.cast());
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
    super::worker::finish();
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
    super::output::finish_output();
    if end.running {
        // a task is still computing: nothing of the program can be freed under it
        libc::_exit(0);
    }
}
