# Fogu: compiler architecture

```
            fogu (src/main.rs, src/driver)
                      |
  src/frontend    the language: text -> checked program
                      |
  src/ir          Fogu IR, its verifiers and its passes
                      |
  src/codegen     LLVM 19 via Inkwell
                      |
        JIT  or  object + library of crates/fogu-std -> native executable
```

| Path | Role |
|---|---|
| `src/frontend/` | the language, from text to Fogu IR (below) |
| `src/ir/` | Fogu IR (`mod.rs`), control-flow graph, verifiers, passes (`opt`, `ssa`, `sccp`, `gvn`) and metrics |
| `src/codegen/` | Fogu IR to LLVM IR (`llvm.rs`), the bodies of the internal `__fogu_*` helpers (`helpers.rs`), optimization, object files and JIT |
| `src/driver/` | the command line (`cli.rs`) and the order of the phases (`mod.rs`) |
| `src/types/` | the few types Fogu IR knows: `i32`, `i64`, `f64`, `bool`, `str`, unit |
| `src/diag.rs` | error messages with file, line and column |
| `crates/fogu-std` | in Rust: the runtime (`runtime/`: printing, text, lists, maps, errors, tasks and channels) and the native side of `fogu:*` (`base/`, `system/`, `network/`). It is linked into the compiler, for the JIT, and goes compiled for each target inside the compiler (`prebuilt/std.pack`, made by `scripts/std.sh`), for `fogu build` |

## Frontend

| File | Role |
|---|---|
| `lexer.rs`, `parser.rs`, `ast.rs` | text to tokens to AST; only declarations at the top level |
| `modules.rs` | finds `main`, reads the imported files, resolves names and joins everything in one program |
| `check.rs` | types: inference, specialization of functions by argument type, errors and optionals; produces the typed program |
| `own.rs` | ownership: moves, borrows and views |
| `lower.rs` | typed program to Fogu IR, including where each value is freed |
| `runtime.rs` | the boundary with `crates/fogu-std` |

The types of the language live in `check.rs`. By the time a program is in Fogu IR, sized integers are `i64` values with range checks, and structs, lists and maps are addresses handled by the runtime.

## Runtime

`crates/fogu-std` is compiled twice: as a Rust library linked into the compiler, for `fogu run` (JIT), and as a static library for each target, for `fogu build`. `scripts/std.sh` makes the second one and packs it into `prebuilt/std.pack`, which the compiler carries. The cryptography of TLS (`ring`) has C and assembly, so for the targets that the C compiler of the machine does not know the script needs `zig`. The linker then takes only the functions that the program uses. On macOS and Windows it would leave a part of TLS in every program, so for them there is a second library without it, which `fogu build` takes if `main` does not get to any function of `fogu:tls`. For WebAssembly the pack also has the C library, which Rust brings, and the runtime leaves out the tasks, the network, other programs and signals; `src/frontend/wasm.rs` refuses the programs that reach them (`docs/WASM.md`). `fogu build` still needs a C compiler (`cc`), but only to link; `fogu run` only with the `link` of `fogu.json`.

A map (`runtime/map.rs`) keeps its entries in the order they were added, and beside them an index in groups of eight, which are compared at once. The hash depends on numbers that only the process knows, so nobody outside can choose keys that fall in the same place. Whole numbers from 0 that are close to each other go straight to their place, with no hash.

The Rust of the repository is pinned: `rust.toolchain` in `MODULE.bazel` for Bazel, and `RUSTUP_TOOLCHAIN` in `.github/workflows/build.yml` and `windows.yml` for CI (now 1.100.0). Its standard library goes into the compiler and into every program, so `third_party/licenses` has its notices, and `scripts/licenses.py --check` fails if the three do not agree. To move to another Rust: change the three, run `python3 scripts/licenses.py --rust` with that rustc and its `rust-src` (and copy its COPYRIGHT, LICENSE-APACHE and LICENSE-MIT into `third_party/licenses/rust-<version>`, with their lines in `SOURCES`), then `python3 scripts/licenses.py`.

A program also leaves behind what it does not use of the standard modules written in Fogu: `modules.rs` follows the names from the program and drops the other declarations, with their top-level variables. `s.upper()` and the other methods of text and lists are functions of `std/prelude.fg`, which is loaded only if one of those names appears.

## Editors

A program with errors in several functions shows the first one of each, at most 20: `check.rs` stops at an error, and then checks the functions whose parameters all have a type as if that one was right. A function with a parameter without a type is only checked where it is called. `fogu check --json` prints the first error, and with `--types` also the names of the file where they are used, with the types that the checker found: those before an error are there too. `fogu modules` prints the source of the standard modules. With both, the VS Code extension (`editors/vscode/src/types.ts`) knows what can come after a dot, so it always describes the installed version.

`fogu check --effects` (`src/frontend/effects.rs`, `docs/EFFECTS.md`) reads the typed tree after all the checks, and nothing else does: a compilation never runs it. A new `extern fn fogu_*` of a standard module needs a line in its table `NATIVE`, or `cargo test --lib` fails.

## Tests

| | |
|---|---|
| `tests/m1` to `tests/m5` | programs of each milestone, in JIT and native, with several pass configurations, checking output and memory; and programs the compiler has to refuse |
| `tests/any` | programs with values of any type, whose output is that of Fogu 0.8.9 |
| unit tests | inside `src/` |
| `tests/m3/loops.py`, `scripts/fuzz.py`, `scripts/arith.py` | programs made at random, which have to do the same with and without optimization |
| `examples/`, `bench/programs/` | programs with a known result; `bench/` also measures the compiler |

The phases and what each one guarantees are in `PIPELINE.md`.
