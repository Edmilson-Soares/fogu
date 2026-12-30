# A loop replaces an error that nobody checked

- **Property:** `for each error made: it is read before its variable gets another value`.
- **0.9.2:** false. `last = save(i)` in a loop loses the error of the first turns: the program says `all saved` and the exit code is 0. The same two assignments without a loop are refused.
- **Why:** `unchecked_error` (`src/frontend/check.rs`) looks only at the first statement that mentions the name. If that is a `for`, `while` or `if`, it counts as checked, whatever is inside.
- **Rust:** the same loop with `last = save(i)` also compiles, without a warning, and loses the error. The usual form, `try_for_each` or `?`, stops at the first one. The case uses that form.
- **C:** nothing is checked.
- **Solution:** make it a flow analysis with one state for each error variable, *unread* or *read*. An assignment while *unread* is refused; at a join the state is *unread* if it is so on any path; a loop is visited again until nothing changes. It goes beside the analysis of moves, which already has joins and loops. Cost: work in proportion to the statements, and some programs of today are refused, so it may begin as a warning.
- **Not known:** how many existing programs would be refused.
