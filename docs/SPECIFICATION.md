# Fogu v0.9: specification (working base)

Summary of the specification proposed on 2026-12-16. It replaces, where there is conflict, `PLAN.md`.

**Fogu** is a static language, compiled to native code, with ownership, pointers and its own runtime, **without a Garbage Collector** for typed values: ownership frees them. Only a program that may put an object (`any`) inside another that was there before also has a small collector, for the cycles between them ([DYNAMIC.md](DYNAMIC.md)); the compiler leaves it out of the others. It takes the syntax and the libraries of Fogu 0.8, which was dynamic and interpreted; the goal of v0.9 is to run what those programs do, with the native architecture of this compiler.

## Program

- A program starts in the `fn main() { ... }` of the entry file, with no parameters and no return value. It cannot be called. A bare `return` ends the program; an error that reaches `main` through `?` is printed and the program exits with 1.
- Without a `main`, the statements at the top level of the entry file are the program ([M5.md](M5.md)).
- The top level of any other file only has declarations: `import`, `export`, `struct`, `extern`, `fn`, `let`, `const`. A test file (`*.test.fg`) is the exception: its statements run in order and register its tests, `test("name", fn)` (`fogu:test` in `STDLIB.md`).
- Top-level variables are initialized before `main` starts: those of the imported modules first, in import order, each module once.

## Types

- Integers: `i8` `i16` `i32` `i64` `u8` `u16` `u32` `u64`; `int` = `i64`. `usize` and `isize` are `size_t` and `ssize_t` of C: in memory and in a C function they have the size of a pointer of the target, and in Fogu 64 bits.
- `float32`, `float64`; `float` = `float64`. IEEE 754.
- `bool`; `char` (Unicode scalar value); `u8` is the byte.
- `str` (UTF-8 text view) and `String` (owning); `nil`; `duration` (i64, nanoseconds).
- No implicit conversions, neither between integer widths nor between integers and floats.
- Compound: `[T; N]`, `list<T>`, `map<K, V>`, tuples, `struct`, unions (**done**), `T?`, `interface`, generics.

## Values of any type

`any` holds a value whose type is known only when the program runs: `nil`, `bool`, `int`, `float`, text, `bytes`, an error, a list, a map, a function, a struct or a channel. [DYNAMIC.md](DYNAMIC.md) says how it works.

- A value is an `any` where the program writes that type, and where a type is missing: `{}`, `[]`, `nil`, `chan()`, and a list or map literal with values of several types, `{ name: "Ana", age: 30 }`. A variable with a type, written or inferred, never becomes one because of another line.
- It is shared, by number of references: `let b = a` gives the same object a second name. Typed values keep the rules of ownership.
- `m.name` and `m["name"]` are the same; a missing key is `nil`. A field of `nil` is an error, and `?.` gives `nil`.
- `int` with `float` gives `float`, `+` joins texts and lists, and `==` compares the contents, and structs by identity or with their `equals`.
- `const` freezes all that the value holds.
- `weak(x)` (*since 0.9.3, experimental*) leads to `x` and does not keep it: `.get()` gives the value, or `nil` once it was freed. See [DYNAMIC.md](DYNAMIC.md).
- Where a type is written, the value is checked when the program runs: `const n: int = m.port` ends it with `type mismatch: expected int, got str` if it is not one.

## Unions

*Since 0.9.2.* `int|str` is one of the two, and the compiler makes the program ask which before it uses it as one.

```fogu
fn describe(x: int|str|nil): String {
    if x == nil { return "nothing" }
    if x is int { return `int ${x + 1}` }   // here x is an int
    return `text of ${x.len()}`             // and here a str
}
```

- `A|B`, or `A||B`, between any types that are values; not references, pointers, `error` nor the handle of a task. The order does not matter, and `int|str|nil` is `(int|str)?`. With `any` it is `any`. `[]int|str` is a list or a text, and `[](int|str)` a list of either. A function in a union goes between parentheses: `(fn(int): int)|str`.
- `x is T`, with a member, `nil` or a smaller union, and `typeof(x) == "int"`, say which it is. In `if`, `else`, `?:`, `&&`, `||`, `while` and after a branch that leaves, a local variable or parameter has the type that is left. A field is not: `const v = p.v` first. A test whose answer is always the same is an error.
- A value of `A` goes into `A|B`, and one of `A|B` into `A|B|C`, also inside a list or map, but not through `&mut`. A `list<int>` is not a `list<int|str>`.
- Without a test: `print`, templates, `==` when the members have it, `typeof`, and to pass or keep it.
- Nothing is a union unless the program writes it: `[1, "a"]` without a type is a list of `any`.
- A union goes into an `any` as the member that it is. An `any` goes into a union as the member of its kind, or stops the program: `type mismatch: expected int|str, got bool`. A struct does not come out of an `any` this way.
- One owner, as a list. Each value takes 16 bytes more than the member.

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

- `match` compares the value with each pattern, in order, with `==`. `|` separates alternatives, a name takes any value, and `if` adds a condition to it.
- The name of a constant is its value (*since 0.9.3*): `RED => ...` is for `RED`, as in `RED | GREEN => ...`. That is a `const` of the top level of the file, or one imported by its name; a variable, a parameter or a `const` inside the function with the same name hides it, and then the name is a new one.
- As a statement, an arm is a statement or a block.
- Every value has to have an arm: the last one is `_`, or a name, unless there is one for `true` and one for `false`.
- The name in an arm looks at the value: it does not move it.
- `if` and `match` are also values. A branch may have statements before its value, which is its last line, and nothing leaves it before that: no `return`, nor a `break` of a loop around it.
- A variable that such a block changes is not known to be other than `nil` until the statement ends, whether or not the block runs.
- `&`, `|`, `^`, `~`, `<<` and `>>` are for integers, also as `&=`, `|=`, `^=`, `<<=` and `>>=`. `&`, `<<` and `>>` have the precedence of `*`, and `|` and `^` that of `+`: `(bits & 8) != 0` needs no parentheses. A shift of 64 places or more leaves 0, or the sign; a negative number of places ends the program.

