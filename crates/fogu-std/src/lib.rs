//! The runtime of Fogu and the native side of its standard library. The compiler calls the functions of
//! `runtime`, and each module of `std/*.fg` declares with `extern fn` those that it needs: they are
//! here by area, with the C calling convention.
//!
//! The crate is used twice: linked into the compiler, for `fogu jit`, and as a static library that the
//! compiler carries for each target (`scripts/std.sh`), which `fogu build` links into the programs.
//!
//! Each core has its own state (`runtime::task`); only channels and what starts tasks have locks. The
//! modules that keep the sockets, files and processes of the program run on the first core.
// the only callers are the compiler and the modules, which know the rules of each function
#![allow(clippy::missing_safety_doc, clippy::not_unsafe_ptr_arg_deref)]

pub mod base;
pub mod buffer;
pub mod global;
#[cfg(not(target_family = "wasm"))]
pub mod network;
pub mod runtime;
pub mod security;
pub mod system;
