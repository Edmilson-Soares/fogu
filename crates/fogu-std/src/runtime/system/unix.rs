//! Linux and macOS: each stack has a guard below, which catches the overflow.

use super::{MAIN_OVERFLOW, OVERFLOW, STACK_BYTES};
use crate::runtime::task::{self, Task};
use std::arch::naked_asm;
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const GUARD_BYTES: usize = 64 * 1024;
const ALL_BYTES: usize = STACK_BYTES + GUARD_BYTES;

pub struct Stack {
    /// While another task runs: what `switch_stack` keeps is there.
    pointer: *mut u64,
    base: *mut u8,
    #[cfg(fogu_tsan)]
    fiber: *mut c_void,
}

// The race detector follows each stack by itself, and has to be told of every switch (scripts/tsan.sh).
#[cfg(fogu_tsan)]
extern "C" {
    fn __tsan_get_current_fiber() -> *mut c_void;
    fn __tsan_create_fiber(flags: u32) -> *mut c_void;
    fn __tsan_destroy_fiber(fiber: *mut c_void);
    /// With 0, what the thread did before the switch is before what it does after: it is the same thread.
    fn __tsan_switch_to_fiber(fiber: *mut c_void, flags: u32);
}

impl Stack {
    pub const NONE: Stack = Stack {
        pointer: null_mut(),
        base: null_mut(),
        #[cfg(fogu_tsan)]
        fiber: null_mut(),
    };

    pub unsafe fn new() -> Option<Stack> {
        let (access, kind) = (libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON);
        let base = libc::mmap(null_mut(), ALL_BYTES, access, kind, -1, 0);
        // without the guard an overflow would corrupt memory: the task does not start
        if base == libc::MAP_FAILED || libc::mprotect(base, GUARD_BYTES, libc::PROT_NONE) != 0 {
            return None;
        }
        let base: *mut u8 = base.cast();
        Some(Stack {
            pointer: first(base.add(ALL_BYTES).cast()),
            base,
            #[cfg(fogu_tsan)]
            fiber: __tsan_create_fiber(0),
        })
    }

    /// For another task; `false` if it cannot be used again.
    pub unsafe fn reuse(&mut self) -> bool {
        self.pointer = first(self.base.add(ALL_BYTES).cast());
        #[cfg(fogu_tsan)]
        {
            __tsan_destroy_fiber(self.fiber);
            self.fiber = __tsan_create_fiber(0);
        }
        true
    }

    pub unsafe fn free(&mut self) {
        #[cfg(fogu_tsan)]
        __tsan_destroy_fiber(self.fiber);
        libc::munmap(self.base.cast(), ALL_BYTES);
    }
}

pub unsafe fn switch(from: *mut Stack, to: *const Stack) {
    let (kept, next) = (&raw mut (*from).pointer, (*to).pointer);
    #[cfg(fogu_tsan)]
    {
        // the main task of a core has the stack of its thread
        if (*from).fiber.is_null() {
            (*from).fiber = __tsan_get_current_fiber();
        }
        __tsan_switch_to_fiber((*to).fiber, 0);
    }
    switch_stack(kept, next);
}

/// Keeps in the stack of this task the registers that a function cannot change, and takes those of the other.
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "C" fn switch_stack(from: *mut *mut u64, to: *mut u64) {
    naked_asm!(
        "push rbp", "push rbx", "push r12", "push r13", "push r14", "push r15",
        "sub rsp, 8", "stmxcsr [rsp]", "fnstcw [rsp + 4]",
        "mov [rdi], rsp", "mov rsp, rsi",
        "ldmxcsr [rsp]", "fldcw [rsp + 4]", "add rsp, 8",
        "pop r15", "pop r14", "pop r13", "pop r12", "pop rbx", "pop rbp", "ret",
    )
}

