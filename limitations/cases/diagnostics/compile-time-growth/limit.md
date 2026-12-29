# The time to compile grows with the cube of the variables, and doubles with each struct

- **Property:** `time(2n) < 3 time(n)` for `n` variables of a function; `time(n + 1) < 1.5 time(n)` for `n` structs with default values.
- **0.9.2:** both false.

  | Variables, `check` | 300 | 600 | 1500 (500 of them used, in one sum) |
  |---|---|---|---|
  | Fôgu | 0.7 s | 5.3 s | 26 to 37 s (a file of 26 KB) |
  | rustc, cc | 0.1 s | 0.1 s | |

  | Structs with two fields `= new` of the one before, `check` | 14 | 16 | 18 |
  |---|---|---|---|
  | time | 0.6 s | 2.2 s | 9.5 s |
  | memory | 62 MB | 167 MB | 509 MB (a file of 1 KB) |

- **Why, variables:** `stmts` in `src/frontend/own.rs` asks after every statement, for every variable still alive, whether the rest of the block mentions it (`mentions` → `uses` → `contains`): statements × variables × what is left. A profile has all of the time there.
- **Why, structs:** the default values are copied into each `new`, so the program that the checker builds has `2^n` parts.
- **Rust, C:** near a straight line. The Rust program makes `2^n` values when it runs, but compiles one function for each struct.
- **Solution, variables:** one pass over the block before the loop that notes, for each variable, the last statement that mentions it; `retain` becomes `last[l] > i`. The result is the same by definition, about 30 lines, no cost when it runs.
- **Solution, structs:** one function `init$S` for each struct, called by `new`, in `check.rs` and `lower.rs`; LLVM puts it inline where it is small. More work, and default values that depend on where `new` is have to be ruled out (the specification says that they only see the top level of their file).
- **Not known:** generated code is where 600 variables happen; a written function rarely has 100 (0.1 s).
