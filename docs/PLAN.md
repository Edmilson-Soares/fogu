# Fogu v0.9: plan

Status: **M1** (`docs/M1.md`) and **M2 partial** (`docs/M2.md`, `Box<T>` missing). M1 and M2 validated on Linux and macOS. The reference is now `SPECIFICATION.md`: **no GC**, with ownership; whatever here talks about GC is outdated.

## Goal

A professional compiler with Fogu 0.8's syntax (`../fogulang/lang/docs/grammar.md`), static typing with inference and native executables.

## Decisions

| Topic | Decision |
|---|---|
| Syntax | Fogu 0.8's |
| Semantics | static with inference; run-time behavior follows Fogu 0.8 (messages, truthiness, `print` format) |
| Base | Fogu IR, its passes and the LLVM backend, with a new frontend (`docs/ARCHITECTURE.md`) |
| Backend | official LLVM 19.1.7, installed in `.toolchain/` |
| Builds | Bazel (requested as "blaze"), on top of Cargo |
| Platforms | macOS and Linux, x86_64 and arm64; x86_64 is tested here (Linux in the Lima VM `ubuntu`), arm64 only in GitHub Actions |

## Language

- Program: `fn main() { ... }`, only in the entry file; the top level of a file only has declarations (`docs/M5.md`). Unlike Fogu 0.8, there are no top-level statements.
- Types: `int`, `float`, `bool`, `str`, `duration`, sized (`int8` … `uint64`, `float32`), `nil`, `T?`, unions, `any`.
- Compound: `list<T>`, `map<K, V>`, tuples, ranges, `struct` with methods and `embed`, `interface`, generics, functions and closures.
- Control: `if`, `while`, `loop`, `for in`, `match`, `defer`, `break`, `continue`.
- Errors as values: `error`, `?`, destructuring, `?.`, `??`.
- Concurrency: `fg f()` launches a task, with `chan`, `select`, `timeout` and deadlock detection.
- Modules: `import` / `export` between files; packages from git, archives and folders (`docs/PACKAGES.md`).

## Standard library

Nothing is global beyond the built-in functions (`print`, `len`, `typeof` and the conversions). Each module is imported, with Fogu 0.8's syntax:

```
import std from "fogu:std"
import sync from "fogu:sync"
import { Mutex } from "fogu:sync"
```

Without the `import`, the name does not exist. Names use `fogu:` (like `fogu:`), never `fogu.`.

| Module | Content |
|---|---|
| `fogu:std` | gathers the base modules |
| `fogu:sync` | the same style and API as `fogu:sync`: `Mutex`, `WaitGroup`, `Once`, `Atomic`, `Semaphore` |
| `fogu:io` | files, directories, paths (fs, path), processes, environment |
| `fogu:net` | TCP and UDP (client and server), integrated into the scheduler |
| `fogu:stream` | read and write streams with backpressure, common to files, sockets, HTTP and gRPC |
| `fogu:http` | server and client: HTTP/1.1 **done**, also with TLS (`fogu:tls`); HTTP/2 to do |
| `fogu:protobuff` | Protocol Buffers (proto3): encoding, decoding and Fogu code generation from `.proto` |
| `fogu:grpc` | server and client: unary and streaming in both directions, deadlines, cancellation, statuses |
| `fogu:cli` | the same style and API as `fogu:cli`: prompts (`input`, `password`, `confirm`, `select`, `multiSelect`), colors and styles, terminal, spinners and bars, tables, arguments (needs lists, structs and errors, M3; and modules, M5) |
| `fogu:events` | `EventEmitter`: `on`, `once`, `off`, `emit`: **done** (`docs/STDLIB.md`), with text as the data; data of any type, and the connection to streams, channels, HTTP and the other modules, need `any` or generics |
| `fogu:sqlx` | SQL databases like `fogu:sql`: SQLite, PostgreSQL and MySQL/MariaDB by URL (see below) |
| `fogu:math` | **done** (`docs/STDLIB.md`) |
| `fogu:time`, `fogu:json` | like the equivalent `fogu:*` |

