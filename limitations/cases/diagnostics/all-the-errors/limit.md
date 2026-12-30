# `check` shows one error, and none in a function without types that nobody calls

- **Property:** `for every function f with an error: f is in the result of check`.
- **0.9.2:** false. With errors in two functions, only the first is shown ("aborting due to 1 error"); each correction shows the next. And `fn three(x) { return x + missing_three }`, which nobody calls, gives `ok: 1 function(s) checked` and the code 0. That a function with a parameter without a type is only checked when it is called is documented in `docs/META.md`, and `check --json` "prints the first error" in `ARCHITECTURE.md`; it hurts because the `ok` is of a file with a name that does not exist, and an editor marks one place at a time.
- **Rust:** all three, also in the generic function that nobody calls. **C:** all three.
- **Solution:** in two steps, both in `src/frontend/check.rs`:
  1. the errors are kept in a list of at most 20, and the checker goes on with the next function; a function that failed has the type that it declares or, without one, an "unknown" that gives no more errors. `own::check` only runs if the list is empty. `render_all` in `diag.rs` already takes several, and `--json` gives one line for each.
  2. for a function that nobody instantiated, at least the names are resolved (variables, functions, imports, types), and `check` says how many were not checked: `ok: 1 function(s) checked; 'three' has no types and is not called`.
  Cost: only when there are errors, and one walk over the functions that are not called.
- **Not known:** how many false errors come after the first one. To begin with one error for each function avoids most. The parser would still stop at its first error.
