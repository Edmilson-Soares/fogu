# The collector of cycles: who has it, what it costs, and if it can go

Is it possible to have no garbage collector in the runtime? **For most programs, yes, and 0.9.3 does it: the compiler leaves the collector out of every program in which it proves that no cycle of `any` values can be made. For all programs, no, not without a change of the language**: `a.me = a` is a valid program, and something has to free it.

Everything here was run on one Mac (Intel, macOS), with other work on the same machine. Instructions are exact to about 1%; times are not.

## Proved: where a cycle can be made

Each one is a small program, run 1,000 and 100,000 times, with `FOGU_MEMCHECK=1`.

| Cycle | What happens |
|---|---|
| a map, list or struct in an `any` that has itself, or two that have each other; also in a typed field (`list<any>`, `map<str, any>`) | collected |
| a closure in an `any` that keeps that `any` | collected |
| the same, made in a task | collected |
| what a `const` in a function holds | collected |
| what a `const` of the top level holds | not collected; one for each `const`, and the check counts it |
| an `any` waiting in the buffer of a channel that it has | **leaks**: 200 MB after 100,000 |
| the same with typed values: a struct, or a closure, in a channel that it has | **leaks**: 160 MB after 100,000 (`limitations/cases/memory/channel-cycle`) |
| a function that came out of an `any` as a typed `fn`, kept in a typed field of what it keeps | **leaks**: 15 values each |
| a typed struct or list in itself | no cycle: a value has one owner. But `n.next = n` and `n.f = fn() { return n.v }` are accepted, and the program ends with a signal: a defect, older than this |
| `sync.Mutex` and the others in themselves | cannot be made: what is in their channel is a permit |
| tasks | a handle cannot be stored, so no cycle; a task that waits for ever keeps what it has until the program ends |

The leaks are the same as in 0.9.2, with the collector and without it: it does not follow what waits in a channel.

## Proved: which programs have the collector in 0.9.3

A new list, map, struct or closure only leads to values that were there before it. A closure keeps the value that a variable had, not the variable, and cannot assign to it. So a cycle needs **a write that puts, in something that exists, a value that leads to an older `any`**. `cycles` in `src/frontend/cores.rs` looks for these writes in every function of the program:

- a field, an element or a `push` of a typed struct, list or map, or a write through a reference; only if a struct in an `any`, or a closure, may have something of that type inside;
- `a.name = v`, `a[k] = v`, and the methods of an `any` that keep an argument: `push`, `unshift`, `insert`, `set`, `setText`, `setInt`, `setFloat`, `setBool`;
- and only if the value is not certainly new: a number, a text, `nil`, or a literal made only of these, leads to nothing older.

What is not certain counts as a write that makes a cycle. So the program has the collector with `a.b = c`, `a.list.push(c)`, `a.f = fn() { return a }`, or a method that does it with its argument, also when no cycle is really made. It does not have it with `a.n = 1`, `a.name = "x" + y`, `a.list = [1, { k: 2 }]`, or `rows.push(a)` where `rows` is a `list<any>` that is not in an `any`.

`main` of a program that needs it begins with `fogu_any_collector`, the only function that leads to the collector. In the others nothing calls it, and the linker leaves it out. `fogu run` has the whole runtime in the compiler, so there it is only not started.

| Programs of this repository | that compile | with an `any` | with the collector |
|---|---|---|---|
| `examples` | 20 | 0 | 0 |
| `bench`, `research` | 27 | 0 | 0 |
| `tests/std` | 107 | 3 | 0 |
| `tests/m1` to `m5` | 186 | 7 | 0 |
| `tests/any` | 76 | 75 | 24 |
| `tests/regress6`, the tests of the collector | 263 | 241 | 112 |

How it was tried: `tests/compiler/cycles.rs` has 20 forms that may make a cycle and 13 that cannot; nothing is left in any of them, and the executables of the 13 have no function of the collector. 2,348 random programs that make, share, store and send `any` values (761 without the collector) left nothing at the end. If the rule had a hole, `FOGU_MEMCHECK=1` would show it: the check counts what a cycle holds.

