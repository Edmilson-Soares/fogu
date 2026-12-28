//! Text that a module gives to the program, which copies it before the next call: no one has to free it.

use crate::runtime::output::out_of_memory;
use crate::runtime::text::Str;

pub struct Buffer(pub Vec<u8>);

impl Buffer {
    pub const fn new() -> Buffer {
        Buffer(Vec::new())
    }

    pub fn from_text(text: &str) -> Buffer {
        Buffer(text.into())
    }

    pub fn set(&mut self, text: impl AsRef<[u8]>) {
        self.0.clear();
        self.add(text);
    }

    /// Empty, with room for `size` bytes and the zero of `pointer`. A size from the program, which may be
    /// any, ends it with "out of memory" when there is not so much: Rust would abort the process.
    pub fn room(&mut self, size: Option<usize>) -> &mut Vec<u8> {
        self.0.clear();
        if size.and_then(|n| n.checked_add(1)).is_none_or(|n| self.0.try_reserve(n).is_err()) {
            out_of_memory();
        }
        &mut self.0
    }

    pub fn add(&mut self, text: impl AsRef<[u8]>) {
        self.0.extend_from_slice(text.as_ref());
    }

    /// With the zero that ends the text in the program.
    pub fn pointer(&mut self) -> Str {
        self.0.push(0);
        self.0.pop();
        self.0.as_ptr().cast()
    }
}

impl Default for Buffer {
    fn default() -> Buffer {
        Buffer::new()
    }
}
