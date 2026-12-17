//! Windows: each task is a fiber, and the system puts the guard at the end of its stack.

use super::{OVERFLOW, STACK_BYTES};
use crate::runtime::output::die;
use crate::runtime::task::{self, Task};
use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};

type Fiber = *mut c_void;

#[repr(C)]
struct ExceptionRecord {
    code: u32, // and more, which is not used
}
#[repr(C)]
struct ExceptionPointers {
    record: *const ExceptionRecord,
    context: *const c_void,
}

extern "system" {
    fn CreateFiberEx(commit: usize, reserve: usize, flags: u32, start: unsafe extern "system" fn(*mut c_void), parameter: *const c_void) -> Fiber;
    fn ConvertThreadToFiberEx(parameter: *const c_void, flags: u32) -> Fiber;
    fn ConvertFiberToThread() -> i32;
    fn GetCurrentThread() -> *mut c_void;
    fn SetThreadAffinityMask(thread: *mut c_void, mask: usize) -> usize;
    fn DeleteFiber(fiber: Fiber);
    fn SwitchToFiber(fiber: Fiber);
    fn SetThreadStackGuarantee(bytes: *mut u32) -> i32;
    fn AddVectoredExceptionHandler(first: u32, handler: unsafe extern "system" fn(*const ExceptionPointers) -> i32) -> *mut c_void;
    fn GetStdHandle(which: u32) -> *mut c_void;
    fn WriteFile(file: *mut c_void, data: *const u8, size: u32, written: *mut u32, overlapped: *mut c_void) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
    fn TerminateProcess(process: *mut c_void, code: u32) -> i32;
    fn GetConsoleOutputCP() -> u32;
    fn SetConsoleOutputCP(page: u32) -> i32;
}
extern "C" {
    fn _setmode(file: c_int, mode: c_int) -> c_int;
}

const FLOAT_SWITCH: u32 = 1;

pub struct Stack {
    fiber: Fiber,
}

impl Stack {
    pub const NONE: Stack = Stack { fiber: null_mut() };

    pub unsafe fn new() -> Option<Stack> {
        let fiber = CreateFiberEx(16 * 1024, STACK_BYTES + 64 * 1024, FLOAT_SWITCH, start, null());
        (!fiber.is_null()).then_some(Stack { fiber })
    }

    /// A fiber starts only once.
    pub unsafe fn reuse(&mut self) -> bool {
        false
    }

    pub unsafe fn free(&mut self) {
        DeleteFiber(self.fiber);
    }
}

unsafe extern "system" fn start(_: *mut c_void) {
    let mut reserve = 16 * 1024; // so that the handler can run after an overflow
    SetThreadStackGuarantee(&mut reserve);
    task::body()
}

pub unsafe fn switch(_from: *mut Stack, to: *const Stack) {
    SwitchToFiber((*to).fiber);
}

unsafe extern "system" fn fault(info: *const ExceptionPointers) -> i32 {
    const STACK_OVERFLOW: u32 = 0xC000_00FD;
    const STDERR: u32 = -12i32 as u32;
    if (*(*info).record).code == STACK_OVERFLOW && !task::in_main() {
        let mut written = 0;
        WriteFile(GetStdHandle(STDERR), OVERFLOW.as_ptr(), OVERFLOW.len() as u32, &mut written, null_mut());
        TerminateProcess(GetCurrentProcess(), 1);
    }
    0 // the next handler
}

pub unsafe fn watch_stacks(main: *mut Task) {
    (*main).stack.fiber = ConvertThreadToFiberEx(null(), FLOAT_SWITCH);
    if (*main).stack.fiber.is_null() {
        die("could not start the tasks");
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        AddVectoredExceptionHandler(1, fault);
    });
}

/// The thread ends, after `watch_stacks`.
pub unsafe fn unwatch_stacks() {
    ConvertFiberToThread();
}

/// This thread runs only on that processor; `false` if the system refuses.
pub fn pin(processor: usize) -> bool {
    processor < usize::BITS as usize && unsafe { SetThreadAffinityMask(GetCurrentThread(), 1 << processor) } != 0
}

// ---- the output is the same on every system: "\n" alone, and UTF-8 also in the console ----

const UTF8: u32 = 65001;
static mut CONSOLE_BEFORE: u32 = 0;

extern "C" fn restore_console() {
    unsafe { SetConsoleOutputCP(CONSOLE_BEFORE) };
}

extern "C" fn prepare_output() {
    const BINARY: c_int = 0x8000;
    unsafe {
        _setmode(1, BINARY);
        _setmode(2, BINARY);
        CONSOLE_BEFORE = GetConsoleOutputCP();
        if CONSOLE_BEFORE != 0 && CONSOLE_BEFORE != UTF8 && SetConsoleOutputCP(UTF8) != 0 {
            libc::atexit(restore_console);
        }
    }
}

/// The C library calls what is in this section before `main`.
#[used]
#[link_section = ".CRT$XCU"]
static PREPARE: extern "C" fn() = prepare_output;

/// `WSAPoll` only waits for sockets: while other cores run, the wait is cut into short ones.
pub struct Bell;

impl Bell {
    pub fn new() -> Option<Bell> {
        Some(Bell)
    }
    pub fn handle(&self) -> Option<i64> {
        None
    }
    pub fn ring(&self) {}
    pub fn quiet(&self) {}
}
