# Fogu v0.9: specification (working base)

Summary of the specification proposed on 2026-12-16. It replaces, where there is conflict, `PLAN.md`.

**Fogu** is a static language, compiled to native code, with ownership, pointers and its own runtime, **without a Garbage Collector**. It takes the syntax and the libraries of Fogu 0.8, which was dynamic and interpreted; the goal of v0.9 is to run what those programs do, with the native architecture of this compiler.

## Program

- Every program has a `fn main() { ... }` in the entry file, with no parameters and no return value. It cannot be called. A bare `return` ends the program; an error that reaches `main` through `?` is printed and the program exits with 1.
- The top level of a file only has declarations: `import`, `export`, `struct`, `extern`, `fn`, `let`, `const`. Statements go inside a function.
- Top-level variables are initialized before `main` starts: those of the imported modules first, in import order, each module once.

## Implicit declaration

Off by default; on per project with `"compiler": { "implicit_variables": true }` in `fogu.json` (see `PACKAGES.md`). A file outside any project has it off. Neither Fogu 0.8.9 nor 0.9.0-beta.1 declared a variable with `x = 3`: with the option off, a program means what it meant, and `x = 3` with no `x` is still "undefined variable 'x'" (with a note on how to declare it, when the project does not set the option).

With it on, in the body of a function (and of a method, a constructor or a function without a name):

- `x = v` and `x: T = v` declare `x` when no variable `x` is visible: in the current block, in the blocks around it, among the parameters of the function or among the top-level variables of the file. The declaration is exactly `let x = v` (`let x: T = v`): mutable, its type inferred by the same rules, with the same ownership, borrowing and destruction. The program is the same as the one written with `let`, and so is its Fogu IR: it costs nothing at run time.
- If `x` is visible, the statement assigns to that variable, as before: never a new one. A constant is refused, the type must be the same (a later assignment never changes it), and the rules of borrowing apply. `x: T = v` to a visible `x` is an assignment that also says the type: `T` must be the type of `x`, and `v` is assigned by the rules of `x = v` (text into a `String` variable is accepted; a `let` of text without annotation becomes `String`, as when it receives a `String`). `x: T = v` that declares `x` is exactly `let x: T = v`. An inner block that assigns to a name of an outer block changes the outer variable; to hide it, use `let`.
- The variable belongs to the block where it is assigned: `if c { x = 1 } print(x)` is "undefined variable 'x'", with a note that says where it was declared. In a loop, a name first assigned in the body is a new variable in each iteration, as with `let`.
- Only a simple assignment to a name declares: not `x += 1`, not `a.b = 1`, not `a[0] = 1`, not `*p = 1`, and not two names (`v, err = f()`: write `let v, err = f()`).
- Never a global (the top level of a file only has declarations) and never a parameter.
- A function does not change a top-level variable by assignment: `x = v` (and `x: T = v`) where `x` is visible only as a top-level `let` of the file is an error, "'x' is a top-level variable: with implicit_variables a function does not change it by assignment; write `let x = ...` for a new local". Otherwise a `let x` added later at the top level would silently turn the local `x` of a function into that global: `let total = 100` above `fn sum(xs) { total = 0 ... }` would change the global. This holds in every function, method, constructor and function without a name (also one written inside `main`); only the body of `main` itself, with its blocks, assigns to a top-level variable as before. A function still changes one through the explicit forms of the language: `x += v` and the other compound assignments, methods (`x.push(v)`, `x.field = v`), and a `&mut` parameter. A `let x` in the function makes a local that hides it. With the option off, nothing of this applies: an assignment to a top-level variable is what it always was. The name of a function, a struct, a C function, an import or a builtin (`print`, `int`, ...), and `_`, are never declared by an assignment: the assignment is refused as before.
- Inside a function without a name, a name visible around it follows the rule of today for what it keeps: it cannot be assigned ("the function keeps a copy of it"); a name visible nowhere is a new local of that function. `fg f()` only launches a call, so the same holds there.
- `x = f()?`, templates, structs, lists, maps and `String`s behave as with `let`, because it is `let`.

Warnings, in source order, on stderr; they do not change the exit code. Those of the files of a package (in `fogu_modules`, or found through `fogu.lock` or the global packages) are not shown to the project that uses it: they are for whoever writes the package.

- With `"warn_implicit_variables"` (on by default when the option is on): `warning: 'couter' is a new variable`, with the note "assigning to a name that does not exist declares it; write `let couter = ...` to declare it on purpose". When the new name is close to that of a visible variable, the warning is "'couter' is a new variable: did you mean 'counter'?". Close is an edit distance (optimal string alignment: inserting, deleting or changing a character, or swapping two neighbours, is one edit, so `totla` is 1 from `total`) of at most 2, and at most a third of the length of the longer name, so that short names (`x`, `i`, `id`) are not all close to each other; the closest wins, and between equals the innermost, then the first in alphabetical order. Names that differ only by a final `s` (`line`, `lines`) or only in the digits at the end (`row`, `row1`, `row2`) are never suggested for each other: they are usually both meant. `"warn_implicit_variables": false` turns off both forms.
- Always, even with that warning off: a variable declared by an assignment that is never read before its block ends is "'totla' is assigned but never read", with ": did you mean 'total'?" when a visible name was close when it was declared (by the rules above). It is the warning of that declaration, in place of the one above. Assigning to it again is not a read; `x += 1` is not either. It is silenced by reading the variable, by declaring it with `let`, or by a name that starts with `_`.

The cost is one pass over the text of each file, before the checker. The visible names are kept by name and by length; a new name is compared only with the visible names whose length is within the limit, and a comparison stops as soon as it is over the limit. Names that differ only in their digits (`v1` ... `v4000`) are skipped without computing a distance. The worst case is thousands of visible names of the same length that are not of that form: each new one is still compared with all of them. A better index (a BK-tree, or one of the names with a character deleted) is a follow-up.

