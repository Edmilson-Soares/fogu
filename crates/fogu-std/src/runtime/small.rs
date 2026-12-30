//! Small blocks of memory, of up to `LARGEST` bytes: most values of a program are, and `malloc` was two thirds of the
//! time of one that makes many texts.
//!
//! Each core has a `Heap`, and in it pages with blocks of one size. Only its core touches a heap, without locks. A
//! block that another core frees goes to `returned`, which its own core empties when a page has no more room.
//!
//! `malloc` gives addresses that are multiples of 16. Those of here are 8 more than one: that tells which is which.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, AtomicPtr, Ordering::*};
use std::sync::OnceLock;

const PAGE: usize = 64 * 1024;
const STEP: usize = 16;
pub const LARGEST: usize = 256;
/// Empty pages that a heap keeps for later.
const SPARE: usize = 32;
/// How many are asked for at once.
#[cfg(not(target_family = "wasm"))]
const TOGETHER: usize = 16;
const FIRST: usize = size_of::<Page>().next_multiple_of(STEP) + STEP / 2;

struct Block {
    next: *mut Block,
}

/// At the start of its memory, which starts at a multiple of `PAGE`.
struct Page {
    heap: *mut Heap,
    before: *mut Page,
    after: *mut Page,
    free: *mut Block,
    /// Where the part begins that was never used.
    fresh: usize,
    size: usize,
    used: usize,
    /// Is it among those that may have room?
    listed: bool,
}

pub struct Heap {
    pages: [*mut Page; LARGEST / STEP],
    returned: AtomicPtr<Block>,
    spare: *mut Page,
    spares: usize,
    /// Bytes of its blocks, where `malloc` says how much it gave itself. Only its core writes it.
    used: AtomicIsize,
}

/// `FOGU_MALLOC=system`: every block comes from `malloc`, for the tools that look at each one.
pub fn wanted() -> bool {
    static WANTED: OnceLock<bool> = OnceLock::new();
    cfg!(target_pointer_width = "64") && *WANTED.get_or_init(|| std::env::var_os("FOGU_MALLOC").is_none_or(|v| v != "system"))
}

#[inline(always)]
pub fn is_small(p: *mut u8) -> bool {
    cfg!(target_pointer_width = "64") && p as usize % STEP == STEP / 2
}

/// Memory straight from the system, which goes back to it page by page.
#[cfg(unix)]
mod system {
    use super::*;

    /// The first of some pages that are together, and how many; null if there is no memory.
    pub unsafe fn pages() -> (*mut u8, usize) {
        let ask = |size| {
            let how = libc::MAP_PRIVATE | libc::MAP_ANON;
            let p = libc::mmap(null_mut(), size, libc::PROT_READ | libc::PROT_WRITE, how, -1, 0);
            if p == libc::MAP_FAILED { null_mut() } else { p.cast::<u8>() }
        };
        for n in [TOGETHER, 1] {
            // one more, to start at a multiple of `PAGE`
            let start = ask((n + 1) * PAGE);
            if start.is_null() {
                continue;
            }
            let before = start.align_offset(PAGE);
            if before > 0 {
                libc::munmap(start.cast(), before);
            }
            libc::munmap(start.add(before + n * PAGE).cast(), PAGE - before);
            return (start.add(before), n);
        }
        (null_mut(), 0)
    }

    pub unsafe fn free(page: *mut u8) {
        libc::munmap(page.cast(), PAGE);
    }
}

/// `VirtualAlloc` always starts at a multiple of 64 KB, and gives back only what was asked for together.
#[cfg(windows)]
mod system {
    use super::*;
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(at: *mut c_void, size: usize, kind: u32, protection: u32) -> *mut c_void;
        fn VirtualFree(at: *mut c_void, size: usize, kind: u32) -> i32;
    }

    pub unsafe fn pages() -> (*mut u8, usize) {
        const RESERVE_AND_COMMIT: u32 = 0x3000;
        const READ_AND_WRITE: u32 = 4;
        (VirtualAlloc(null_mut(), PAGE, RESERVE_AND_COMMIT, READ_AND_WRITE).cast(), 1)
    }

    pub unsafe fn free(page: *mut u8) {
        const RELEASE: u32 = 0x8000;
        VirtualFree(page.cast(), 0, RELEASE);
    }
}