## Proved: what the collector costs

The runtime before this change (every program with an `any` had the collector) against 0.9.3 with it, `-O2`, 5 runs of each. Processor time is the least of the runs that were made side by side.

| Program | | before | now |
|---|---|---|---|
| makes and drops 2,000,000 objects | instructions | 8.66 G | 8.40 G |
| | executable, without symbols | 366,904 bytes | 350,416 |
| 200,000 live rows read under a second name, 10 times | instructions | 6.88 G | 3.99 G |
| | processor time | 2.07 s | 1.10 s |
| | peak | 69 MB | 57 MB |
| only typed values, 5,000,000 structs | instructions | 5.58 G | 5.58 G |
| | executable | 325,344 bytes | the same |
| 1,000,000 garbage cycles (it still has the collector) | instructions | 6.80 G | 7.01 G |

A program that keeps the collector takes about 3% more instructions than before in the worst of these, because it is now called through an address. With the collector stopped, to know what it takes where it is needed (3 runs of each): 1,000,000 garbage cycles, 1.16 s and 291 MB without it against 1.99 s and 15 MB; 200,000 live cycles and 500,000 garbage ones, 0.83 s and 236 MB against 3.73 s and 136 to 161 MB.


- **Pauses.** A collection of 10,000 suspects takes 3 to 7 ms. With 200,000 live rows that are cycles, the longest took 230 to 300 ms: it walks what is alive. Nothing else of that core runs meanwhile.
- **Without garbage it runs too.** `share` has no cycle, and with the collector it made 201 collections that freed nothing.
- **Complexity.** 380 lines in `runtime/any/cycles.rs`, no lock and no atomic: it only looks at the values of one core, because the values that it follows never leave it (`cores.rs`). The functions that show what is inside a struct or a closure stay in every program: freezing a `const` uses them.

## The other ways, for the programs that still have it

| | What it breaks | What it guarantees |
|---|---|---|
| (a) let cycles leak, and say it in `FOGU_MEMCHECK` | no program stops, but a server that makes them grows until it ends: 1,000,000 small cycles take 291 MB, against 15 MB | nothing |
| (b) refuse, when it runs, the write that closes a cycle | every program that makes one, as parents and children do; and each write would have to walk what the value leads to | no cycle |
| (c) refuse when it compiles | an `any` has no type that tells, so it would refuse every write of an older `any` | no cycle |
| (d) weak references: `weak(x)`, in 0.9.3 | nothing; but a program that does not use them still makes cycles | with `--no-collector`, which refuses the others when they compile |
| (e) an `any` with one owner, and copies | `let b = a` would not be the same object any more, which is what an `any` is for | no cycle, no counting |
| (f) free all at the end of a task | a value goes from a task to another; and the main loop of a server never ends | only that it ends |
| (g) leave it out where no cycle can be made | nothing | the same as with the collector |

0.9.3 does (g) and (d). In Rust a cycle of `Rc` leaks, and `Weak` is how to avoid it; in Swift it is the same with `weak`. Python counts references and has a collector for cycles, as Fogu for these programs.

To remove it for all programs, the compiler would have to refuse, always, the writes that `cycles` finds. That breaks programs that work, such as `a.me = a`. So in 0.9.3 it is a choice: `weak(x)` leads back without a cycle, and `fogu build --no-collector` refuses a program that would need the collector, with the first line that may make a cycle. A program that it accepts has no garbage collector, and that is certain, not measured. Without the option every program compiles as before.

## Not known

- How many programs of users have the collector. A module that keeps an `any` in a struct or a list that is in an `any` gives it to every program that imports it; `fogu:test` does.
- The gain on Linux and Windows. There the runtime also asked malloc the size of each block that was made and freed, only for the collector, in every program. It does not any more in a program without it; this was not measured.
- Whether the rule can say no more often: it does not follow which value goes where, only types.

## To keep it true

A new operation of the runtime that puts a value in an old one has to be in `STORING` or be a `set_*` that `cycles` knows. A new statement or expression that writes in a value has to be a `Part::Keep`.
