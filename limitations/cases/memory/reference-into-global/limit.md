# A reference to a field of a top-level variable

- **Property:** `r = &x  =>  x does not change while r is used`. M3 promises it for globals by refusing: "They are not replaced, not borrowed by reference".
- **0.9.2:** false. `&config` is refused, `&config.name` is not. `reload()` then frees the text that `show` is reading: an empty line, or a segmentation fault under Guard Malloc. With an `int?` or a `String?`, `let r = &g.p`, `if r != nil { change()` and then `r + 1` reads address 0: signal 11 also without Guard Malloc, after a check that said it was not `nil`.
- **Cause:** `reference()` in `check.rs` has two ways. `&x[i]` goes through `address_of`, which looks at `global_root`; `&x.field` makes a `FieldAddr` directly and does not look. In `own.rs` the owners of that reference are then empty.
- **Rust:** refused, E0502; for a real `static mut` it needs `unsafe`. **C:** use after free.
- **Solution:** in `reference()`, the same test and message (`GLOBAL_BORROW`) when `global_root(&obj)`, except for a number, `bool` or `char`: the struct of a global is never freed, so their address is always good, and `tests/regress6/global_ref_field` (`bump(&mut c.v)`) needs it. Cost: programs that give `&g.list` to a function have to use a local, as the message says. A run-time counter of borrows, as `any` has, would accept them, but is a larger change.
- **Not known:** how many programs use `&g.list` today.