/// With 32 bits there are no small blocks (`wanted`), and WebAssembly cannot give memory back.
#[cfg(target_family = "wasm")]
mod system {
    pub unsafe fn pages() -> (*mut u8, usize) {
        (super::null_mut(), 0)
    }

    pub unsafe fn free(_page: *mut u8) {}
}

/// The bytes of a small block.
#[inline(always)]
pub unsafe fn size(p: *mut u8) -> usize {
    (*page(p)).size
}

#[inline(always)]
fn page(p: *mut u8) -> *mut Page {
    p.map_addr(|a| a & !(PAGE - 1)).cast()
}

impl Heap {
    pub const fn new() -> Heap {
        Heap { pages: [null_mut(); LARGEST / STEP], returned: AtomicPtr::new(null_mut()), spare: null_mut(), spares: 0, used: AtomicIsize::new(0) }
    }

    /// Another core may read it: together with the blocks that wait in `returned`, it is not exact.
    #[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
    pub fn used(&self) -> isize {
        self.used.load(Relaxed)
    }

    #[inline(always)]
    fn count(&self, bytes: isize) {
        if cfg!(target_vendor = "apple") {
            self.used.store(self.used.load(Relaxed) + bytes, Relaxed);
        }
    }

    /// A block of `size` bytes, from 1 to `LARGEST`, or null if there is no more memory.
    #[inline(always)]
    pub unsafe fn take(this: *mut Heap, size: usize) -> *mut u8 {
        let kind = (size - 1) / STEP;
        let page = (*this).pages[kind];
        if !page.is_null() {
            let block = (*page).free;
            if !block.is_null() {
                (*page).free = (*block).next;
                (*page).used += 1;
                (*this).count((*page).size as isize);
                return block.cast();
            }
        }
        Heap::take_new(this, kind)
    }

    #[inline(never)]
    unsafe fn take_new(this: *mut Heap, kind: usize) -> *mut u8 {
        let mut emptied = false;
        loop {
            let page = (*this).pages[kind];
            if page.is_null() {
                if !emptied {
                    emptied = true;
                    Heap::receive(this);
                    continue;
                }
                let page = Heap::new_page(this, (kind + 1) * STEP);
                if page.is_null() {
                    return null_mut();
                }
                Heap::list(this, page);
                continue;
            }
            let size = (*page).size;
            let block = if !(*page).free.is_null() {
                let block = (*page).free;
                (*page).free = (*block).next;
                block.cast()
            } else if (*page).fresh + size <= PAGE {
                let block = page.cast::<u8>().add((*page).fresh);
                (*page).fresh += size;
                block
            } else {
                Heap::unlist(this, page);
                continue;
            };
            (*page).used += 1;
            (*this).count(size as isize);
            return block;
        }
    }

    /// Frees a small block, of this heap or of another.
    #[inline(always)]
    pub unsafe fn give(this: *mut Heap, p: *mut u8) {
        let page = page(p);
        let block: *mut Block = p.cast();
        let owner = (*page).heap;
        if owner != this {
            let returned = &(*owner).returned;
            let mut first = returned.load(Relaxed);
            loop {
                (*block).next = first;
                match returned.compare_exchange_weak(first, block, Release, Relaxed) {
                    Ok(_) => return,
                    Err(now) => first = now,
                }
            }
        }
        (*block).next = (*page).free;
        (*page).free = block;
        (*page).used -= 1;
        (*this).count(-((*page).size as isize));
        if (*page).used == 0 || !(*page).listed {
            Heap::changed(this, page);
        }
    }

    #[inline(never)]
    unsafe fn changed(this: *mut Heap, page: *mut Page) {
        if !(*page).listed {
            Heap::list(this, page);
        }
        // the only one of its size stays: a program that makes and frees one value would ask for it each time
        if (*page).used > 0 || (*page).before.is_null() && (*page).after.is_null() {
            return;
        }
        Heap::unlist(this, page);
        if (*this).spares < SPARE {
            (*this).spares += 1;
            (*page).after = (*this).spare;
            (*this).spare = page;
        } else {
            system::free(page.cast());
        }
    }

