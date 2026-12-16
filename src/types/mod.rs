//! Types of the Fogu language.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ty {
    I32,
    I64,
    /// `float`.
    F64,
    Bool,
    /// Pointer to NUL-terminated UTF-8 text (string literals).
    Str,
    /// Result of functions with no return value. It has no name in the language.
    Unit,
}

impl Ty {
    pub fn is_int(self) -> bool {
        matches!(self, Ty::I32 | Ty::I64)
    }

    /// Representable range (integers only).
    pub fn int_range(self) -> Option<(i128, i128)> {
        match self {
            Ty::I32 => Some((i32::MIN as i128, i32::MAX as i128)),
            Ty::I64 => Some((i64::MIN as i128, i64::MAX as i128)),
            _ => None,
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Ty::I32 => "i32",
            Ty::I64 => "i64",
            Ty::F64 => "f64",
            Ty::Bool => "bool",
            Ty::Str => "str",
            Ty::Unit => "()",
        })
    }
}
