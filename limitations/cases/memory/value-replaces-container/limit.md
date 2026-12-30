# The value that is stored frees the list where it goes

- **Property:** in `l.push(e)` and `l[i] = e`: `the list that receives the value is the one that l names after e`, and so it is alive.
- **0.9.2:** false, in safe code that `check` accepts. `lines.push(flush())`, where `flush` gives `lines` a new list, writes into the list that was freed: "two" is lost, the exit code is 0 and, under Guard Malloc, it is a segmentation fault. It is a **write** in freed memory. The same with `l[i] = f()`, `m[k] = f()`, `m[k] += f()`, `bytes`, and a `&mut` parameter (`l.push(wipe(l))` with `*l = [...]`).
- **Cause:** `change()` in `own.rs` marks the owner as borrowed only when the list is inside something else, because `l.push(l.pop())` has to work; but a call can also replace the whole variable. `lower.rs` (`TKind::Push`, `TStmt::SetIndex`) loads the address of the list before it runs the value.
- **Rust:** refused, E0499. **C:** accepted, use after free.
- **Solution:** in `lower.rs`, run the index and the value first and load the list last, as `SetField` already does. What is accepted does not change, `l.push(l.pop())` goes on working, and the value goes to the list that the variable has. No cost at run time. For a `map`, the text of the key is still made before the value.
- **Not known:** whether a later pass moves the load of the variable back before the call; it may not, since the call can write there, but it needs a test at `-O2`.
