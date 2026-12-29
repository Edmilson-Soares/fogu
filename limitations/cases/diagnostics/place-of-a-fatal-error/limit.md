# A fatal error at run time does not say where

- **Property:** `the program ends by a check at file:line  =>  file:line is in the error`.
- **0.9.2:** false for an overflow, a division by zero, an index, a key and a conversion: only `error: integer overflow`. Documented ("do not show the line yet"); it hurts because `integer overflow` has no value to search for, and there is no trace. An `error(...)` that reaches `main` does say it: `at fatal.fg:4`.
- **Rust:** `fatal.rs:9:53`, also with `-O`. **C:** with `-fsanitize=undefined`, `fatal.c:6:66`; without it, nothing or a wrong result.
- **How an error does it:** `error(...)` receives a constant text `file:line` (`place` in `lower.rs`), and `fogu_die_at` prints it.

**Solution: the same constant, passed to each check.**

1. `src/frontend/lower.rs`: `self.m.string(&(self.place)(e.span))` as the last argument of `__fogu_add`, `sub`, `mul`, `neg`, `div`, `rem`, `shl`, `shr`, `range.*`, `fogu_list_at`, `fogu_map_at`, `fogu_bytes_get`, `fogu_str_to_int` and the others that can `die`. Equal texts are one constant. For a check inside the standard library, the place of the call in the user's file is worth more: later.
2. `src/codegen/helpers.rs`: `guard` receives that parameter and calls `fogu_panic(code, place)` in the block of the failure, marked `cold` and `noreturn` (today it has neither).
3. `crates/fogu-std/src/runtime`: `die_at(message, place)` in `output.rs`; the functions of `list.rs`, `map.rs`, `text.rs`, `bytes.rs` take the place. The form is that of `fogu_die_at`: the message, then `  at file:line`.

**Cost, measured** on the LLVM IR of 0.9.2 with the place added to every arithmetic check and `fogu_list_at`, both compiled by the same clang `-O2`:

| | before | with places |
|---|---|---|
| sieve and Collatz, 21 places, median of 21 runs | 0.790 s | 0.815 s (minimum 0.696 and 0.690) |
| code of `std/cli.fg`, 96 places | 60 018 B | 61 591 B (+2.6 %) |
| code of `std/crypto.fg`, 82 places | 56 636 B | 57 495 B (+1.5 %) |

The time is within the noise: an arithmetic check gets its address only in the cold block, and a call to the runtime sets one more register. Against the whole executable (400 KB and more) the size is under 0.5 %.

- **Other way:** a table from return address to line (DWARF). Nothing in the code, but it needs a reader in the runtime, registration in the JIT, and `strip` removes it.
- **Not known:** the cost with the calls of `any`, which also need a place and were not in the measure. The compiler was not built with the change.