/// The control of floating point, six registers, where to return, and what a call would have left.
#[cfg(target_arch = "x86_64")]
unsafe fn first(top: *mut u64) -> *mut u64 {
    let at = top.sub(9);
    at.write_bytes(0, 9);
    std::arch::asm!("stmxcsr [{0}]", "fnstcw [{0} + 4]", in(reg) at);
    *at.add(7) = task::body as *const () as u64;
    at
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn switch_stack(from: *mut *mut u64, to: *mut u64) {
    naked_asm!(
        "sub sp, sp, #160",
        "stp x19, x20, [sp, #0]", "stp x21, x22, [sp, #16]", "stp x23, x24, [sp, #32]", "stp x25, x26, [sp, #48]",
        "stp x27, x28, [sp, #64]", "stp x29, x30, [sp, #80]",
        "stp d8, d9, [sp, #96]", "stp d10, d11, [sp, #112]", "stp d12, d13, [sp, #128]", "stp d14, d15, [sp, #144]",
        "mov x9, sp", "str x9, [x0]", "mov sp, x1",
        "ldp x19, x20, [sp, #0]", "ldp x21, x22, [sp, #16]", "ldp x23, x24, [sp, #32]", "ldp x25, x26, [sp, #48]",
        "ldp x27, x28, [sp, #64]", "ldp x29, x30, [sp, #80]",
        "ldp d8, d9, [sp, #96]", "ldp d10, d11, [sp, #112]", "ldp d12, d13, [sp, #128]", "ldp d14, d15, [sp, #144]",
        "add sp, sp, #160", "ret",
    )
}

#[cfg(target_arch = "aarch64")]
unsafe fn first(top: *mut u64) -> *mut u64 {
    let at = top.sub(20);
    at.write_bytes(0, 20);
    *at.add(11) = task::body as *const () as u64;
    at
}

/// 32 bits, as a Raspberry Pi. Sixteen words of floating point, one that only keeps the alignment to 8 bytes,
/// eight registers, and where to go on.
#[cfg(target_arch = "arm")]
#[unsafe(naked)]
unsafe extern "C" fn switch_stack(from: *mut *mut u64, to: *mut u64) {
    naked_asm!(
        "push {{r4-r11, lr}}", "sub sp, sp, #4", "vpush {{d8-d15}}",
        "str sp, [r0]", "mov sp, r1",
        "vpop {{d8-d15}}", "add sp, sp, #4", "pop {{r4-r11, pc}}",
    )
}

#[cfg(target_arch = "arm")]
unsafe fn first(top: *mut u64) -> *mut u64 {
    let at = top.sub(13);
    at.write_bytes(0, 13);
    *at.cast::<u32>().add(25) = task::body as *const () as u32;
    at
}

/// Ends the program with this error, without the C library, which may have ended before.
pub fn last_words(text: &[u8]) -> ! {
    unsafe {
        libc::write(2, text.as_ptr().cast(), text.len());
        libc::_exit(1)
    }
}

unsafe extern "C" fn fault(signal: c_int, info: *mut libc::siginfo_t, _context: *mut c_void) {
    let at = (*info).si_addr() as usize;
    let mut t = task::all();
    while !t.is_null() {
        let guard = (*t).stack.base as usize;
        if (guard..guard + GUARD_BYTES).contains(&at) {
            // `fogu test`: whose task it was, first
            if !crate::base::test::dying_by_signal((*t).owner, b"stack overflow in a task") {
                libc::write(2, OVERFLOW.as_ptr().cast(), OVERFLOW.len());
            }
            libc::_exit(1);
        }
        t = (*t).later;
    }
    // the main stack, under `fogu test` (`watch_main_stack`)
    let (low, high) = (MAIN_LOW.load(Relaxed), MAIN_HIGH.load(Relaxed));
    if low != 0 && at < high && at + 1024 * 1024 >= low && at <= low + GUARD_BYTES {
        libc::write(2, MAIN_OVERFLOW.as_ptr().cast(), MAIN_OVERFLOW.len());
        // what was printed before. If the stack ended in the middle of a write, this may never end: the alarm does it
        libc::signal(libc::SIGALRM, libc::SIG_DFL);
        libc::alarm(2);
        libc::fflush(null_mut());
        libc::_exit(1);
    }
    // another fault: it happens again, and ends the program as before
    crate::base::test::dying_by_signal(crate::base::test::owner_now(), b"");
    libc::signal(signal, libc::SIG_DFL);
}

static MAIN_LOW: AtomicUsize = AtomicUsize::new(0);
static MAIN_HIGH: AtomicUsize = AtomicUsize::new(0);

/// For `fogu test`: an overflow of the main stack says so, as in a task, also in a copy of a process made
/// with `fork`, where the handler of Rust no longer knows the main stack (it was shown as SIGILL). Its
/// bottom is the limit of the system below where it is now.
pub unsafe fn watch_main_stack() {
    let mut limit: libc::rlimit = std::mem::zeroed();
    if libc::getrlimit(libc::RLIMIT_STACK, &mut limit) != 0 || limit.rlim_cur == libc::RLIM_INFINITY {
        return;
    }
    let marker = 0u8;
    let top = &raw const marker as usize;
    MAIN_HIGH.store(top + 1024 * 1024, Relaxed);
    MAIN_LOW.store(top.saturating_sub(limit.rlim_cur as usize), Relaxed);
    watch_stacks(null_mut());
}

/// Does this process have a function with that name? For the compiler, that runs the program in its own.
pub fn is_loaded(name: &std::ffi::CStr) -> bool {
    !unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) }.is_null()
}

/// For a program that may overflow its stack: it says so, and the code is that of the other errors.
#[no_mangle]
pub unsafe extern "C" fn fogu_stack_watch() {
    if MAIN_LOW.load(Relaxed) == 0 {
        watch_main_stack();
    }
}

/// The signal runs on a stack of its own, one for each thread: the one of the task has no room.
pub unsafe fn watch_stacks(_main: *mut Task) {
    const SIZE: usize = 64 * 1024;
    let mut other: libc::stack_t = std::mem::zeroed();
    other.ss_sp = Box::leak(vec![0u8; SIZE].into_boxed_slice()).as_mut_ptr().cast();
    other.ss_size = SIZE;
    libc::sigaltstack(&other, null_mut());
    let mut action: libc::sigaction = std::mem::zeroed();
    action.sa_sigaction = fault as *const () as usize;
    action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
    libc::sigemptyset(&mut action.sa_mask);
    libc::sigaction(libc::SIGSEGV, &action, null_mut());
    libc::sigaction(libc::SIGBUS, &action, null_mut());
}

/// Wakes a thread that is waiting for the system in `poll`.
pub struct Bell {
    read: c_int,
    write: c_int,
}

impl Bell {
    pub fn new() -> Option<Bell> {
        let mut ends = [0; 2];
        unsafe {
            if libc::pipe(ends.as_mut_ptr()) != 0 {
                return None;
            }
            for end in ends {
                libc::fcntl(end, libc::F_SETFL, libc::O_NONBLOCK);
                libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
        Some(Bell { read: ends[0], write: ends[1] })
    }

    /// What `poll` can wait for.
    pub fn handle(&self) -> Option<i64> {
        Some(self.read.into())
    }

    pub fn ring(&self) {
        unsafe { libc::write(self.write, [1u8].as_ptr().cast(), 1) };
    }

    pub fn quiet(&self) {
        let mut bytes = [0u8; 64];
        while unsafe { libc::read(self.read, bytes.as_mut_ptr().cast(), bytes.len()) } > 0 {}
    }
}
