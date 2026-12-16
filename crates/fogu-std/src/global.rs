//! State of a module. `Global` is for what only the tasks of the first core use: the compiler keeps there
//! every task that reaches a native function of those modules (`src/frontend/cores.rs`). What the others
//! may also call has its state in `per_thread!`, one for each core.

use std::cell::UnsafeCell;

pub struct Global<T>(UnsafeCell<T>);

// Safety: only the thread of the first core uses it.
unsafe impl<T> Sync for Global<T> {}

impl<T> Global<T> {
    pub const fn new(value: T) -> Global<T> {
        Global(UnsafeCell::new(value))
    }

    /// Safety: no other reference from here is in use.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn get(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }
}

pub struct PerThread<T: 'static>(pub &'static std::thread::LocalKey<Global<T>>);

impl<T> PerThread<T> {
    /// Safety: no other reference from here is in use.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn get(&self) -> &mut T {
        self.0.with(|value| unsafe { &mut *value.0.get() })
    }
}

/// `per_thread! { static NAME: Type = value; }`: used as a `Global`.
#[macro_export]
macro_rules! per_thread {
    ($($(#[$meta:meta])* static $name:ident: $type:ty = $value:expr;)*) => {$(
        $(#[$meta])*
        static $name: $crate::global::PerThread<$type> = {
            thread_local! { static VALUE: $crate::global::Global<$type> = const { $crate::global::Global::new($value) } }
            $crate::global::PerThread(&VALUE)
        };
    )*};
}