    /// What other cores freed.
    unsafe fn receive(this: *mut Heap) {
        let mut block = (*this).returned.swap(null_mut(), Acquire);
        while !block.is_null() {
            let next = (*block).next;
            Heap::give(this, block.cast());
            block = next;
        }
    }

    unsafe fn new_page(this: *mut Heap, size: usize) -> *mut Page {
        if (*this).spare.is_null() {
            let (start, n) = system::pages();
            // the first one goes first
            for i in (0..n).rev() {
                let page: *mut Page = start.add(i * PAGE).cast();
                (&raw mut (*page).after).write((*this).spare);
                (*this).spare = page;
            }
            (*this).spares += n;
        }
        let page = (*this).spare;
        if page.is_null() {
            return page;
        }
        (*this).spare = (*page).after;
        (*this).spares -= 1;
        page.write(Page { heap: this, before: null_mut(), after: null_mut(), free: null_mut(), fresh: FIRST, size, used: 0, listed: false });
        page
    }

    unsafe fn list(this: *mut Heap, page: *mut Page) {
        let first = &mut (*this).pages[(*page).size / STEP - 1];
        (*page).before = null_mut();
        (*page).after = *first;
        if !first.is_null() {
            (**first).before = page;
        }
        *first = page;
        (*page).listed = true;
    }

    unsafe fn unlist(this: *mut Heap, page: *mut Page) {
        let (before, after) = ((*page).before, (*page).after);
        if before.is_null() {
            (*this).pages[(*page).size / STEP - 1] = after;
        } else {
            (*before).after = after;
        }
        if !after.is_null() {
            (*after).before = before;
        }
        ((*page).before, (*page).after) = (null_mut(), null_mut());
        (*page).listed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Blocks of every size, kept and freed in an order that changes: none is given twice, and each keeps its bytes.
    #[test]
    fn blocks_do_not_touch() {
        let heap = Box::into_raw(Box::new(Heap::new()));
        let mut kept: Vec<(*mut u8, usize, u8)> = Vec::new();
        let mut n = 12345u64;
        for turn in 0..400_000u32 {
            n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let random = (n >> 33) as usize;
            // it grows, and then it ends
            if turn < 200_000 && random % 5 < 3 || kept.is_empty() {
                let bytes = random / 5 % LARGEST + 1;
                unsafe {
                    let p = Heap::take(heap, bytes);
                    assert!(is_small(p) && size(p) >= bytes);
                    p.write_bytes(turn as u8, bytes);
                    kept.push((p, bytes, turn as u8));
                }
            } else {
                let (p, bytes, mark) = kept.swap_remove(random % kept.len());
                unsafe {
                    assert!(std::slice::from_raw_parts(p, bytes).iter().all(|b| *b == mark));
                    Heap::give(heap, p);
                }
            }
        }
        unsafe {
            kept.iter().for_each(|k| Heap::give(heap, k.0));
            assert!((*heap).spares <= SPARE + TOGETHER);
            // of each size one page is left at most
            for page in (*heap).pages.into_iter().filter(|p| !p.is_null()) {
                assert!((*page).used == 0 && (*page).after.is_null());
            }
            if cfg!(target_vendor = "apple") {
                assert_eq!((*heap).used(), 0);
            }
        }
    }

    /// One thread makes the blocks and another frees them, for ever: the memory does not grow.
    #[test]
    fn another_core_frees() {
        struct Sent(*mut u8);
        unsafe impl Send for Sent {}
        let (send, receive) = std::sync::mpsc::sync_channel::<Sent>(1000);
        let other = std::thread::spawn(move || {
            let own = Box::into_raw(Box::new(Heap::new()));
            for (i, Sent(p)) in receive.into_iter().enumerate() {
                unsafe {
                    assert_eq!(p.cast::<usize>().read(), i);
                    Heap::give(own, p);
                }
            }
        });
        let heap = Box::into_raw(Box::new(Heap::new()));
        let mut pages = std::collections::HashSet::new();
        for i in 0..300_000usize {
            unsafe {
                let p = Heap::take(heap, 48);
                p.cast::<usize>().write(i);
                pages.insert(page(p));
                send.send(Sent(p)).unwrap();
            }
        }
        drop(send);
        other.join().unwrap();
        assert!(pages.len() < 10, "{} pages", pages.len());
    }
}
