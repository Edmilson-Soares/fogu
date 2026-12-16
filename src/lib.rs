//! Fogu: an experimental compiler.
//!
//! Pipeline: source text -> tokens -> AST -> semantic analysis (typed AST)
//! -> Fogu IR -> LLVM IR (Inkwell) -> native code.

// links libzstd, which the LLVM libraries refer to
use zstd_sys as _;

pub mod codegen;
pub mod diag;
pub mod driver;
pub mod frontend;
pub mod ir;
pub mod types;
