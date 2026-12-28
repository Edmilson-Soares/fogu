//! What the compiler calls by itself. All values that cross the boundary are `i64`, `f64` or a pointer.

pub mod any;
pub mod bytes;
pub mod channel;
pub mod handle;
pub mod list;
pub mod map;
pub mod memory;
pub mod number;
pub mod output;
pub mod small;
pub mod sync;
pub mod system;
pub mod task;
pub mod text;
pub mod worker;
