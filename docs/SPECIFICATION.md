# Fogu v0.9: specification (working base)

Summary of the specification proposed on 2026-12-16. It replaces, where there is conflict, `PLAN.md`.

**Fogu** is a static language, compiled to native code, with ownership, pointers and its own runtime. Ownership frees the values; programs that use objects or mixed values also have a collector for their cycles ([DYNAMIC.md](DYNAMIC.md)), and the others do not. It takes the syntax and the libraries of Fogu 0.8, which was dynamic and interpreted; the goal of v0.9 is to run what those programs do, with the native architecture of this compiler.

## Program

- Every program has a `fn main() { ... }` in the entry file, with no parameters and no return value. It cannot be called. A bare `return` ends the program; an error that reaches `main` through `?` is printed and the program exits with 1.
- The top level of a file only has declarations: `import`, `export`, `struct`, `extern`, `fn`, `let`, `const`. Statements go inside a function.
- Top-level variables are initialized before `main` starts: those of the imported modules first, in import order, each module once.

## Types

- Integers: `i8` `i16` `i32` `i64` `u8` `u16` `u32` `u64`; `int` = `i64`. `usize` and `isize` are `size_t` and `ssize_t` of C: in memory and in a C function they have the size of a pointer of the target, and in Fogu 64 bits.
- `float32`, `float64`; `float` = `float64`. IEEE 754.
- `bool`; `char` (Unicode scalar value); `u8` is the byte.
- `str` (UTF-8 text view) and `String` (owning); `nil`; `duration` (i64, nanoseconds).
- No implicit conversions, neither between integer widths nor between integers and floats. To and from `any` they are implicit: see below.
- Compound: `[T; N]`, `list<T>`, `map<K, V>`, tuples, `struct`, unions, `T?`, `interface`, generics.

## Values of any type

`any` holds a value whose type is known only when the program runs: `nil`, `bool`, `int`, `float`, text, `bytes`, an error, a list, a map, a function, a struct or a channel. It behaves as every value of Fogu 0.8 did, and it is shared: `let b = a` gives the same list or map a second name. `DYNAMIC.md` says how it works.

The rule: where Fogu 0.8 would share a value between two places, 0.9 shares it too, or refuses the program when it compiles, saying what to write; it never copies it without saying so. A copy is made only where the place it comes from or goes to has a written type (a field annotation, a parameter type, `let x: T`); a type inferred from a literal is not written.

A type that is written is always what it says. Without one, a value is inferred, and it is `any` when it is:

- a literal of a map with text keys: `{ name: "x", n: 1 }`, also when all the values have one type. `map<str, int>` is written;
- a list literal whose elements are of different types, or `any`: `[1, "a"]`. `[1, 2]` is a `list<int>`;
- `[]`, `{}`, `nil` and `chan()`, when nothing else gives them a type;
- a list or a struct that gets a second name (`let b = a`, when `a` is used after it; if not, it is a move), goes into an `any`, or is changed by a function whose parameter has no type;
- a list or map whose type was inferred, when a part of it is given where 0.8 would share it (`let r = g[0]`);
- `c ? a : b`, or the results of a function, with different types. A function that returns a value on some paths gives `nil` on the others;
- a parameter without a type, when the function examines it (`typeof`, `== nil`, `??`, `?.`), when its body has no meaning for the type of the argument, or when the function is itself a value. Otherwise the function is compiled for each type that it is called with, as always. Arguments that are missing at the end are `nil`;
- a field of a struct without a type nor a default that shows it;
- what is read from an `any`, or computed with one.

These are errors when it compiles, because the types are known: `"a" - 1`, `1 + 2.5` with variables, a variable of one type that receives another, a literal that does not fit the type that is written.

With an `any`:

- Operators do what they did in 0.8: `int` with `float` gives `float`, `+` joins texts and lists, `==` compares the contents, and structs by identity or with their `equals`.
- `m.name` and `m["name"]` are the same; a missing key is `nil`. A field of `nil` is an error, and `?.` gives `nil`. A word of the language is a name after a `.`.
- A key hides a method only if it holds a function.
- Maps are read in the alphabetical order of their keys.
- `typeof(x)` gives the names of 0.8: `nil` `bool` `int` `float` `str` `buffer` `error` `list` `map` `fn` `chan` `struct`.
- `const` freezes all that the value holds.
- Where a type is written, the value is checked: `const n: int = m.port` ends the program with `type mismatch: expected int, got str` if it is not one.

## Memory

- Each value with resources has an owner; moving invalidates the previous one.
- A field or element of an owned type (`String`, `bytes`, a list, map, struct, or an optional of one) with a written type, read where it would be moved, `return self.items`, `let x = self.items` or `let t = a.name`, is a copy, deep as `clone()` gives: the field keeps its value. It costs what `clone()` costs, proportional to everything inside. A copy that is only changed and never read, returned or stored is refused, as a change that would be lost. References cannot be returned today (`references cannot be returned`), so there is no zero-copy return of a field; a method that only reads can work on `self.items` in place (`len(self.items)`, a loop).
- A list without a written type that is given to a place of a written type (a parameter, field or element), which keeps a copy, may not be used after it, nor its other names: refused, as is sending a list with a second name to another task while the other name is used after it.
- `&T` (immutable) and `&mut T` (exclusive), with no references that outlive the owner.
- `*T` and `*mut T`; dereferencing, arithmetic and unverifiable FFI only in `unsafe`.
- Deterministic destruction at end of scope; `Box<T>` and `list<T>` for dynamic memory; no general-purpose `free()`.

## Errors

`T?` is absence. Success or failure is as in Fogu 0.8: the function returns `v, err` (`return nil, error("x")`), it is received with `const v, err = f()` and `?` propagates. There is no `Result<T, E>`. `??` gives a value for `nil`; `?.` is for an `any` (`docs/DYNAMIC.md`): on a written `T?` it is refused, and `if x != nil { ... }` reads it. `match` is not supported yet.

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
| M6 | interfaces, generics, unions, `any` (**done**), tools, packages |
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
