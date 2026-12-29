//! What the runtime needs from each system: the stacks of the tasks, and going from one to another.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// What a task can use.
const STACK_BYTES: usize = 512 * 1024;
const OVERFLOW: &[u8] = b"error: stack overflow in a task\n";
const MAIN_OVERFLOW: &[u8] = b"error: stack overflow\n";
