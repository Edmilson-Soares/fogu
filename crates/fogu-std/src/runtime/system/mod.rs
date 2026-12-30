//! What the runtime needs from each system: the stacks of the tasks, and going from one to another.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
#[cfg(target_family = "wasm")]
mod wasm;
#[cfg(target_family = "wasm")]
pub use wasm::*;

/// What a task can use.
#[cfg(not(target_family = "wasm"))]
const STACK_BYTES: usize = 512 * 1024;
#[cfg(not(target_family = "wasm"))]
const OVERFLOW: &[u8] = b"error: stack overflow in a task\n";
#[cfg(not(target_family = "wasm"))]
const MAIN_OVERFLOW: &[u8] = b"error: stack overflow\n";
