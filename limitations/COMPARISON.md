# Fôgu beside Rust and C

What each language promises, and what the cases of this folder show. "Tried" means that a case has the program in the three languages, and `check.py` runs it. The rest comes from the documents of each language and was not measured here. It is about Fôgu 0.9; where 0.9.2 and the branch of 0.9.3 differ, it says so.

## Architecture

| | Fôgu | Rust | C |
|---|---|---|---|
| Form | compiler of its own over LLVM, with a runtime (tasks, texts, lists, maps, network) that goes into the executable when the program uses it | compiler over LLVM; the runtime is small, and tasks come from a library | many compilers; almost no runtime |
| What an executable needs | nothing else on Linux with `zig` (the C library goes inside); the libraries of the system on macOS and Windows | the same, with a musl target | the same |
| The same program in memory, without a separate build | yes, and with the same result (`diagnostics/same-in-every-mode`) | no | no |
| Specification | documents and tests of one implementation | a reference and a partial specification; one main implementation | an ISO standard and several implementations |
| Age and use | new; no large program in production is known | since 2015, in kernels and browsers | since 1972, almost everywhere |

The last two rows are the largest difference, and no case can change them: a defect of Fôgu has had few people to find it. L006 to L009 are four ways to read freed memory in safe code of 0.9.2, all found by this folder.

## Guarantees of memory

| | Fôgu | Rust | C |
|---|---|---|---|
| Who frees | the owner, when its scope ends | the owner, when its scope ends | the program |
| Use after free | refused by the compiler. **0.9.2 has holes** (L006–L009); they are corrected on the branch of 0.9.3 | refused by the compiler; the known holes are defects in the list of `rustc` | undefined |
| Index out of bounds | the program ends (L002) | the program ends | undefined |
| Overflow of an integer | the program ends, always (`values/arithmetic`) | ends in debug; wraps in release, unless it is asked for | undefined with a sign, wraps without |
| Borrow of two fields of one struct | refused: the borrow covers the whole struct | accepted | no rule |
| Borrow that is over | sometimes still refuses (`memory/borrow-that-is-over`) | accepted | no rule |
| Memory that is never freed | a channel that holds itself (`memory/channel-cycle`) | a cycle of `Arc`, tried: the same | whatever is forgotten |
| Files and connections | stay open unless `close` is called (`outside/descriptors-left-open`) | closed with their owner | stay open |
| Leaving the rules | `unsafe`, for C and pointers | `unsafe` | everything |

Fôgu has no lifetimes to write: a function that returns a reference says less than in Rust, and so the compiler refuses programs that Rust accepts. It is a choice for simpler code, paid in copies.

## Concurrency

| | Fôgu | Rust | C |
|---|---|---|---|
| Unit | light tasks, in the language; on one core, or on several with `--cores` | threads; tasks with `async` and a library | threads |
| Waiting for the network | stops the task and not the core, without `async` in the types | the same with `async`, which shows in the types | blocks, or written by hand with `epoll`/`kqueue` |
| Two tasks change the same value | what a program shares stays on the first core | refused by the types (`Send`, `Sync`) | undefined |
| Data races in the runtime itself | checked with ThreadSanitizer on some programs, not proved | checked by its community for years | — |
| Everyone waits for everyone | ends with an error (`tasks/deadlock-found`) | waits for ever | waits for ever |
| A computation without a pause | does not hold a time that ends on another core (L004, corrected on the branch) | the system interrupts it | the system interrupts it |
| A mutex after an early exit | stays locked without `defer` (`tasks/mutex-left-locked`) | freed by its guard | stays locked |
| The error of a task that nobody looks at | written once (L005, corrected on the branch) | lost, tried | nothing |
| Thousands of idle connections | each wait looks at all of them (`outside/idle-connections`) | `tokio`: only at those that are ready | with `epoll`/`kqueue`: the same |
| A slow function in C | holds its core (`outside/slow-c-call`) | the same, unless `spawn_blocking` is called | a thread |

Keeping shared values on the first core avoids the race and does not use the other cores: a program that shares much runs as with one.

## Compilation

| | Fôgu | Rust | C |
|---|---|---|---|
| Optimizer | LLVM | LLVM | LLVM, GCC and others |
| Unit | the whole program each time | crates, kept between builds | files, kept by a build system |
| Time against the size | grows with the square in two known forms (`diagnostics/compile-time-growth`) | near a straight line, tried | near a straight line, tried |
| Errors in one run | not all of them (`diagnostics/all-the-errors`) | all, tried | all, tried |
| Place of a fatal error at run time | not said (`diagnostics/place-of-a-fatal-error`) | file, line and column | only with a sanitizer |
| For another system | the runtime of every target is included; the linker is `zig`, or a C compiler for that system | the target and a linker have to be installed | a toolchain for each |

## Libraries

| | Fôgu | Rust | C |
|---|---|---|---|
| In the language | network, HTTP, TLS, JSON, cryptography, tests and more | collections, files, threads, TCP; no HTTP, JSON nor regular expressions | texts, files, mathematics |
| From others | packages by their address, few; C with `extern fn` | crates.io, very large | very large, without one place |
| What is inside | much of it is a Rust library with a Fôgu face: `rustls`, `regex`, RustCrypto | | |
| Promise | in 0.9.x functions keep name, types and meaning | since 1.0, for years | decades |

With the whole library in one place, a program starts sooner, and a defect in it waits for a new version of Fôgu.

## What follows

1. Fôgu is nearer to Rust than to C in what it promises, and nearer to C than to Rust in how much of that was tested by others.
2. Where Rust is better by design, the way is known and is in each case: resources with an owner, borrows by field, sockets registered in the system, places in fatal errors.
3. Where Fôgu is better in what was tried, it is small and real: overflow is always an error, a deadlock ends the program, an error of a task is not lost, waiting does not change the types.
4. Speed is not compared here, except where a case says so: measures of one machine are not a property.