### Security and other modules

Requested: `ssh`, `tls`, `password`, `oidc`, `jwt` and others. The API follows the module of Fogu 0.8 with the same name; `fogu:oidc` has none there. In the order in which each one becomes possible:

| Module | Content | Needs |
|---|---|---|
| `fogu:crypto` | SHA-2, HMAC, random bytes, hexadecimal and Base64, comparison in constant time | nothing: first, because the others use it |
| `fogu:password` | Argon2id: hash and verify | `fogu:crypto` |
| `fogu:jwt` | create and verify; HS256 first, then RS256, ES256 and EdDSA with key sets (JWKS) | `fogu:crypto`, `fogu:json`, `fogu:time`; the public keys, a library |
| `fogu:log`, `fogu:csv`, `fogu:toml`, `fogu:regex` | like the equivalent `fogu:*` | nothing |
| `fogu:tls` | client and server over `fogu:net`, with the certificates of the system | `fogu:net` with bytes, a library |
| `fogu:http` with HTTPS, `fogu:websocket`, `fogu:mail` | like the equivalent `fogu:*` | `fogu:tls` |
| `fogu:oidc` | OpenID Connect client: discovery, code flow with PKCE, verification of the ID token | HTTPS, `fogu:jwt` with public keys |
| `fogu:ssh` | commands, files (SFTP) and tunnels, with keys and `known_hosts` | `fogu:net` with bytes, a library |

- Protocols and public-key algorithms are not written here: they come from audited libraries.
- These libraries link native code in the way that `link` already does for projects (`docs/PACKAGES.md`).
- A value of bytes is needed before `fogu:tls` and `fogu:ssh`: today the data of `fogu:net` is text.

### `fogu:sqlx`

Request: like `fogu:sql`, which uses SQLx and chooses the engine by the URL scheme.

```
import sqlx from "fogu:sqlx"

fn main() {
    const db = sqlx.open("sqlite://shop.db")?
    db.exec("CREATE TABLE IF NOT EXISTS t (id INTEGER PRIMARY KEY, name TEXT)")?
    db.run("INSERT INTO t (name) VALUES (?)", ["Fogu"])?      // affected rows
    for row in db.query("SELECT * FROM t WHERE id > ?", [0])? { print(row.text("name")) }
    const one = db.one("SELECT * FROM t WHERE name = ?", ["Fogu"])?   // row or nil
    db.begin()?
    db.commit()?        // or db.rollback()?
    db.close()
}
```

- Same operations: `open`, `exec`, `run`, `query`, `one`, `begin`, `commit`, `rollback`, `close`, `driver`; parameters always `?`.
- Connection and query failures are `error` values.
- **Needs first:** modules (M5).
- **Rows (recommendation from the M4 review):** an opaque `Row` type with typed accessors that return the value and the error: `row.text("name"): (String?, error)`, `row.int("id"): (int?, error)`, `row.float(...)`, `row.bool(...)`. `nil` is SQL `NULL`; the `error` is a nonexistent column or incompatible type. Texts are copied: views over the row are left for when there is a lifetime model that can express them.
- **To be closed at the time:** conversion between SQL and Fogu types, prepared parameters of different types in a list, transactions and freeing of rows. Mapping to `struct` can come with generics (M6).
- **Integration:** the same library (SQLx) in a native Rust library, via FFI. Waits must yield to the M4 scheduler without blocking other tasks.

### The libraries are a set

Requirement: the modules work with each other through common contracts, defined **before** the first module that uses them. None invents its own.

| Contract | Used by |
|---|---|
| `Reader` / `Writer` / `Stream` (`fogu:stream`) | `io`, `net`, `http`, `grpc`, `cli`, processes |
| `EventEmitter` (`fogu:event`) | streams, `net`/`http`/`grpc` servers and clients |
| `chan<T>` channels (M4) | delivery between tasks; a stream and an emitter can be read as a channel |
| `Result<T, E>` errors and `?` (M3) | all |
| cancellation and deadlines | all that block |
| deterministic closing at end of scope (ownership) | files, sockets, streams, emitters |

