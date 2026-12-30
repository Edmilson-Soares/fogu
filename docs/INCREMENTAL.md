# Incremental compilation: a study

A study for versions after 0.9.3. Nothing of it is implemented: every command compiles the whole program.

## Where the time goes

`--stats`, on an Intel i7 which was also doing other work: the proportions matter, not the numbers.

| Program | Frontend | Passes over our IR | LLVM |
|---|---|---|---|
| `tests/std/types.fg`, `check` | 388 ms | 290 ms | 203 ms |
| `tests/std/http_serve.fg`, `-O2` | 1110 ms | 1236 ms | 4845 ms |

So there are two different things to save: with `check`, `run` and an editor, the analysis; with `-O2`, the code of LLVM. After `-O2` the 352 functions of the program are 37: LLVM has put the others inside them, and one that changes may change any of the 37.

## What the result of a function depends on

| Phase | What it reads besides the function itself |
|---|---|
| Names (`modules.rs`) | which names each imported file exports |
| Types (`check.rs`) | the signatures of what it calls, the fields and the default values of the structs, the types of the top-level variables. **Its own body, for a function without types: it is checked for each use** |
| Ownership (`own.rs`), errors (`unread.rs`) | the typed body, the signatures and the globals. No other body |
| Cores (`cores.rs`) | **everything that it reaches**: a function that starts to touch something shared changes who may launch it |
| Passes over our IR | short functions go inside others (`once.rs`): their bodies |
| LLVM | at `-O2`, the whole module |

The ownership of a function never reads the body of another one. It is the easiest to keep, and the types come next. `cores.rs` and what LLVM puts inline depend on bodies, so they need the transitive set.

## A model

1. The unit is a function after the names are resolved. Its **key** is the SHA-256 of its text without spaces and comments, the version of the compiler, the options, and the *interfaces* of what it mentions: signatures, structs, constants.
2. A body that changes and keeps its signature changes only its own key. A signature that changes changes the keys of who mentions it, and stops there.
3. What is kept: the typed tree and the IR of each function, not the messages: a program with an error is analysed again.
4. The places of the errors are kept as distances from the start of the function, or a line added at the top of a file would change all.
5. For `-O0`, an object for each group of functions. For `-O2` nothing of LLVM is kept: only its whole input, by one hash.

`limitations/` already does this for tests: a case runs again only if its executable changed. The result of `fogu test` could be kept in the same way, but only for a test that reads nothing outside the program, which needs `fogu check --effects` to be exact, and today it says what a function *may* use.

## What would prove it

One property: **the result is the one of a complete compilation**, the same errors and the same executable, byte by byte.

- take the programs of `tests/`, change a function at random (`scripts/fuzz.py` has the changes), compile with what was kept and from nothing, and compare;
- the same with a changed signature, struct, default value, constant, imported file and version of a package;
- a cache that is cut, old or of another version is ignored, never an error.

This needs executables that do not change from one compilation to the next. One program, compiled twice to the same path, was the same byte by byte (macOS); a test over all of them is still to be written.

## In which order

1. **The cost that is not of size.** In 0.9.2 a function with 1500 variables took 26 s, which is corrected; each struct that has two of the one before as default values still doubles the time (`limitations/cases/diagnostics/compile-time-growth`). To remember a slow result does not correct why it is slow.
2. The analysis kept in memory, for `--watch` and the editor. No files, so nothing can be old.
3. The same on disk, for `check`.
4. Objects for `-O0`.

Steps 3 and 4 need the numbers of real projects with more than some thousands of lines: the largest programs of this repository take about a second to check, on a machine that is busy.
