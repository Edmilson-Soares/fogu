//! WebAssembly with WASI preview 1: one thread and one stack, which a program can neither look at nor change. So
//! there are no tasks; the compiler refuses a program that starts one (`src/frontend/wasm.rs`), and what is here for
//! them is never reached. The main task waits, for the time or for a channel, as on the other systems.

use crate::runtime::output::die;
use crate::runtime::task::Task;

pub struct Stack;

impl Stack {
    pub const NONE: Stack = Stack;

    pub unsafe fn new() -> Option<Stack> {
        die("WebAssembly has no tasks")
    }

    pub unsafe fn reuse(&mut self) -> bool {
        false
    }

    pub unsafe fn free(&mut self) {}
}

pub unsafe fn switch(_from: *mut Stack, _to: *const Stack) {
    die("WebAssembly has no tasks")
}

/// Ends the program with this error, without the C library, which may have ended before.
pub fn last_words(text: &[u8]) -> ! {
    unsafe {
        libc::write(2, text.as_ptr().cast(), text.len());
        libc::_exit(1)
    }
}

/// The stack is below everything else in the memory (`--stack-first`): an overflow leaves the memory, and the system
/// that runs the program ends it. The same for the stack of the calls, which is not in the memory. No code of the
/// program runs after it, so nothing is said here.
#[no_mangle]
pub extern "C" fn fogu_stack_watch() {}

pub unsafe fn watch_stacks(_main: *mut Task) {}

/// Nothing runs beside the program.
pub struct Bell;

impl Bell {
    pub fn new() -> Option<Bell> {
        None
    }

    pub fn handle(&self) -> Option<i64> {
        None
    }

    pub fn ring(&self) {}

    pub fn quiet(&self) {}
}