Ownership: a channel **moves** the value; an `emit` **lends it** to the listeners, because there may be several. Integration is proven with tests that cross modules (for example, an HTTP body read as a stream and forwarded through a channel).

## Tools

`fogu run | build | build run | check | fmt | test`, and a VS Code extension (`editors/vscode`). `fmt` does not exist yet.

### Running and compiling

| Task | State |
|---|---|
| one `fogu` with the compiler and the runtime: `fogu run` in memory, with the JIT; `fogu build`; `fogu build run` | **done** in 0.5.0-beta.3 |
| LLVM through [Inkwell](https://github.com/TheDan64/inkwell), the only interface of `src/codegen` | **done** |
| `llvm-sys` directly | only for what Inkwell does not give, in a function of its own that says why, and from the one that Inkwell exports (`inkwell::llvm_sys`), so that there is a single version. Today it is one call: `LLVMAddSymbol`, for the JIT on Windows |
| keep the object code of `fogu run` between runs, by the hash of the sources, the options and the version | next: measure first, with a program of several modules |
| compile each function when it is called for the first time (ORC, lazy) | after that, if the start of large programs needs it; here `llvm-sys` may be necessary |
| the short forms of the CLI of Fogu 0.8: `fogu app.fg args`, `fogu .`, `fogu -e`, `fogu -p`, `#!/usr/bin/env fogu` | **done** in 0.5.0-beta.3 |
| `--watch`, the scripts of `fogu.json` (`fogu dev`) and `.env` | **done** |
| the others: `fogu doc`, a REPL | not started |

## Architecture of what is missing

- **IR:** add `f64`, pointers, indirect calls and checked arithmetic. SSA, GVN, SCCP and the verifiers come to cover them.
- **Runtime:** library linked into each executable, with a documented internal ABI (in M1 it is C; it moves to Rust in M2): `memory`, `string`, `error`, `task`, `channel`, `sync`, `io`, `net`, `platform/{linux,macos}`.

## Programs and compiler without dependencies

Request: as in Go, the executable of `fogu` and the programs that it makes need nothing installed.

| | State |
|---|---|
| Linux programs | **done** with `--target linux-x86_64`, `linux-arm64`, `linux-armv7` and `linux-armv6`: static, with musl |
| macOS programs | only `libSystem`, which is part of the system (Go does the same) |
| Windows programs | only DLLs of the system |
| `fogu build` without a C compiler | `fogu` brings the runtime and the modules already compiled for each target, the C library (musl, MinGW-w64) and a linker (`lld`, part of LLVM). Any system then builds for all |
| `fogu` on Linux | today it needs glibc 2.35; static, as its programs. `fogu run` with `link` loads a library, which a static program cannot do: there it builds and runs an executable |

A C compiler will only be needed for the C files of `link`.

## Several cores

Request: tasks on several cores (M:N), in the style of Fogu 0.8 and efficient for Fogu. The first part is **done**, with `FOGU_CORES` (`docs/M4.md`): the scheduler of each core, channels between cores, and the compiler choosing the tasks (`src/frontend/cores.rs`). Without the variable a program uses one core.

Sockets and `fogu:http` on every core are **done** too.

Missing, in this order: files and names without stopping a core; an option in the program or in `fogu.json`; deciding whether several cores become the default, which changes the order of what tasks print.

Fogu 0.8 has one interpreter, scheduler and reactor for each thread (`sync.Worker`), a task never leaves the thread where it started, and values cross as copies. Fogu keeps the first two and does not need the copies: a task already receives only copies or values that it owns, so it can start on any core with the same `fg f(x)`.

- **One scheduler for each core**, with its own tasks, timers and wait for the network. A task that has not started yet may go to a core without work; after it starts it stays there, so the state of the native modules (`TEXT`, `ITEMS`) belongs to a thread and needs no locks.
- **Shared:** channels and functions as values, with atomic counts, and a lock in each channel.
- **Global `let`:** the compiler knows which functions reach one. Their tasks stay on the main thread, as today; the others may go anywhere. No program has a data race, and none has to change.
- **One core:** a program without `fogu` pays nothing: the other threads start with the first task that may leave.

To measure before the design is closed:

| Question | Proof |
|---|---|
| a core without work while another has too much | tasks of very different lengths: total time against the ideal, and the slowest 1% |
| a task that computes and never waits | lateness of a 10 ms timer on the same core (Fogu 0.8: as long as the computation) |
| native calls that block: files, names, the input on Windows | a pool of threads against a call on the core |
| cost of atomic counts and locks | `bench/` and channels with one core: at most 5% slower than today |
| cancelling, signals and the end of `main` with tasks on other cores | programs in `tests/`, with the check of leaks and ThreadSanitizer |

`fogu:http` does not show any of this in its API: the same program uses one core or all of them.

## Platforms that Fogu 0.8 has and Fogu does not

| Platform | What is missing |
|---|---|
| Windows x86 (32-bit) and arm64 | x86_64 is done (fibers, MinGW-w64 or clang to link); the others need an LLVM and a machine to test them |
| Linux armv7 and armv6 | programs **done** (`--target linux-armv7`, `linux-armv6`), tested with QEMU; not yet on a real Raspberry Pi. `fogu` itself needs a 32-bit LLVM |

## Open decisions

To be closed before the indicated milestone.

| Decision | Proposal | Before |
|---|---|---|
| Numeric representation | `int` = i64, `float` = f64, no implicit conversions, overflow is an error (**applied in M1**); `duration` in nanoseconds | closed in M1, `duration` in M4 |
| Memory model | no GC: ownership and borrowing (rules to be formalized) | M2 |
| Errors and optionals | **decided:** as in Fogu 0.8 (`return v, err`, `const v, err = f()`, `?`), with a separate `T?` for absence; there is no `Result<T, E>` | M3 |
| Concurrency | **decided and applied** (`docs/M4.md`): cooperative tasks on one thread, the program ends with `main`, no borrows between tasks; cancellation is left to M5 | M4 |
| TLS and HTTP/2 | TLS **decided and applied** (`docs/STDLIB.md`): `rustls` with `ring`, so that programs still depend on nothing; HTTP/2 with a library in Rust | M7 |

## Milestones

Each milestone closes with tests in JIT and native, on macOS and Linux, comparing the output with that of `fogu` on the common programs, and with the IR verifiers updated.

| Milestone | Delivery |
|---|---|
| M0 | LLVM 19, macOS and Linux, v0.4 regression |
| M1 | `int`, `float`, `str`, `print`, templates, `for`, ranges, inference, numeric semantics (`docs/M1.md`) |
| M2 | runtime ABI, strings, memory model |
| M3 | `list`, `map`, `struct`, tuples, optionals, unions, errors, `match`, `defer`, closures |
| M4 | scheduler, `fg f()`, channels, `select`, `timeout` |
| M5 | `import`/`export`, `fogu:sync`, `fogu:io`, `fogu:net`, `fogu:time`, `fogu:math`, `fogu:json`, `fogu:sqlx` |
| M6 | interfaces, generics, `any`, `check`, `fmt`, `test`, Bazel, VS Code, packages |
| M7 | `fogu:stream`, `fogu:event`, `fogu:http`, `fogu:protobuff`, `fogu:grpc` |

### Order within M7

| Module | Needs |
|---|---|
| `fogu:stream` | interfaces and generics (M6), channels (M4), `[u8]` and ownership (M2, M3) |
| `fogu:protobuff` | structs, lists, maps (M3), modules (M5) |
| `fogu:http` | `fogu:net` (M5), `fogu:stream`, HTTP/2 |
| `fogu:grpc` | `fogu:http` (HTTP/2) and `fogu:protobuff` |

### HTTP/2: to close before M7

A library in Rust over the connections of `fogu:net`, with the protocol chosen by ALPN. Still to close:

1. Library versions and update policy.
2. Integration and dependency management on macOS and Linux.
3. FFI boundary, ownership and release of resources.
4. Interoperability and security tests.
