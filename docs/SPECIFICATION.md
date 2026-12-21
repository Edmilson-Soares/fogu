# Fogu v0.9: specification (working base)

Summary of the specification proposed on 2026-12-16. It replaces, where there is conflict, `PLAN.md`.

**Fogu** is a static language, compiled to native code, with ownership, pointers and its own runtime, **without a Garbage Collector**. It takes the syntax and the libraries of Fogu 0.8, which was dynamic and interpreted; the goal of v0.9 is to run what those programs do, with the native architecture of this compiler.

## Program

- Every program has a `fn main() { ... }` in the entry file, with no parameters and no return value. It cannot be called. A bare `return` ends the program; an error that reaches `main` through `?` is printed and the program exits with 1.
- The top level of a file only has declarations: `import`, `export`, `struct`, `extern`, `fn`, `let`, `const`, `mutable`. Statements go inside a function.
- Top-level variables are initialized before `main` starts: those of the imported modules first, in import order, each module once.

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

## Controlled mutability: `mutable`, `mult`, `unmult`

From the proposal of Draft 0.1 (project owner). Besides `let` (always mutable) and `const` (never mutable), a variable may be declared with `mutable`, and its permission to change is switched by statements:

```fogu
mutable total = 0            // or `mutable total: int = 0`; starts NOT mutable
print(total)                 // reads are always allowed
mult total                   // from here on, writes are allowed
total += 10
unmult total                 // from here on, writes are refused again
```

Rules:

- **R1** a `mutable` starts immutable.
- **R2** it may only be changed while it is mutable.
- **R3** `mult x` makes it mutable; **R4** `unmult x` makes it immutable again.
- **R5** everything is checked by the compiler: `mult` and `unmult` generate no code and there is no check at run time. A program compiles to the same code as the same program with `let` (the test `tests/m3/mutable.fg` compares the LLVM IR with `mutable_let.fg` at `-O0` and `-O2`).
- **R6** the state belongs to the variable and follows its lexical scope: it holds until the next `mult`/`unmult` of that variable or until the variable goes out of scope. A `mult` inside a nested block stays in effect after the block (the block is not a separate path); a shadowing declaration has its own state, which starts immutable.
- **R7** the type does not change with the state.
- **R8** a `mutable` must be initialised: `mutable x` without a value is an error. It declares one variable (`mutable v, err = f()` is not allowed).

`mult` and `unmult` only take the name of a `mutable` variable: not a `let`, a `const`, a parameter, a loop variable, a field, an element, an expression or a temporary.

Decisions taken where the proposal left room:

1. **Immutable is `const`, mutable is `let`.** While immutable, a `mutable` refuses every change that a `const` refuses: assignment and compound assignment, field and element assignment, the methods that change a list, map or struct (`push`, `pop`, `set`, methods that change `self`, ...), `&mut x` and therefore passing it to a `&mut` parameter. While mutable, it allows what a `let` allows. Reads, `&x`, moves and copies follow the rules of `let` and `const` in either state; ownership, moves and the drop at the end of the scope do not change. The checker reuses the same checks as `const`/`let`; only the message differs. Operations on handle types do not count as changes: a channel is a handle, so sending to it (`c <- v`) and receiving from it (`<-c`) are allowed in either state, as they are for a `const` channel; only replacing the handle itself (`c = chan(1)`) needs `mult`.
2. **Joins.** At every point the state of each `mutable` must be known: after `if`/`else` (and `else if`) and `select`, every branch that continues must leave the same state, otherwise *"inconsistent mutability of 'x': mutable on one path and not on another"* at the statement. A branch that does not continue (`return`, `break`, `continue`) needs no particular state. Loops (`while`, `for`, `for ... in`, `loop`): the state at the end of the body and at each `continue` must be the state at the start of the loop, otherwise an error at the loop (or at the `continue`); each `break` joins after the loop with the other ways out (for a loop with a condition, the state at the start; for `loop`, the other `break`s). Leaving the variable's scope (`return`, `?`, a `break` out of the block that declares it) needs no particular state. `match`/`switch` do not exist yet; they will follow the same rule.
3. **The end of the scope** may be reached in either state.
4. **Functions without a name and tasks.** `mult`/`unmult` only name a `mutable` declared in the same function: a function without a name keeps copies (which never change), so `mult x` there is *"can only change the mutability of a variable of this function"*. A top-level `mutable` can be switched only in `main` (the top level only has declarations); the other functions see it immutable, always. Captures and task arguments (`fg f(x)`) are moved or copied as today, whatever the state.
5. **Borrows.** `mult x` is refused while a shared borrow of `x` (a `&x` or a `str` view) is still used later, *"cannot `mult x` while 'r' borrows it"*; `unmult x` is refused while a `&mut x` is still used later, *"cannot `unmult x` while 'r' borrows it mutably"*: an alias taken while mutable cannot be used to write after `unmult`. Once the borrow ends (its last use), the state may change. `&mut x` needs the mutable state.
6. **Redundant switches are errors**: `mult x` when it is already mutable is *"'x' is already mutable"*, and `unmult x` when it is not mutable is *"'x' is already not mutable"*.
7. **Messages.** *"cannot assign to 'x': it is not mutable here (write `mult x` first)"*, *"cannot change 'xs': it is not mutable here (write `mult xs` first)"* (fields, elements, methods), *"cannot borrow 'x' as mutable: it is not mutable here (write `mult x` first)"*, *"cannot change the mutability of 'x': it is a let"* (*a const*, *a parameter*, *not declared with `mutable`*).
8. **Reserved words.** `mutable`, `mult` and `unmult` are reserved, also as field and method names. Fogu 0.8 programs that use them as names have to rename them (none of the tests, examples, `std/` or the site's examples do).
9. **No raw pointers to a `mutable`.** Raw pointers (`*T`, `*mut T`) are not tracked by the borrow checks, so a pointer taken while the variable is mutable could write after `unmult` (and one taken while it is not mutable would see it change). Taking the address of a `mutable` variable, or of a field or element of one, into a raw pointer destination is therefore refused, in either state: a `const`/`let` of pointer type, an assignment to a pointer variable, field or element, a pointer argument (also of an `extern fn`), a struct field of pointer type and a pointer result. The message is *"cannot take a raw pointer to the mutable 'x': raw pointers are not tracked by mult/unmult; copy the value or use a let"* (*into the mutable 's'* for a field or an element). Converting a reference that borrows a `mutable` into a pointer is refused the same way (*"cannot convert 'r', which borrows the mutable 'x', into a raw pointer: ..."*). To pass the value to C, copy it into a `let`.
10. **Not exported, and only in the main file.** `export mutable x = ...` is refused: *"a `mutable` variable cannot be exported: declare it with `let` or `const` to export it"*. A top-level `mutable` is only allowed in the program's main file: in an imported module nothing could ever `mult` it (only the main file's `main` switches top-level variables), so it is refused: *"a top-level mutable in a module can never be made mutable: only the main file's main can mult it; use let, or a function that changes it"*. In another function than `main`, writing a top-level `mutable` or switching it is refused with a note that only `main` can make a top-level variable mutable.
11. **Where the errors point.** A missing value (`mutable x`) points at the declaration, a missing name (`mult` alone) at the keyword. A join that does not agree is reported at the `if` (the first `if` of an `if` / `else if` / `else` chain), `select` or loop, with a note at what makes the difference. With two paths, that is the `mult`/`unmult` that the other path lacks. With three or more, it is the branch that differs from all the others: its `mult`/`unmult` if it has one, otherwise the branch itself (*"the branch on line 9 leaves 'n' not mutable, unlike the others"*), or the missing or empty `else`. A `mult` that agrees with the other branches is never the one named.

Known limitations (documented, not checked further):

- **Borrow liveness is path-insensitive**, as for `let`: a borrow is live until its last use in the text, whatever the path. `mult x` (or `unmult x`) may be refused because of a use on a path that cannot follow it, for example a use in the other branch of an `if` that appears later in the text.
- **`always_exits` does not see through `select` or an infinite loop.** A branch that ends in a `select` whose cases all return, or in a `loop` without `break`, is treated as continuing, so it must also leave the same state at the join.
- **`unsafe` exception: a raw pointer made from a reference parameter.** A function that receives a reference does not know that the target is a `mutable`, so converting it to a raw pointer (`fn leak(r: &mut int): *mut int { return r }`) is not refused, and `mult`/`unmult` do not track the pointer it returns: after `unmult x`, a write through it still changes `x`. This is the same as for a `let`, whose raw pointers are not tracked once the borrow ends. Writing through such a pointer is the programmer's responsibility inside `unsafe`. All of these count as reference parameters:
  - a parameter declared `&T` or `&mut T`;
  - the implicit `self` of a method (`fn addr(): *mut int { return &mut self.v }`);
  - a parameter of a constructor (`new(r: &mut int) { self.p = r }`);
  - a parameter without a type, or of a generic function, that receives a reference (`fn conv(r): *mut int { return r }`);
  - a field or element reached through any of these (`fn leak(c: &mut C): *mut int { return &mut c.v }`).

  The tests `tests/m3/mutable_raw_param.fg` and `tests/m3/mutable_raw_self.fg` pin this behaviour.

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
