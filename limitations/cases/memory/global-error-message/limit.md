# The message of an error in a top-level variable is read after it is freed

- **Property:** `let v: str = x  =>  x is alive while v is used`. For what is inside a top-level variable, where any function may replace it, `v` has to be a copy.
- **0.9.2:** false, in safe code that `check` accepts. After `retry()` puts `nil` in `status.last`, `message` is a view of freed text: it prints an empty line, or whatever is there; under Guard Malloc, a segmentation fault. The same with `err.code`, with `show(g.e.message, change())`, and with `g.e.message + str(change())`, without any variable.
- **Cause:** `view()` in `own.rs` has the case of a global (`global_root`, a temporary) for `Field`, `Index` and `KeyAt`, but not for `ErrorMessage` and `ErrorCode`, whose list of owners is empty: nothing to protect. And `expr()` copies the text of a global in `Field` and `Index`, but not in those two.
- **Rust:** the view would keep the lock, so the program copies. **C:** use after free.
- **Solution:** in `own.rs`, treat both as text inside a global: `Temporary` in `view()`, and `Convert` (a copy) in `expr()`. `let message: str = ...` is then refused with "declare the variable as 'String'". Cost: one copy for each read of a message that is in a top-level variable.
- **Not known:** nothing else was found that gives a view of a global; a list of the kinds that give `str`, in a test, would keep it so.
