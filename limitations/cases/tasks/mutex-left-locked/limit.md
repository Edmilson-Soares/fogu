# `?` leaves the mutex locked

- **Property:** `the function that locked m ended  =>  m is free`.
- **0.9.2:** false. `m.lock()`, `load()?`, `m.unlock()`: with an error the function leaves and the mutex stays locked. The compiler says nothing. The next `lock` waits for ever, and it is only called a deadlock if every other task also waits.
- **Documented:** `defer m.unlock()` is right, and the case shows it (`right.fg`). It hurts because `?` is the normal way to pass an error, and the exit is not visible.
- **Rust:** the guard frees it at the end of its scope.
- **C:** the same defect as Fôgu.
- **Solution:** a warning of the compiler, then an error: a `?` or `return` between `m.lock()` and `m.unlock()` in the same block, without a `defer`. It is a local analysis beside that of errors (`src/frontend/check.rs`). Cost: small; it does not see a `lock` in one function and an `unlock` in another. A form with a function, `m.with(fn() { ... })`, can come later.
- **Not known:** how it should treat `acquire` of a `Semaphore`, which may be given back elsewhere on purpose.
- **Review:** the property looked for `lock` in the message, and the name of the folder has it: any error satisfied it. In 0.9.x this can only be a warning, and the compiler has none about a program yet.
