# Fogu v0.9: specification (working base)

Summary of the specification proposed on 2026-12-16. It replaces, where there is conflict, `PLAN.md`.

**Fogu** is a static language, compiled to native code, with ownership, pointers and its own runtime, **without a Garbage Collector** for typed values: ownership frees them. Only programs that use objects (`any`) also have a small collector, for the cycles between them ([DYNAMIC.md](DYNAMIC.md)). It takes the syntax and the libraries of Fogu 0.8, which was dynamic and interpreted; the goal of v0.9 is to run what those programs do, with the native architecture of this compiler.

## Program

- Every program has a `fn main() { ... }` in the entry file, with no parameters and no return value. It cannot be called. A bare `return` ends the program; an error that reaches `main` through `?` is printed and the program exits with 1.
- The top level of a file only has declarations: `import`, `export`, `struct`, `extern`, `fn`, `let`, `const`. Statements go inside a function.
- Top-level variables are initialized before `main` starts: those of the imported modules first, in import order, each module once.

## Types

- Integers: `i8` `i16` `i32` `i64` `u8` `u16` `u32` `u64`; `int` = `i64`. `usize` and `isize` are `size_t` and `ssize_t` of C: in memory and in a C function they have the size of a pointer of the target, and in Fogu 64 bits.
- `float32`, `float64`; `float` = `float64`. IEEE 754.
- `bool`; `char` (Unicode scalar value); `u8` is the byte.
- `str` (UTF-8 text view) and `String` (owning); `nil`; `duration` (i64, nanoseconds).
- No implicit conversions, neither between integer widths nor between integers and floats.
- Compound: `[T; N]`, `list<T>`, `map<K, V>`, tuples, `struct`, unions, `T?`, `interface`, generics.

## Values of any type

`any` holds a value whose type is known only when the program runs: `nil`, `bool`, `int`, `float`, text, `bytes`, an error, a list, a map, a function, a struct or a channel. [DYNAMIC.md](DYNAMIC.md) says how it works.

- A value is an `any` where the program writes that type, and where a type is missing: `{}`, `[]`, `nil`, `chan()`, and a list or map literal with values of several types, `{ name: "Ana", age: 30 }`. A variable with a type, written or inferred, never becomes one because of another line.
- It is shared, by number of references: `let b = a` gives the same object a second name. Typed values keep the rules of ownership.
- `m.name` and `m["name"]` are the same; a missing key is `nil`. A field of `nil` is an error, and `?.` gives `nil`.
- `int` with `float` gives `float`, `+` joins texts and lists, and `==` compares the contents, and structs by identity or with their `equals`.
- `const` freezes all that the value holds.
- Where a type is written, the value is checked when the program runs: `const n: int = m.port` ends it with `type mismatch: expected int, got str` if it is not one.

## Memory

- Each value with resources has an owner; moving invalidates the previous one.
- `&T` (immutable) and `&mut T` (exclusive), with no references that outlive the owner.
- `*T` and `*mut T`; dereferencing, arithmetic and unverifiable FFI only in `unsafe`.
- Deterministic destruction at end of scope; `Box<T>` and `list<T>` for dynamic memory; no general-purpose `free()`.

## Choosing a value and bits

```
const size = match n {
    0 | 1 => "small"
    n if n > 100 => `big ${n}`
    _ => { const m = n * 2 `other ${m}` }
}
const v = if ready { a } else { b }
```

- `match` compares the value with each pattern, in order, with `==`. `|` separates alternatives, a name takes any value, and `if` adds a condition. As a statement, an arm is a statement or a block.
- Every value has to have an arm: the last one is `_`, or a name, unless there is one for `true` and one for `false`.
- The name in an arm looks at the value: it does not move it.
- `if` and `match` are also values. A branch may have statements before its value, which is its last line, and nothing leaves it before that: no `return`, nor a `break` of a loop around it.
- A variable that such a block changes is not known to be other than `nil` until the statement ends, whether or not the block runs.
- `&`, `|`, `^`, `~`, `<<` and `>>` are for integers, also as `&=`, `|=`, `^=`, `<<=` and `>>=`. `&`, `<<` and `>>` have the precedence of `*`, and `|` and `^` that of `+`: `(bits & 8) != 0` needs no parentheses. A shift of 64 places or more leaves 0, or the sign; a negative number of places ends the program.

## What runs when a function ends

`defer f(x)` or `defer { ... }` runs when the function ends: at its last line, at a `return`, and at a `?` that leaves it. The last one deferred runs first.

- The arguments of the call are evaluated where the `defer` is. A struct, a list or a map is not copied: the call sees it as it is at the end. A block sees everything as it is at the end.
- The result is evaluated before what was deferred: changing a variable in a `defer` does not change what was returned. What the function returns or moves cannot be used in a `defer`.
- Inside an `if`, it only runs if the program passed there, and cannot use what that block declares. Inside a loop it is refused.
- An error that a deferred call returns is not ignored in silence: `defer { const _ = f.close() }`. `return`, `?` and another `defer` cannot be inside one.
- In `main` it also runs when `?` ends the program with an error. It does not run when the program stops at once: `process.exit`, a division by zero, an index out of range.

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