## Parameters with a value, and any number of arguments

```
fn join(sep: str = ", ", ...parts: str): String { return parts.join(sep) }
```

- A parameter with a value may be left out of the call. Those after it need a value too. The value is evaluated in each call that needs it, and sees the parameters before it.
- `...parts: str` is the last parameter: a `list<str>` with the arguments that are left, or empty.
- `nil` is an argument, not a missing one.
- This is for calls by name, `new` and `fg`. Where a function is a value, its type says how many arguments it takes: `fn(str): String` can hold a function whose other parameters have a value.

## Durations

`5ns` `10us` `20ms` `1.5s` `3m` `2h` `1d` are of the type `duration`, which counts nanoseconds.

- Durations are added, subtracted, compared and sorted. By a number they give a duration (`2 * d`, `d / 3`), and divided by another, how many times it fits, a `float`.
- `d.ns`, `d.us` and `d.ms` are `int`, without the part that is left; `d.seconds`, `d.minutes` and `d.hours` are `float`. `int(d)` is refused: it does not say in what unit.
- What takes milliseconds in the standard library, in a parameter called `ms`, also takes a duration: `time.sleep(20ms)`. So does `timeout`.
- As text it uses the largest unit that leaves no decimal part: `90s`, `2m`, `1500ms`. In JSON it is that text.

## Interfaces and embed

```
interface Shape { area(): float  scale(by: float) }
interface Figure { embed Shape, name: String }

fn show(f: Figure) { print(f.name, f.area()) }
```

- An interface says which fields and methods a struct must have. The struct does not mention it: it is enough to have them, with the same types.
- It is the type of a parameter (`Shape`, `&Shape`, `&mut Shape`, `list<Shape>`), of a result (also `(Shape, error)`), of a variable, or of a field whose default value is a `new`.
- A parameter with an interface looks at the value and does not take it, as one without a type. To change it, it is `&mut Shape`.
- Only what the interface has can be used through that parameter or variable, or through each element of the list in a `for`.
- The compiler makes one function for each struct that it receives, so nothing is looked up while the program runs. A variable or a field is therefore of one struct, the one of its first value. A list of several structs is an `any`.
- An `any` is accepted where an interface is, and what it has is looked for when it is used.
- Not yet: `Shape?`, `map<str, Shape>`, `chan<Shape>`, the parameters of a function that is a value, and interfaces with type parameters.

`embed Other` in a struct gives it the fields and methods of a struct declared before it. What the struct declares itself stays in place of what it would receive, also when a method that it received uses it; of two `embed` with the same name, the last one stays. The `new` of the other struct does not run.

## Functions inside functions

```
fn total(prices: list<float>): float {
    let sum = 0.0
    fn add(p: float) { sum += p }
    for p in prices { add(p) }
    return sum
}
```

- A function inside another one sees the variables around it, and can change those that are not `const`. It can be called in all of its block, also before where it is written, but not before the variables that it uses.
- Calling it borrows what it uses, as if it received `&` or `&mut`: a loop over a list cannot call a function that changes that list. It cannot move out what is around it.
- After a call to one that changes a variable, that variable is not known to be other than `nil`.
- As a value (`const f = add`), or with `fg`, it may outlive the function around it: it has copies, which it cannot change.

## What runs when a function ends

`defer f(x)` or `defer { ... }` runs when the function ends: at its last line, at a `return`, and at a `?` that leaves it. The last one deferred runs first.

- The arguments of the call are evaluated where the `defer` is. A struct, a list or a map is not copied: the call sees it as it is at the end. A block sees everything as it is at the end.
- The result is evaluated before what was deferred: changing a variable in a `defer` does not change what was returned. What the function returns or moves cannot be used in a `defer`.
- Inside an `if`, it only runs if the program passed there, and cannot use what that block declares. Inside a loop it is refused.
- An error that a deferred call returns is not ignored in silence: `defer { const _ = f.close() }`. `return`, `?` and another `defer` cannot be inside one.
- In `main` it also runs when `?` ends the program with an error. It does not run when the program stops at once: `process.exit`, a division by zero, an index out of range.

## Errors

`T?` is absence. Success or failure is as in Fogu 0.8: the function returns `v, err` (`return nil, error("x")`), it is received with `const v, err = f()` and `?` propagates. There is no `Result<T, E>`. `?.`, `??` and `match`.

- An error has a `message` and a `code`, both text: `error("only 7 left", "NO_FUNDS")`. Without a code, `err.code` is `""`. The code is for the program and the message for people: `if err.code == "NOT_FOUND"` still works when the message changes.
- `print(err)` shows only the message. An error made from the message of another one, `error("reading: " + err.message)`, has no code unless it is given: `error("reading: " + err.message, err.code)`.
- An error that reaches the end of `main` through `?` ends the program with the message and a second line, `at bank.fg:12`: where `error(...)` was called or, for an error of the library, the `?` in `main`.
- An index out of range, a division by zero and the like are not errors of this kind: they end the program, also from a task. Arithmetic, conversions, indexes and keys show the line in the same way, `at bank.fg:12`. What fails in the value of an `any`, or in a module of the library, does not show it yet.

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
| M6 | interfaces (**done**), generics, unions (**done**), `any` (**done**), tools, packages |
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