Notes on a use that has no variable: after a block that declared the name by an assignment, "'x' was declared inside a block at line N; declare it before the block". When that block was a function without a name, declaring it before would not help (that function keeps a copy of the variables around it), so the note says instead that it is a local of that function and that its value is returned from it.

`fogu check --stdin <path>` takes the options of the closest `fogu.json` above `<path>`, also when that file does not exist yet. A `fogu.json` that is not valid JSON is an error, "cannot read <its full path>: ...", when a file of its project is compiled: its options are not known, and they are never dropped silently. `x: T` with no `=` is an error at `T`: "`x: T` needs a value: write `x: T = ...`".

Notes of the review of 0.9:

- M6. The options of a file are those of the closest `fogu.json` above it, but the search stops at the folder of a package (a folder inside `fogu_modules`): a package without its own `fogu.json` has the defaults (the option off), not the options of the project it sits in.
- M7. With the option off, `x: T = v` is an error that says how to write it: "to declare 'x' with a type write `let x: T = ...`", with the note "'x' already exists: to assign to it write `x = ...`" when `x` is visible.
- M9. Older messages that the option makes more visible. `v, err = f()` is "an assignment has one name: to declare 'v' and 'err' write `let v, err = ...`". An assignment to the name of a function of the program is "'helper' is a function, not a variable: it cannot be a value or be assigned to" (it said "a function of the language"). `_ = f()` is still "undefined variable '_'": `_` is never a variable, and the value of a call is discarded by writing the call alone, `f()`.
- M10. Readers of `fogu check --json` from before 0.9 take the first line that starts with `{` as the error. With warnings and no error, that line is a warning, which they show as an error. Each line has `"severity"` (see `ARCHITECTURE.md`); the VS Code extension of 0.9 reads it.


## Types

- Integers: `i8` `i16` `i32` `i64` `u8` `u16` `u32` `u64`; `int` = `i64`. `usize` and `isize` are `size_t` and `ssize_t` of C: in memory and in a C function they have the size of a pointer of the target, and in Fogu 64 bits.
- `float32`, `float64`; `float` = `float64`. IEEE 754.
- `bool`; `char` (Unicode scalar value); `u8` is the byte.
- `str` (UTF-8 text view) and `String` (owning); `nil`; `duration` (i64, nanoseconds).
- No implicit conversions, neither between integer widths nor between integers and floats.
- Compound: `[T; N]`, `list<T>`, `map<K, V>`, tuples, `struct`, unions, `T?`, `interface`, generics.

## Memory

- Each value with resources has an owner; moving invalidates the previous one.
- `&T` (immutable) and `&mut T` (exclusive), with no references that outlive the owner.
- `*T` and `*mut T`; dereferencing, arithmetic and unverifiable FFI only in `unsafe`.
- Deterministic destruction at end of scope; `Box<T>` and `list<T>` for dynamic memory; no general-purpose `free()`.

## Errors

`T?` is absence. Success or failure is as in Fogu 0.8: the function returns `v, err` (`return nil, error("x")`), it is received with `const v, err = f()` and `?` propagates. There is no `Result<T, E>`. `?.`, `??` and `match`.

## Concurrency and library

`fg f()`, `chan<T>`, `select`, `timeout`, deadlock detection, `fogu:sync`.
Modules, always imported (`import std from "fogu:std"`), never global: `fogu:std` `fogu:io` `fogu:fs` `fogu:path` `fogu:net` `fogu:time` `fogu:math` `fogu:json` `fogu:sync` `fogu:mem` `fogu:str` `fogu:collections` `fogu:stream` `fogu:http` `fogu:protobuff` `fogu:grpc` `fogu:cli` `fogu:event`, preferably written in Fogu.

The modules form a set: they share the contracts for streams, events, channels, errors, cancellation and closing (see `PLAN.md`).

## Milestones

| Milestone | Delivery |
|---|---|
| M0 | LLVM 19.1.7, macOS/Linux, v0.4 baseline |
| M1 | primitive types, `char`, strings, `print`, templates, `for`, ranges |
| M2 | ownership, references, pointers, FFI, memory runtime without GC |
| M3 | arrays, `list`, `map`, `struct`, tuples, optionals, errors, closures |
| M4 | tasks, channels, `select`, scheduler, `fogu:sync` |
| M5 | modules, I/O, networking, time, math, JSON |
| M6 | interfaces, generics, unions, `any`, tools, packages |
| M7 | streams, HTTP/1.1 and 2, Protocol Buffers, gRPC |

Outside the first cycle: GC, reflection, macros, adaptive JIT, GPU, Windows.

## Status of M1 against this specification

Implemented: `int`/`i64`, `i8`…`u64`, `float`/`float64`, `float32`, `char`, `bool`, `str`, `print`, templates, `for`, ranges, no implicit conversions.
**Missing:** `duration`. M1 and M2 validated on Linux and macOS.

M2 partial: ownership and `str`/`String` (`M2.md`); `&T`, `&mut T`, pointers, `unsafe` and FFI applied; `Box<T>` missing.

## To be decided

1. Ownership and borrowing: **moves and text views applied in M2** (`M2.md`); `&T`/`&mut T` applied without lifetime annotations.
2. `char` as a Unicode scalar value (**applied in M1**).
3. `str` / `String` separation (**applied in M2**).
4. Overflow for sized types: **error, as in `int` (applied in M1)**; explicit conversion keeps the low bits.
5. Concurrency without GC: which values may cross a `fg f()` or a channel.
