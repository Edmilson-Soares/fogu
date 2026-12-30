# Validation: what is checked, by what, and what is not

This page says, for each property that Fôgu claims, which tests check it and what no test checks. It is the page that `docs/RELEASE.md` points at for its conditions 1, 2, 3, 6 and 7.

Section 11 has the candidate of 0.9.0. The rest describes the branch `main` at commit `d5968e1` (2026-12-27), version 0.9.0-beta.1 on the way to beta.2: `main` with the pull requests #26 to #31. Every count was taken from that tree with `ls` and `grep`; where something could not be checked, it says **not verified**.

Ten scripts and two programs arrive in the repository together with this page: `scripts/same.py`, `guard.sh`, `leaks.sh`, `fuzz.py`, `flow.py`, `arith.py`, `err-modes.sh`, `repeat.sh`, `bench/cores.py` (with its 5 programs), `bench/sizes.py`, and the programs `bench/growth.fg` and `bench/slow_file.fg`. Section 10 has what they give with the code of this commit. Sections 8 and 9 have what some of them gave before, with older compilers: they are history.

## Three kinds of claim

They are kept apart in the whole page.

| Claim | What it means | What it does not mean |
|---|---|---|
| **Implemented** | the code is in the tree at the commit named | that it is right |
| **Tests pass** | a test that is named here checks it, and the suite ended well in a run that is named here | that the property holds for programs that no test has |
| **Evidence** | a result that can be repeated: the command, the commit of the compiler, the system and what came out, written in [Evidence](#evidence) | more than that one run on that one machine |

A number of tests is always written as "N cases tested". It is never a number of things "blocked" or "proved": 278 programs that the compiler refuses are 278 cases tested, not a proof that every wrong program is refused.

A failure, a timeout and a machine without resources are three different results, as `docs/RELEASE.md` says.

## 1. How to run each suite

All commands are run from the root of the repository. `FOGU` is the compiler to test; without it the scripts of `tests/` use `target/release/fogu`.

| Suite | Command | What it is |
|---|---|---|
| Everything, with Bazel (Linux, macOS) | `scripts/bazel.sh test //...` | 10 targets: the six suites of programs, the tests of the compiler, the unit tests of the compiler and of the runtime, and `handles` (the results of tasks between cores, without the compiler). Add `--nocache_test_results` to be sure that every one runs |
| Everything, with Cargo | `cargo test` | the unit tests of the compiler, `tests/m1.rs` to `tests/m5.rs` (each calls its `run.sh`) and `tests/compiler`. **Not** `tests/std`, and not the unit tests of `crates/` |
| One suite of programs | `FOGU=bin/fogu sh tests/m3/run.sh` | `m1` `m2` `m3` `m4` `m5` `any` `std` `testlib` |
| Unit tests of the compiler | `scripts/bazel.sh test //:unit_tests`, or `cargo test --lib` | 58 `#[test]` in `src/` |
| Unit tests of the runtime | `scripts/bazel.sh test //crates/fogu-std:unit_tests`, or `cargo test -p fogu-std` | 26 `#[test]` in `crates/fogu-std/src`, 3 of them only for some systems (`network/roots.rs`), and 1 in each of `handles.rs` and `channels.rs` of `crates/fogu-std/tests` |
| Tests of the compiler | `scripts/bazel.sh test //:compiler_tests`, or `cargo test --test compiler` | 133 tests in the 12 files of `tests/compiler`: 113 functions with `#[test]`, and 20 that a macro of `lowering.rs` makes, one for each of its programs. On Windows 131: two are only for Unix |
| The examples | `scripts/smoke.sh [fogu]` | the 20 programs of `examples/`, in `run` and `build run`, both at `-O2` |
| `link` with Rust and C | `scripts/native.sh [fogu]` | `examples/native` in 4 modes, then `fogu test` |
| Programs for another system | `scripts/cross.sh build <target> <folder>`, then `scripts/cross.sh run <folder>` on that system | the programs of `tests/std` that the script names, each at `-O0` and `-O2` |
| `link` with Rust and C, for another system | `scripts/cross.sh native <target> <folder>`, then `scripts/cross.sh run-native <folder>` on that system | `examples/native` at `-O0` and `-O2` |
| Programs for WebAssembly | `scripts/wasm.sh [-O0 \| -O2] [m1 m3 ... \| file.fg]` | every program of `m1` to `m5`, `any` and `std` with `--target wasm32-wasi`, run by node: the same output, exit code and memory check, or refused when compiling for something that WebAssembly does not have. It lists the refused ones |
| The same failure in every mode | `FOGU=bin/fogu scripts/err-modes.sh [m1 m3 ...]` | section 3. Not in the CI |
| The same program in memory and as an executable | `scripts/same.py [--fogu bin/fogu] [program.fg]...` | exit code, output, errors and the files left behind, `fogu run` against executables at `-O0` and `-O2`. Not in the CI |
| Several cores, again and again | `scripts/repeat.sh [--times 20] [--limit 60] [program ...]` | 5 programs of `tests/m4`, each N times with each of 1 to 16 cores. It prints the commit, the system and the load, and keeps a timeout apart from a failure. Not in the CI |
| Races in the runtime | `scripts/tsan.sh [times]` | the parts in Rust, with ThreadSanitizer: first races made on purpose, and then `handles` and `channels` of `crates/fogu-std/tests` (section 13). It needs a nightly Rust. Not in the CI |
| Reads of freed memory | `FOGU=bin/fogu scripts/guard.sh [program.fg]...` | the programs of `tests/` that end well, with Guard Malloc (macOS) or valgrind (Linux). Not in the CI |
| Memory that nobody points to at the end | `FOGU=bin/fogu scripts/leaks.sh [program.fg]...` | the same programs with `leaks` (macOS) or valgrind (Linux). Not in the CI |
| Random programs about ownership | `scripts/fuzz.py [--fogu bin/fogu] --seed 1 --count 100 [--guard]` | each accepted program in 5 configurations, with the count of live values and, with `--guard`, guarded memory. Not in the CI |
| Random programs with tasks (since 0.9.3) | `scripts/states.py [--fogu bin/fogu] --seed 1 --count 120 [--self-test]` | what each program does, against every outcome that a model of the documents allows, in memory and as an executable, with 1, 2, 4 and 16 cores. Not in the CI |
| Random programs about one `T?` | `scripts/flow.py [--fogu bin/fogu] --seed 1 --count 200` | **does not run with the compiler of `main`**: section 6 |
| A struct with a field of each type, inside an `any` | `scripts/anyshapes.py <fogu> <folder> [6]` | every type that two constructors make: the compiler and the program end well at `-O0` and `-O2`, and nothing is left in memory. Not in the CI |
| Weak references | `scripts/weak.py <fogu> [--programs 60] [--seed 1] [--cycles]`; `tests/any/weak`, `tests/compiler/cycles.rs` | random programs against a model that counts here: each weak reference gives the value that it has to, or `nil` once it was freed, and nothing is left in memory. Not in the CI: the tests are |
| What `fogu check --effects` says, against what the programs do | `scripts/effects.py [--random 100] [--seed 1] [program.fg]...` | the programs of `tests/` that end well, or random ones, with the functions of the system that they call written down (`docs/EFFECTS.md`). Only macOS. Not in the CI |
| Integers at the edges of each type | `scripts/arith.py [--fogu bin/fogu] --seed 1 --count 60` | each operation in 3 forms, at `-O0` and `-O2`, against what Python gives. Not in the CI |
| VS Code extension | `cd editors/vscode && npm ci && npm test` | 26 tests in `test/*.test.ts`, without VS Code |
| VS Code extension, inside VS Code | `editors/vscode/test/e2e/run.sh` | 4 suites; needs VS Code and a built extension. Not in the CI |
| Benchmarks and sizes | `python3 bench/bench.py`, `bench/programs_bench.py`, `bench/scale.py`, `bench/deep.py`, `bench/cores.py [--runs 7]`, `bench/sizes.py program...` | section 4, condition 6. Not in the CI |

What the suites of programs hold (files `*.fg`; in `m5` each program is a folder with `main.fg`):

| Suite | Programs that run | Refused by the compiler (`cerr_*`) | End with an error (`err_*`) | Total |
|---|---|---|---|---|
| `tests/m1` | 6 | 0 | 16 (11 at run time; 5 are refused at compile time) | 22 |
| `tests/m2` | 9, and the 6 of `m1` again | 50 | 0 | 59 |
| `tests/m3` | 73 | 245 | 13 | 331 |
| `tests/m4` | 34 | 56 | 8 | 98 |
| `tests/m5` | 12 | 32 | 2 | 46 |
| `tests/any` | 33 | 12 | 45 | 90 |
| `tests/std` | 50 | 32 | 35 | 117 |
| | 217 | 427 | 119 | 763 |

`tests/testlib` has the files that `fogu test` runs, and `tests/regress6` has 303 cases of `any` and of its collector; the two are counted apart.

- A program that runs is run 6 times (4 in `tests/any`, and then its tasks with 2, 4 and 16 cores): `jit -O0`, `jit -O2`, `build run -O0`, `build run -O2`, `build run --gvn --sccp -O2` and `build run --no-opt -O0`. Each time the exit code must be 0 and the output equal to its `.out`; from `m2` on, `FOGU_MEMCHECK=1` must also report `fogu: 0 strings live`.
- A `cerr_*` program is compiled once (`jit`; in `std`, `check`): the exit code must be 1 and the text of its `.msg` must be in the errors. The line of the error is not compared. In `m3` and `m5` each line of the `.msg` must be there, and a `.msg` that is missing or empty is a failure.
- What is checked for `err_*` is different in each suite: the table is in section 3.

### What the CI runs, and where

`.github/workflows/build.yml` runs on each push to `main` and on each pull request; `release.yml` runs it again for a tag.

| Job | Machine | What it runs |
|---|---|---|
| `std` | ubuntu-24.04 | `scripts/std.sh --all`: the runtime for the 11 targets; the unit tests of `crates/std-pack`; `scripts/licenses.py --check` |
| `build` (4 jobs) | ubuntu-22.04 (x86_64), ubuntu-22.04-arm (arm64), macos-15-intel (x86_64), macos-15 (arm64) | `scripts/bazel.sh test //...` with Zig and Go required for `link`; `scripts/package.sh`; `scripts/native.sh`. On Linux, that the compiler needs no glibc newer than 2.35. On macOS arm64, programs for `x86_64-apple-darwin` are built and run |
| `windows / build` | windows-2022 | With Cargo, as Bazel is not set up there: `cargo build --release`; `scripts/smoke.sh` with gcc and with clang; `cargo test --release --no-fail-fast`; `tests/std/run.sh`; `scripts/native.sh` with gcc and with clang; the package |
| `wasm` | ubuntu-24.04 | `scripts/wasm.sh`, with the compiler of the `build` job of Linux x86_64 and node 24 |
| `cross` | ubuntu-24.04 | `scripts/cross.sh build` for `x86_64-pc-windows-gnu`, `aarch64-unknown-linux-gnu`, `armv7-unknown-linux-musleabihf` and `arm-unknown-linux-musleabihf`; `scripts/cross.sh native` for these and for `x86_64-unknown-linux-musl` (which it also runs) and `aarch64-unknown-linux-musl` |
| `cross-run` (4 jobs) | windows-2022; ubuntu-24.04-arm; ubuntu-24.04 with `qemu-arm -cpu cortex-a7`; ubuntu-24.04 with `qemu-arm -cpu arm1176` | `scripts/cross.sh run`: the output of each program is compared with its `.out`; `scripts/cross.sh run-native` |
| `vscode` | ubuntu-24.04 | `npm ci`, `npm run package`: types, the 26 tests, the build and the `.vsix` |

`install.yml` tries `install.sh` (ubuntu-22.04, ubuntu-24.04-arm, macos-15-intel) and `install.ps1` (windows-2022, with `powershell` and with `pwsh`) against the latest release. It runs only when one of those files changes, when a release is published, or by hand.

What follows from the files above:

- Linux and Windows are tested only in the CI. What is run by hand, as section 3, is run on one macOS x86_64 machine.
- The unit tests of `crates/fogu-std` do not run on Windows (`cargo test` there is only the compiler's package; the log of the run named in [Evidence](#evidence) shows it).
- `scripts/smoke.sh` runs on every system of the `build` jobs, with the compiler of the package (`scripts/package.sh` calls it), and on Windows also with each C compiler. The examples also run inside the tests of the compiler (`tests/compiler/integration.rs`).
- On 32-bit ARM only the programs of `scripts/cross.sh` run, under QEMU. No program of `m1` to `m5` runs for a target that is not the machine of the job.
- Bazel keeps results in a cache that the CI restores, and a target whose inputs did not change is not run again. In the run of `main` named in [Evidence](#evidence) 8 of the 10 targets were executed; the 2 of `crates/fogu-std` came from the cache, from the CI of a pull request with the same sources. The target `std` runs alone (`exclusive`), since it measures times.

## 2. Property → what checks it → what is not checked

"Run" below means the 6 modes of section 1. A path without a folder is in `tests/compiler`.

The column "Checked by" says that the tests are in the tree. That they pass is the CI run of [Evidence](#evidence): nothing in that column was run by hand for this page.

### The compiler

| Property | Checked by | Not checked |
|---|---|---|
| The lexer and the parser accept and refuse what the language says | `lexer.rs` (10 tests), `parser.rs` (16 tests) | No grammar is written down to compare with. No fuzzer that is guided by coverage |
| Whatever the source text, the compiler answers with a program or an error with a position: no panic, no hang | `robust.rs` (7 tests): 20 mutations of each file of `examples/` and `tests/m1`–`m4` (the test requires more than 200 files), 40 of each program of `tests/m5`, every prefix of one program, and limits for nesting and long expressions | The seeds are fixed, so each run tries the same texts. Only the front end and Fôgu's own passes are reached: the mutated programs are not given to LLVM and are not run. There is no `fuzz/` folder and no cargo-fuzz, libFuzzer or AFL target |
| The type rules: inference, no implicit conversion, constants, scopes, returns, calls, `main` | `check.rs` (17 tests); the 278 `cerr_*` programs; 5 `err_*` of `tests/m1` that are refused at compile time | No proof of soundness. A `cerr_*` test only looks for the message, once, in one mode. The compiler reports one error at a time, so each program tests one rule |
| Ownership, moves, views and references (`docs/M2.md`, `docs/M3.md`) | `tests/m2`: 51 programs refused and 9 that run; among the 132 refused of `tests/m3`, those about fields, elements, optionals and loops; `tests/m4`: `cerr_moved`, `cerr_moved_send`, `cerr_select_moved`, `cerr_borrow_param`; `tests/std`: `cerr_bytes_borrow`, `cerr_bytes_moved`, `cerr_keep_ref`, `cerr_callback_kept`, `cerr_temporary` | An accepted program is judged by its output and by the count of live values. No suite and no CI job runs a program with guarded memory, so in the CI a read of freed memory that does not change the output is not seen. `scripts/guard.sh` and `scripts/fuzz.py --guard` do it by hand, on macOS only (sections 8 and 9); the valgrind side of those scripts never ran. Pointers inside `unsafe` are not checked, by design |
| A program gives the same result in memory (`fogu run`) and as an executable, at every level of optimisation | Every program that runs, in the 6 modes (131 programs). `integration.rs`: the 20 examples and 6 programs of `bench/programs` in 11 configurations of passes, in memory and as executables. `gen.rs`: 200 random cases in memory and 200 as executables, each compared with an interpreter written in Rust for the test. `lowering.rs` (26 tests, 20 of them one small program each) | The random programs of the tests have only integers, variables, conditions, loops and function calls: no text, lists, structs, ownership or tasks. `scripts/fuzz.py` makes random programs with those, by hand (section 10: 61 and 22 ran). No test runs a program at `-O1` (one test only makes an object file with it), and `-O3` is only in 2 of the 11 configurations of the tests of the compiler. Known differences between modes are in section 3 |
| Fôgu's IR stays valid after each pass, and the passes keep the meaning | 26 unit tests in `src/ir` (`ssa` 10, `opt` 8, `cfg` 4, `sccp` 3, `gvn` 1); `ir.rs` (3 tests): random modules interpreted before and after the passes, and each kind of invalid IR that the verifier must refuse; `lowering.rs`: the verifiers accept every program in every configuration | The seeds are fixed. What LLVM does after Fôgu's IR is checked only by the results of the programs |

### Memory

| Property | Checked by | Not checked |
|---|---|---|
| A program that ends well has freed every value (`FOGU_MEMCHECK=1`) | Every program that runs in `m2` to `m5` and `std`, and the 6 of `m1` (run by `tests/m2/run.sh`): 131 programs × 6 modes must print `fogu: 0 strings live`. With several cores: see Tasks | The line says "strings", and the number is the count of values that are alive: one for each text, list, map, `bytes`, channel, struct and cell (`value` and `drop_value` in `crates/fogu-std/src/runtime/memory.rs`). It does **not** count the memory behind a value (the items of a list, the keys and values of a map, the data of `bytes`, the buffer of a channel), the stacks of tasks, or files and sockets. It is read once, at the end: memory that grows and is freed before the end is not seen. In a program that ends with tasks still alive the line is always 0 (`docs/M4.md`). A program that ends with an error frees nothing and is not counted. One leak that was corrected (261431a, section 5) was never seen by this count; `scripts/leaks.sh` sees that kind, by hand |
| No read of freed memory, no double free | Indirectly: the programs that the compiler refuses, and the results of the programs that run. By hand: `scripts/guard.sh` and `scripts/fuzz.py --guard` (sections 8 and 9) | In the CI no tool looks for it. By hand, only on macOS x86_64 |
| A text too large for the memory ends with `error: out of memory` | `tests/std`: `err_repeat_huge`, `err_pad_huge` | Lists, maps and the rest have no test for it. No test makes an allocation fail on purpose |

### Errors at run time

| Property | Checked by | Not checked |
|---|---|---|
| Integer overflow, division by zero and conversions out of range end the program with an error, at every width and at every level | `tests/m1`: 11 `err_*` at run time (`err_overflow`, `err_divzero`, `err_i8_neg`, `err_u64_pow`, …), in 6 modes; `gen.rs`: `arithmetic_and_conversions_of_sized_types_match_rust`, and the random cases that end in an error; `tests/m3/err_elem_range`; `tests/std`: `err_abs_min`, `err_factorial_overflow`, `err_floor_nan`, `err_int_text`; `parse` for text that comes from outside (`parseInt`, `parseFloat`) | `tests/m1/run.sh` compares the exit code and the output, not the message (there is no `.msg` in `m1`). `scripts/err-modes.sh` compares the messages between modes, and is not in the CI |
| An index out of bounds, a missing key, `pop` of an empty list and a wrong byte end the program with an error | `tests/m3`: `err_index`, `err_index_neg`, `err_neg_empty`, `err_neg_len`, `err_missing_key`, `err_pop_empty`; `tests/std`: `err_bytes_index`, `err_bytes_read`, `err_bytes_value` | `tests/m3/run.sh` runs an `err_*` once, with `jit`: the exit code, the `.out` and the `.msg` |
| An error at run time writes `error: <message>` and the exit code is 1, in every way of running | The 51 `err_*` programs, as the table of section 3 says for each suite; `integration.rs`: `errors_in_the_program_have_exit_code_1_and_a_position`; section 3 for the comparison between modes and cores | The message has no file and no line. The error ends the whole process, not only the task (section 6). Two programs differ between modes or cores (section 3) |

### Tasks, channels and cores

| Property | Checked by | Not checked |
|---|---|---|
| Tasks, channels, `select` and timers on one core | `tests/m4`: 33 programs that run, 48 refused, 8 that end with an error; among them `many` and `wait_queue`, with many tasks that wait on the same channel | Timers are checked on machines with other work: `late` and `late_deadline` discard the attempts where the machine paused |
| The result of a task (`const t = fg f()`, `<-t`) is received once, and an error that nobody receives is written once to `stderr` | `tests/m4`: `results`, `results_select`, `results_abandoned`, `results_cores`, `discard`, `written*`, `err_deadlock_results` and the `cerr_result_*`; `handles` in `crates/fogu-std/tests` | An error **at run time** (an index, a division) in a task ends the program: it is not a result |
| Reading files, looking up names and running programs do not stop the other tasks | `tests/m4`: `files`, `programs`, `globals` | The number of threads that wait has a limit: what happens past it was not measured here |
| A deadlock is reported, with exit code 1 | `tests/m4`: `err_deadlock`, `err_deadlock_tasks`, with `jit` and `build run -O2` on one core and with `jit` on 4 | Other core counts only in section 3 |
| The same results with several cores, and no leak | `tests/m4/run.sh`: `cores`, `deep_cores`, `results` and `results_cores`, built once, run 6 times with each of `FOGU_CORES=2, 3, 4, 8, 32` (30 runs each) with the count of live values; `shared` 5 times with 4 cores in memory; 6 `err_*` with 4 cores in memory. `tests/std/run.sh`: `net`, `http`, `tls`, `https`, `signal`, `json`, `bytes` and `binary` once with each of `FOGU_CORES=2, 4, 4, 4, 16`; `wake` 3 times with 4 cores. `dev.rs`: the option `--cores` | **The code made from `.fg` files never ran with a detector of races**; the parts of the runtime in Rust did, by hand (section 13). The other 28 programs that run in `tests/m4`, and every program of `m1`, `m2`, `m3` and `m5`, run only on one core. Nothing decides or changes the order in which the cores run: a run tries whatever order the machine gives it. The repetitions are few (1 to 6 for each count); `scripts/repeat.sh` makes more, by hand (section 10) |
| A program has no data race, because the compiler keeps on the first core every task that reaches what is shared (`src/frontend/cores.rs`) | The results of `tests/m4/shared`, `globals`, `cores` | `cores.rs` has no unit test of its own. Which case of the analysis each program reaches was **not verified** |
| A core that waits for a socket wakes at once when another core has work for it | `tests/std/wake`: the slowest 1% of 3000 round trips under 5 ms, 3 times | A time measured on a shared machine |

### The standard modules

Each row has the programs of `tests/std` (6 modes, with the count of live values) and the unit tests of the native side in `crates/fogu-std`.

| Module | Checked by | Not checked |
|---|---|---|
| Text and lists (methods of the language) | `text`, `lists`, `functions`; `cerr_text_method`, `cerr_sort_struct`, `cerr_each_changes`, `cerr_map_nothing` | |
| `bytes` | `bytes`, `binary`; 5 `cerr_bytes_*`; 3 `err_bytes_*`; 2 unit tests (`runtime/bytes.rs`) | |
| `fogu:math` | `math` (its expected output is what Fôgu 0.8 prints for the same program); `err_abs_min`, `err_clamp`, `err_factorial`, `err_factorial_overflow`, `err_floor_nan`, `err_mean_empty`, `err_random_int`; `cerr_int`, `cerr_text`, `cerr_private`, `cerr_unknown`; 1 unit test | |
| `fogu:io` (`fs`, `path`, `process`, `system`) | `io`, `process`, `path_names`, `utf8`; `err_io_exit`; `cerr_io_list`; unit test `windows_names` | A name that Windows reserves is refused only on Windows: on the other systems it is a name like any other |
| `fogu:json` | `json`; `err_json_push` | No fuzzing of the parser |
| `fogu:net` | `net` | Servers and clients are in the same program, on 127.0.0.1 |
| `fogu:http` | `http`, `https`, `http_problem`, `http_forge`, `http_input`, `http_status`; 10 unit tests (`network/http.rs`) | No fuzzing of the request parser. No test against another HTTP implementation. No test with many connections or for a long time (`scripts/wake_bench.fg` is for measuring by hand) |
| `fogu:tls` | `tls`, `tls_secrets` (with a text that must never be printed), `tls_system`; 2 + 3 unit tests (`network/tls.rs`, `network/roots.rs`) | Certificates are made for the tests (`tls.selfSigned`, and those of `tests/std/tls`). Whether `tls_system` talks to a server outside the machine was **not verified**. The cryptography itself is that of rustls and ring, and is not tested here |
| `fogu:signal`, `fogu:time` | `signal`, `time` | |
| `fogu:std` and the names of the modules | `std`, `names`; `cerr_reserved` | |
| `fogu:test` and `fogu test` | `fogu_test.rs` (4 tests) | |
| `fogu:crypto` (`randomBytes`) | `crypto`; 1 unit test | That the bytes are random is a promise of the system, and is not tested |

On other systems: the Windows job runs all of `tests/std`; for the cross targets only `math bytes io json net http tls https signal time` run, comparing the output only.

### Packages, tools and platforms

| Property | Checked by | Not checked |
|---|---|---|
| `fogu add`, `fogu install`, `fogu.lock`, the store. A package is compared with `fogu.lock` before it is compiled | `packages.rs` (22 tests, with git repositories in a local folder), among them `a_package_that_changed_is_never_compiled`, `the_store_is_not_believed_by_itself`, `what_is_compiled_is_what_was_verified`, `the_store_and_the_lock_are_verified` and `the_lock_of_0_8`; unit tests in `src/driver` | No test uses the network or a real server of packages |
| `link`: code in C, Rust, Zig and Go | `packages.rs`: `links_c`, `links_c_without_tls_that_is_not_used`, `links_the_c_of_a_package_if_the_project_allows_it`, `links_zig_and_go` (the CI fails without Zig and Go); `scripts/native.sh` | |
| Projects, `fogu new`, `--compile`, `.env`, scripts, `--watch`, the command line | `project.rs` (6), `dev.rs` (5), `integration.rs` (11) | |
| Programs for another system (`--target`) | `project.rs`: `targets` makes an object file for 8 targets and looks at its first bytes; the CI jobs `cross` and `cross-run`: 10 programs × 2 levels for Windows (built on Linux with MinGW, run on windows-2022), Linux arm64, ARMv7 and ARMv6 (QEMU); macOS arm64 → x86_64 | Only the output is compared: no count of live values, no errors. For the static targets of 64-bit Linux (`x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`) no job runs the programs of `tests/std`: `fogu --compile` uses those targets on Linux, in tests of `project.rs`, and how much of a program those tests run was **not verified**. 32-bit ARM never ran on a real board in the CI. Windows on ARM and 32-bit Windows are not supported |
| The compiler on Windows | The job `windows / build`: the unit tests of the compiler, `m1` to `m5`, the tests of the compiler, `tests/std`, the examples and `link`, with gcc and with clang | Bazel does not run there. The unit tests of the runtime do not run there |
| The installers | `install.yml` | Only against a published release, and only when it runs (section 1) |
| The VS Code extension | 26 tests without VS Code (`core.test.ts` 12, `types.test.ts` 12, `perf.test.ts` 2), in the CI on Linux | The 4 suites inside VS Code (`test/e2e`) are run by hand; the script looks for VS Code where macOS has it. Never run on Windows or Linux by the CI |
| The notices of the code of others go with the executables | `scripts/licenses.py --check` in the job `std` | |

### What no test does

- No fuzzing guided by coverage, of the compiler or of any parser of the standard library. `scripts/fuzz.py` makes random programs from a seed, by hand.
- No detector of races in the CI, nor on the code made from `.fg` files: only the parts of the runtime in Rust, by hand, on macOS (section 13). No AddressSanitizer. Guarded memory and the search for leaks are scripts that are run by hand on macOS (`scripts/guard.sh`, `scripts/leaks.sh`), not jobs of the CI; on Linux they would use valgrind, and that never ran.
- No real limit of memory: macOS ignores `ulimit -v`, and nothing was tried on Linux.
- No test that makes an allocation, a file or a socket fail on purpose.
- No run that lasts hours, and no test with thousands of connections.
- No benchmark in the CI, and no check that a change did not make programs slower.

## 3. The same failure in every way of running

A failure should have the same message and the same exit code in memory and as an executable, at `-O0` and at `-O2`, and with one core or several. The suites check part of that:

| Suite | `err_*` | Modes that its `run.sh` runs | What it compares |
|---|---|---|---|
| `m1` | 16 | the 6 modes | exit code 1 and the output; not the message |
| `m2` | 0 | — | it skips the `err_*` of `m1` |
| `m3` | 11 | `jit` | exit code 1, the output and the `.msg`, if they are there |
| `m4` | 8 | `jit`, `build run -O2`; 6 of them also `jit` with `FOGU_CORES=4` | exit code 1; a line of the errors equal to the `.msg`; for `err_stack_print`, a line of the output |
| `m5` | 1 | `jit -O0`, `build run -O2` | exit code 1, the output, and the `.msg` in the errors |
| `std` | 15 | `jit -O0`, `build run -O2` | exit code 1, and the `.msg` in the errors |

`scripts/err-modes.sh` does the rest. Each of the 51 programs runs 8 times: `jit -O0`, `jit -O2`, `build run -O0` and `build run -O2`, each with `FOGU_CORES=1` and with `FOGU_CORES=4`. The 8 runs must agree on the exit code, on every byte of the errors and on every byte of the output; the exit code must be 1, and the errors must have the text of the `.msg` if there is one. Nothing is taken out before comparing. A run that does not end in 60 seconds is a `TIMEOUT`, not a pass and not a difference. Two programs are in a list of known differences inside the script, each with its reason and with what is still compared; they still run their 8 times, their line (`KNOWN`) is printed on every run with the reason and with whether they differed this time, and one that differs in what is still compared is a `DIFF` like any other. The script takes the compiler from `FOGU`, and takes the suites as arguments, so that each part is short:

    FOGU=bin/fogu scripts/err-modes.sh m1
    FOGU=bin/fogu scripts/err-modes.sh m3 m4 m5 std

### Last run

2026-12-27, with the compiler and on the machine of section 10.

| Suite | Programs | Runs | OK | KNOWN | DIFF | WRONG | TIMEOUT |
|---|---|---|---|---|---|---|---|
| `m1` | 16 | 128 | 16 | 0 | 0 | 0 | 0 |
| `m3` | 11 | 88 | 11 | 0 | 0 | 0 | 0 |
| `m4` | 8 | 64 | 6 | 2 | 0 | 0 | 0 |
| `m5` | 1 | 8 | 1 | 0 | 0 | 0 | 0 |
| `std` | 15 | 120 | 15 | 0 | 0 | 0 | 0 |
| | 51 | 408 | 49 | 2 | 0 | 0 | 0 |

In the 49 programs that are OK, the message, the exit code and the output were the same in the 8 runs. The two others are the known differences below; both differed in this run, only in what is not compared.

### Known differences

**`tests/m4/err_stack`: with several cores the error may not be seen at all.** In the list: only the 4 runs with one core are compared, in everything. The program starts a task that overflows its stack, and `main` does not wait for it. On one core the task runs first: `error: stack overflow in a task`, exit code 1, every time. On several cores `main` goes on, prints `unreachable`, and ends; if it ends before the task overflows, the program has ended, with exit code 0 and no message. `docs/M4.md` says so ("wait for the tasks that matter"); it is a property of the language today, and the test was written for one core. The script shows it as a difference in the output (`unreachable` is printed only with several cores) and, in some runs, in the exit code and the errors. The same executables, 100 runs each:

| | `FOGU_CORES=1` | 2 | 4 | 8 |
|---|---|---|---|---|
| `-O0`: exit code 1 with the message | 100 | 5 | 24 | 0 |
| `-O0`: exit code 0, no message | 0 | 95 | 76 | 100 |
| `-O2`: exit code 1 with the message | 100 | 10 | 53 | 100 |
| `-O2`: exit code 0, no message | 0 | 90 | 47 | 0 |

How many of each depends on the machine and on what else it does: on 23 December the same line of `-O0` was 100, 13, 58 and 97. With one core it is always the first. No run ended in any other way.

`tests/m4/run.sh` runs this program only on one core. `err_stack_print`, where `main` waits for the task, gave the message and exit code 1 in its 8 runs.


**`tests/m4/err_stack_print`: how much is printed before the stack ends depends on the mode.** In the list: the 8 runs are compared in the exit code and in the errors, not in the output. The message and the exit code are the same in the 8 runs. The output is not: the program prints a line for each level of recursion, and the level where the 512 KB of a task's stack end depends on the size of each call, which is not the same code in every mode. Last level printed: 10909 with `-O0` (in memory and as an executable), 10910 with `jit -O2`, 16366 with `build run -O2`. The number of cores changes nothing. That `-O2` is not the same code in memory and in an executable is seen here; why was **not verified**.

Seen while preparing this page, outside the 51 programs:

- **A crash is reported in two ways.** When a program is ended by the system (a stack overflow in `main`, say), `fogu run` ends with the code of the signal (139) and writes nothing, since the program runs inside the compiler; `fogu build run` writes `program terminated by the system: signal: 11 (SIGSEGV)` and ends with 1.
- **A stack overflow in `main`** (not in a task) is not an error of Fôgu. `fogu run`: exit code 134, with a message of the Rust runtime (`thread 'main' has overflowed its stack`), and what was printed before is kept. `fogu build run`: `signal: 11 (SIGSEGV)`, exit code 1, and what was printed before and was still in the buffer is lost.
  Corrected in 0.9.3: `error: stack overflow`, exit code 1, and what was printed is kept, in memory and as an executable (`tests/m3/err_main_stack`, `limitations/cases/diagnostics/native-stack-overflow`).

Both are in the list of section 6, with their severity.

## 4. The conditions of `docs/RELEASE.md`

For each condition that points here: what is shown today, and what is not. Conditions 4 and 5 are seen in `docs/STDLIB.md` and in the `build` workflow.

### Condition 1: no known defect of ownership or memory

Shown today:

- 278 programs that must be refused are refused, and 131 programs end with no value alive, in the CI run of [Evidence](#evidence).
- By hand, on one macOS machine (section 10): 130 programs with guarded memory and 114 with `leaks`, 0 failures; random programs about ownership, 0 failures.
- Section 5 lists the defects of this kind that were found, with the commit that corrects each and the test that stays. **No critical defect is known to be open.**
- No use after free, double free, race or growing leak is known to be open.

Not shown:

- That there is no other. In the CI no tool looks for reads of freed memory, and nothing looks for races in the code made from `.fg` files (section 2).
- The memory of a server that runs for days, with connections that come and go. It was measured for a little over two hours (section 11).

### Condition 2: no wrong result, and the same result in memory and as an executable

Shown today:

- 131 programs give the output that is written down in 6 modes; 20 examples and 6 more programs in 11 configurations; 400 random cases agree with an interpreter (section 2).
- 49 of the 51 programs that end with an error give the same message, exit code and output in 8 ways of running (section 3).
- By hand (section 10): `scripts/same.py`, 196 programs, no difference in exit code, output, errors or files between `fogu run` and the executables at `-O0` and `-O2`; `scripts/arith.py`, 260 operations at the edges of 8 integer types, all as Python gives.

Not shown, or known to differ:

- The four differences of section 3: what is printed before a stack overflow in a task; an error in a task that `main` does not wait for, on several cores; how a crash is reported; a stack overflow in `main`.
- The right programs that are refused (section 6).
- The 8 programs that `scripts/same.py` leaves out, since what they print depends on the moment, the process, the port or the depth of the stack: `time`, `process`, `net`, `http`, `signal` and `io` of `tests/std`, `examples/http_api` and `tests/m4/err_stack_print`.
- Random programs with text, lists, structs or tasks: the tests have none; `scripts/fuzz.py` made 83 that ran, by hand (section 10).

### Condition 3: the tests of the runtime and of several cores pass, repeated, with 1 to 16 cores

Shown today:

- Every program runs with one core (the default), in every CI job.
- `tests/m4/run.sh` repeats 4 programs 6 times with each of 2, 3, 4, 8 and 32 cores, and a fifth 5 times with 4; `tests/std/run.sh` runs 8 programs with 2, 4 (3 times) and 16 cores, and `wake` 3 times with 4 (section 2). The CI runs each suite once for each of its 5 systems.
- `scripts/repeat.sh --times 5`: 5 programs with **each** count from 1 to 16 cores, 400 runs of 400 passed, with no timeout and no leak (section 10).

Not shown:

- **Real parallelism over 4 cores.** The machine of section 10 has 4 cores and 8 threads. Its runs with 9 to 16 try the order of events when there are more workers than the machine has; they do not try 16 cores at the same time.
- The other programs with several cores: 5 are repeated by the script; the rest is in section 2.
- A detector of races ran only on the parts in Rust, with two tests (section 13), and nothing decides the order of the cores.

### Condition 6: the benchmarks and the sizes of the executables can be repeated with a script

Shown today:

- The scripts are in `bench/`: `bench.py` (the passes and the time of a build), `programs_bench.py` with `measure.py` (the 6 programs of `bench/programs`), `scale.py` with `gen_scale.py` (the cost of a pass as the program grows), `deep.py` (long chains of values), `cores.py` (5 programs with 1, 2, 4 and 8 cores: best and median time, CPU time, peak memory, and the load of the machine beside each line) and `sizes.py` (what is inside an executable: its size, its sections, the code by origin and the libraries of the system that it needs). `scripts/wake_bench.fg` measures a server by hand.
- **Sizes: yes, for one executable at a time.** `bench/sizes.py` ran for this page (section 10).
- **Cores and tasks:** `bench/cores.py --runs 5` ran for this page (section 10), with 100,000 tasks in two of its programs.
- **The cost of B07:** `bench/growth.fg` (section 10).

Not shown:

- The times of section 10 are of one machine that also does other work: they are good to compare inside a table.
- `bench/sizes.py` does not build the program, and does not measure the time to start or the peak memory. The comparison with Fôgu 0.8.9 of section 8 (start time, peak memory, size with gzip) was made by hand around it.
- `bench/cores.py` prints the version, the system and the number of threads, not the commit: `fogu --version` has no commit in it.
- The three files of results in `bench/` say at their top that they are historical: they were measured with an earlier syntax that no longer exists. `bench/bench.py`, `programs_bench.py`, `scale.py` and `deep.py` run to their end (section 11).

### Condition 7: the known limits are published, with how serious each is

Shown today: section 6 of this page. The limits of each module are in `docs/STDLIB.md`, and those of the language in `docs/M1.md` to `docs/M5.md`.

Not shown: whether the site has the same list was **not verified** here (the site is in another repository).

## 5. Defects found and corrected

Only defects whose correction is in `main`, with the commit and the test that keeps each from coming back. Those corrected only on a branch that was never merged are in section 6, as open. The names B01 to B09 are those of an outside review of 0.9.0-beta.1.

Several were found on 16–17 December on a branch named `v09-validation`, and reached `main` as the same change with another hash. The commit in the table is the one of `main`; on that branch they were: 5e97013 (here 08a0895), 5d51040 (290e29e), 238073c (c453aea), 24451f7 (8b76fd2), 17fab11 (261431a) and 5878062 (c614183). 451d625 and 9c19035 are the same commit in both.

**Critical:** freed memory, a wrong result, or a crash without an error, in a program that the compiler accepts. **Serious:** memory that grows, a program that does not end, a result or a secret that is lost or shown, or a right program that is refused or does not build. **Minor:** the rest.

| | Defect | Cause | Commit | Test |
|---|---|---|---|---|
| Critical | A view of a checked `String?` read freed text: `if o != nil { let v: str = o  o = "x" + str(2)  print(v) }` | the borrow looked at the declared type, and did not know `String?` | 451d625 | `tests/m3/cerr_opt_view`, `cerr_opt_view_return`, `cerr_opt_view_ternary` |
| Critical | Freeing or copying a long chain of values overflowed the stack (fewer than 1,000,000 structs in `main`, 100,000 in a task) | the code that frees a value called itself for what was inside | 08a0895 | `tests/m4/deep_values`, `deep_resources`, `deep_cores` |
| Critical | After a loop that might not run, or that left with `break`, a `T?` was read as if the body had checked it: after `for i in 0..0 { s = "x" }`, `len(s)` read a `nil` (exit by a signal), and with `int?` it printed -1. The same with the error of a pair: `const p, e = f()  while c() { if e != nil { return } }  print(p.n)` | what the body knew was still believed after the loop | c453aea | `tests/m3/cerr_opt_for`, `cerr_opt_for_break`, `cerr_opt_for_continue`, `cerr_opt_for_int`, `cerr_opt_while_break`, `cerr_pair_loop`, `opt_loops` |
| Critical | `${s}` in a template, with `s` a `String?` that is `nil`, ended by a signal | templates did not look at the type | 8b76fd2 | `tests/m3/opt_template`, `cerr_template_opt`, `cerr_template_list` |
| Critical | `for x in g[i]`: a body that changed `i` went on in another list; a negative index was counted again from the end of a list that the body made longer | the index was evaluated again in each pass | fc36f0d, 33113b5 | `tests/m3/for_index` |
| Critical | **B01.** A field of type `list` or `map` without a default value was a null pointer, and `new Box().items.len()` ended by a signal | the value of a field without a default was zero for every type. A list or a map now starts empty; a `chan` or a `char` needs a value | 04a502d (#27) | `tests/m3/field_containers`, `field_paths`, `field_task`, `field_output_kept`, `cerr_field_*` |
| Critical | 32-bit ARM: `len(b)`, `b[i]` and `b[i] = v` of `bytes` read and wrote the wrong memory, and a program of five lines ended by a signal. Never in a release | the runtime kept the length and the capacity in the size of an address, and the code that the compiler makes in place of the call reads 64 bits | a5b54da | the runtime does not compile if the places differ (`crates/fogu-std/src/runtime/bytes.rs`, `list.rs`); `tests/std/bytes` in `scripts/cross.sh` |
| Critical | `n.next = n`, or a closure with `n` in a field, an element or a list of `n`, compiled and ended the program by a signal, without a message. 0.9.1 and 0.9.2 have it | the owner was looked at before its new value was made, which moved it away | 34d2b78 | `tests/m2/cerr_move_into_itself` |
| Serious | A function that went from the field of a struct in an `any` to one of another type ended the program: `this function was never given a value` | functions in the fields of these structs did not count as functions that come out of an `any` | 34d2b78 | `tests/any/function_between_structs` |
| Minor | A function that came out of an `any` with another type, kept by what it keeps, was never freed | its type is of no closure of the program, and was taken for one that keeps nothing | 34d2b78 | `tests/any/function_of_any_in_field` |
| Minor | The compiler ended with a panic when a method of an `any` gave a struct that nothing else puts in an `any` | those structs were not looked for | 34d2b78 | `tests/any/method_gives_struct` |
| Serious | **B03.** The result of a function that returns only `error` could be ignored, and the error was lost: `check(1)` as a statement | the rule looked only at functions that return a value and an error | 713a694 (#27) | `tests/m3/cerr_ignored_error*`, `cerr_error_unused*`, `error_only`, `error_discard`; `tests/m4/cerr_result_error_replaced` |
| Serious | **B06.** `fogu run` compiled a package of the store without comparing it with `fogu.lock`: a file changed after the install was run | the comparison was made only at the install | e90db27 and those after it (#28) | `a_package_that_changed_is_never_compiled`, `what_is_compiled_is_what_was_verified`, `the_store_is_not_believed_by_itself` (`tests/compiler/packages.rs`) |
| Serious | **B02.** `int("abc")` ends the program, and nothing gave an error instead: one request with a bad number ended a server | there was no function for text that comes from outside. `int` and `float` still end the program; `parseInt` and `parseFloat` give an error | 650be60 (#26) | `tests/std/parse`, `http_input`, `err_int_text` |
| Serious | **B05.** `fogu:http`: the text of an error decided whether the client saw it | any error whose text began with a status was taken as public. Section 6 has the decision | dcacebf, 616507a, aff5ad2 (#26), 705593b (#30) | `tests/std/http_problem`, `http_forge`, `http_status`; unit tests `seal`, `seal_room` |
| Serious | Many tasks that wait for the same channel: the time grew much faster than their number (20,000 in 61.6 s) | each value went through all who waited. Now 100,000 take less than 1 s on one core (section 10) | 7312db5 (#31) | `tests/m4/many`, with a limit of time since beta.2 (on beta.1 it is over it); `wait_queue`; unit test `timers` |
| Serious | Reading or writing a file stopped every task of the core until it ended: with a file that takes 1 s, another task that wakes every 5 ms made 0 steps, and now more than 100 | the call was made on the thread of the tasks. Now another thread waits for it. (Names and programs did not have this defect; they now use the same threads) | 91d2bc6 (#31) | `tests/m4/files` checks the results, and passes on beta.1 too: no suite sees this wait. `bench/slow_file.fg` does, by hand, on Linux and macOS |
| Serious | An error from a channel or from a function value could be used as if it had been checked | the rule of the unchecked error did not know those types | 42c9517 (#31) | `tests/m4/fallible`, `fallible_chan` and their `cerr_*` |
| Serious | `const r = &make()` never freed the temporary | an expression that the check did not know was accepted; now it is refused | 451d625 | `tests/m3/cerr_ref_temp_call` |
| Serious | A loop over a list whose body adds an element never ended | the loop also visited what its body added | eb17fd3 | `tests/m3/for_changes` |
| Serious | A task that started others and always found a value in its channel never gave them a turn: in `for i in 0..n { fg w(d, i)  t += <-d ?? 0 }` no task ended before `main`, and 20,000 kept 84 MB (now 1 MB). `loop { select { case v = <-d: return  default: {} } }` did not end on one core | starting a task, and taking `default`, never gave a turn | c614183 | `tests/m4/turns` |
| Serious | A `?` in an operation of a `select` lost a block of memory each time | the block was made before the operations were evaluated | 261431a | `tests/m4/select_try` runs that path; the loss itself is seen only with a tool of the system (`leaks`), which no suite runs |
| Serious | Keys could be chosen so that all fell in one place of a `map`, and stop a core | the hash had no secret start | 9c19035 | unit test `chosen_keys_spread` (`crates/fogu-std/src/runtime/map.rs`) |
| Serious | Timers that ended while their core was busy went on in the reverse order | not written in the commit | b5fe98f | `tests/m4/late`, `late_deadline` |
| Serious | `fogu:http`: `insecure` and `ca` of one call were also trusted at every host that a redirect led to | the options were set once for the chain of redirects | 4a441bb | `tests/std/https` |
| Serious | `fogu:http`: a redirect from https to http was followed without a word, and the request went again in clear text | no rule for the change of scheme | 44590f3 | `tests/std/https` |
| Serious | `fogu:tls`: an error could print a key, or the password of an address | a value that was not PEM was read as a file name and shown; the user and password were cut at the wrong place | 07f7118, 470e4b9 | `tests/std/tls_secrets`, with the text that must not appear |
| Serious | Windows, several cores: a core that waited for sockets was not woken by another, and a server fell from tens of thousands of requests a second to about 2100 | the wake-up of Windows did nothing | 0018b65 | `tests/std/wake` (945c408) |
| Serious | A program with more than 100 functions that call one another in a row, or more than 2000 in all, was refused: `error: too many function instances: annotate the parameter types`, also when every type was annotated | the limits, which are there for a function that calls itself with a new type each time, counted every function. Now that count is per function | 8ec77f4 (#34) | `programs_may_have_many_functions` in `tests/compiler/robust.rs`, with 900 in a row and 3000 in one program |
| Serious | **B07.** `+=` on text copied the whole text each time; `slice` counted characters from the start; `map.remove` moved everything after the key. The cost grew with the square of the size | a text did not know its size, nor a map that a key had gone. Now a `String` of 128 bytes or more keeps its size, its capacity and the last position that was looked for; a removed key leaves a hole, and the holes are closed together | 4173124, 7111ca0 (#35) | `tests/std/growth` and, with limits of time, `growth_time`; unit tests `appended_texts`, `positions_of_characters`, `texts_from_elsewhere`, `a_large_map_is_emptied`, `removed_keys_leave_the_others`, `keys_that_are_text`; the times are in section 10 |
| Serious | Windows, 4 cores: after a failed TLS handshake the client sometimes saw a reset instead of the alert of the server | the socket was closed right after the alert | 4a7d5ed | `tests/std/tls` with several cores, which failed at times before; no new test |
| Serious | No program with TLS linked for `windows-gnu` | a symbol that two objects share was made local | 2b3c430, d6e7f8f | unit test `the_names_of_a_comdat_stay_for_others` (`crates/std-pack`); the cross jobs link and run `tls` and `https` |
| Serious | A program with a Rust library in `link` did not link for 32-bit ARM (`multiple definition of rust_eh_personality`) | `std-pack` keeps the names of the runtime for itself, and did not know the 32-bit ELF, nor an object with more than about 65,000 sections, and said nothing | with the 16 modules | unit tests `elf_of_any_size`, `coff_with_many_sections`, `a_variable_is_never_shared` (`crates/std-pack`); `scripts/cross.sh native` for every target of Linux |
| Minor | A list, a struct or a channel in a template was an internal error of the compiler | templates did not look at the type | 8b76fd2 | `tests/m3/cerr_template_list`, `cerr_template_opt` |
| Serious | `make().err.message`, with the error inside a struct that no variable has, read memory that was already freed: 0.9.1 prints an empty text. `f().message` and `f().code` gave the right text and never freed the error, so a program that does it many times grows | the text of an error is inside it, and the compiler did not keep the error until the text was used | in 0.9.2 | `tests/m3/error_temporary` |
| Minor | `app.close()` of `fogu:http` came back before the port was free: to listen again at once in the same place could fail | the task that accepts connections still had it | in 0.9.2 | `tests/std/http_serve` |
| Minor | The test of a stack overflow inside `print` could pass without the error being seen: `main` did not wait for the task | the test | 290e29e | `tests/m4/err_stack_print` |
| Minor | A library of `link` brought TLS into every program on macOS and Windows (about 1.4 MB on macOS) | the question "does the program use TLS" was skipped | a15bddf | `links_c_without_tls_that_is_not_used` (`tests/compiler/packages.rs`) |
| Minor | `math.round` gave another result on Windows | the C library of the system | 21a8514 | unit test `round_is_exact` (`crates/fogu-std/src/base/math.rs`) |
| Minor | **B04.** `repeat` with a huge count ended inside the runtime, without the error `out of memory` | the size was not checked before the memory was asked for | 55a1236 (#26) | `tests/std/err_repeat_huge`, `err_pad_huge` |
| Minor | **B08.** `path.safeJoin` accepted the names that Windows reserves (`con.txt`) | it looked only for ways out of the folder | f487b5e, 51f4ada (#26) | `tests/std/path_names`; unit test `windows_names` |
| Minor | **B09.** `fs.readText` replaced bytes that are not UTF-8, without an error | the conversion that loses bytes was used | 91fb1bb (#26) | `tests/std/utf8` |
| Minor | `x != nil && f(&mut x)` was refused: `cannot borrow as '&mut' 'x' while it is borrowed` | what one side of `&&` or `\|\|` borrowed counted until the end of the statement | 1e5ead5 | `tests/m3/opt_lend_after`; `cerr_and_borrow_outer`, `cerr_and_borrow_same` and `cerr_and_moved` are still refused |
| Minor | After `if c != nil`, `c.name ?? "x"` was refused: `this value may be nil` | `??` forgot what was known of every variable on its left, not only of the one it is applied to | 1e5ead5 | `tests/m3/opt_lend_after`; `cerr_opt_field_coalesce` is still refused |

## 6. Open defects and known limits

At `d5968e1`. The severities are those of section 5; "Limit" is something the design does not do yet, and says so.

### Open defects

Each one was reproduced on 2026-12-27 with the compiler of section 10. None is serious or critical: the two serious ones of beta.2 are corrected (section 5).

| | Defect | State |
|---|---|---|
| Minor | `*o = v` with `o: &mut T?` is refused: `'*' needs a reference or a pointer, got String?`. Because of it `scripts/flow.py` cannot run: every program that it makes is refused | corrected only on the branch `v09-validation` (e12e55d **with** 1090ec0: the first alone let a function write `nil` through the reference while its caller still believed the check, which is critical; it was found in review and never released) |
| Minor | `cargo test --test compiler` without `--release` ends with a stack overflow on macOS x86_64, in `robust::long_expressions_inside_parentheses_fit_in_the_stack`: code without optimization uses more of the stack. The sources of 0.9.0 do the same. With `--release`, as the compiler is published, the 133 tests pass | open |
| Minor | In a loop over a map whose keys are `u8`, `i8` or `char`, an index that is calculated is refused: in `for v in m[1 + 1]`, write `m[u8(1 + 1)]` | open |
| Minor | A source file that is not UTF-8 is an error without a line: `stream did not contain valid UTF-8` | open |
| Minor | A function with very many variables is slow to compile: 20,000 in 2.2 s | open |
| Minor | A function with many variables that are given a second name (`let b = a`, of a list) is slow to check: 0.1 s with 100, 0.7 s with 200 and 6 s with 400, about 8 times for twice as many. 0.9.1 takes the same | open |
| Minor | `fogu:tls`: when the first connection of a client has to read the authorities of the system slowly, and the server gives less time than that to start TLS, the error is `the other side closed the connection before TLS started`, which does not say why. The client opens the connection first and reads the authorities after. The next connection is right, since they are kept. This is what `tests/std/tls` shows with guarded memory (section 10); no memory is misused | open |
| Minor | A stack overflow in `main` (not in a task) is not an error of Fôgu, and the two ways of running differ. `fogu run`: exit code 134 with a message of the Rust runtime (`thread 'main' has overflowed its stack`), and what was printed before is kept. `fogu build run`: `program terminated by the system: signal: 11 (SIGSEGV)`, exit code 1, and what was printed and still in the buffer is lost; the executable started by itself ends with 139 and no message. In a task the same overflow is an error of Fôgu with exit code 1. The program: `fn f(n: int): int { const l = [n] return f(n + 1) + l[0] }` | open |
| Minor | A program that the system ends is reported in two ways: `fogu run` ends with the code of the signal (139) and no message, because the program runs inside the compiler; `fogu build run` writes `program terminated by the system: signal: 11 (SIGSEGV)` and ends with 1 | open |

### B05: which errors a client of `fogu:http` may see

This is a decision, not a defect. **The text of an error never decides.** An answer shows the message of an error only if the program made it with `http.problem(status, message)`; every other error, whatever its text, is a 500 `{"error": "internal error"}`, and its text goes only to `stderr`.

- How the server knows: `http.problem` puts a seal in the text, an HMAC of the status and the message with a key that is new in each process and is never shown. An error that only looks like one (`error("404: users_secret")`, or a seal copied with another message) is internal. `tests/std/http_forge` tries them.
- What it does not protect: a program that writes something secret in `http.problem`, or answers with `err.message` itself.
- 0.9.2 gives errors a code, and `fogu:http` does not use it yet: the seal stays as it is, and a code never becomes a status by itself.

### Limits

| | Limit | Where it is said |
|---|---|---|
| Serious for a server | An error at run time (an index, a missing key, an overflow, a division by zero, a conversion) ends the whole process, not the task | `docs/M1.md`, `docs/M4.md` |
| Serious | With several cores, an error in a task that `main` does not wait for may never be seen: exit code 0 (section 3) | `docs/M4.md` |
| Minor | An error at run time does not say the file or the line | seen in every message of section 3 |
| Not investigated | `-O2` is not the same code in memory and in an executable: the same recursion reaches level 10910 with `fogu run -O2` and 16366 with `fogu build run -O2` before the 512 KB of a task's stack end (10909 with both at `-O0`). No different result is known to come from it | section 3 |
| Limit | A server with TLS under load: the pages that the allocator of the system keeps grew by about 14 KB for each million answers, with no end seen after 14 million, while what the program holds stayed the same (section 12). Only measured on macOS | here |
| Limit | A program that ends with an error frees nothing | `docs/M2.md` |
| Limit | Files and connections are not closed at the end of a scope | `docs/STDLIB.md` |
| Limit | A task cannot be ended from outside: `sync.Cancel` asks, and the task has to look | `docs/STDLIB.md` |
| Limit | Some errors that are not read are still accepted: one that an early `return` leaves behind, is copied, or is kept in a field. The 9 programs `tests/m3/limit_unchecked_*` record each case | `docs/M3.md` |
| Limit | `g += x` on a global text copies it all when `x` calls a function or waits, since `g` is read first and the call may change it. `slice` at random places of a long text that is not only ASCII walks from the nearest of the start, the end and the last place | here |
| Limit | At most 1000 functions that call one another in a row: `more than 1000 functions call each other in a row` | here |
| Limit | With one core, tasks that are all started before any ends have their memory at the same time: 100,000 take about 400 MB (section 10) | here |
| Limit | Tasks take turns: a loop that never waits keeps its core | `docs/M4.md` |
| Limit | A task stays on the core where it started. A task that reaches a global that changes, a file, a process, a signal or a C function stays on the first core, and nothing tells the programmer which tasks those are | `docs/M4.md` |
| Limit | With several cores the order of the lines that tasks print is not fixed | `docs/M4.md` |
| Limit | Pointers in `unsafe` are not checked | `docs/M2.md` |
| Limit | A reference does not leave the function where it is made: there are no lifetime annotations | `docs/M2.md` |
| Limit | The compiler reports one error at a time | `tests/compiler/check.rs`, `the_first_error_is_the_one_reported` |
| Limit | `fogu:http` has HTTP/2 only with TLS; the only answer that it sends in parts is `http.sse`; the headers of a message have up to 64 KB and 100 names. `fogu:tls` does not look at the `keyUsage` of a server certificate | `docs/STDLIB.md` |
| Limit | On 32-bit ARM, dates of files after January 2038 are wrong | `README.md` |
| Limit | The executables of a release are not signed: macOS blocks one that a browser downloaded | `README.md` |

No list of limits is complete: this one has what is known.

## 7. What entered `main` since 23 December

| Pull request | Merge | What it has |
|---|---|---|
| #26 | 4f64e20 | B02, B04, B05, B08, B09; `fogu:crypto` |
| #29 | e81443f | `tests/std/wake` measures again when the machine was late; the median has to be under the limit in every measure |
| #30 | 9c032e9 | the smaller findings of the review of `http.problem` |
| #31 | 0b294cb | many tasks that wait; files, names and programs on other threads; the results of tasks (`const t = fg f()`, `<-t`) |
| #27 | 4414a99 | B01, B03 |
| #28 | d5968e1 | B06 |

## 8. Runs of 16–17 December 2026

These runs were made in one night on a branch named `v09-validation`, before most of what section 5 lists was in `main`. They are kept as they were written down then. **They are evidence for the compilers named here, not for `main` of today:**

- The compiler called "final" had four changes that never reached `main`: `*o = v` through `&mut T?` (e12e55d with 1090ec0), more than 100 functions in a row (a1f69ea) and many tasks that wait on one channel (309ab15). The first is still an open defect (section 6), the second was corrected after beta.2 (section 5), and #31 corrects the third in another way. Every other change of that branch is in `main` with another hash (the list is at the top of section 5).
- "By hand" and "not in the repository" mean that the run cannot be repeated from this repository.
- 25a60f3 is a commit of that branch only: 1090ec0 with the expected output of one test.

**Where.** One machine: macOS 26.7.3 (25G342), x86_64, Intel i7-1068NG7 (4 cores, 8 threads), 32 GB, shared with other work: every time has its load beside it. Night of 16 to 17 December 2026.

**Compilers.** The first sha256 was written down cut.

| Name | Commit | sha256 of `bin/fogu` |
|---|---|---|
| base | 88eed48, 0.9.0-beta.1 before that work | `38766ad3…` |
| loops | 24451f7 | `a5e66dce308d4f5ef271accaa93c1c2b19126ceb9c225e731e6ad9ea3f9e2365` |
| final | 5878062 | `41a42099daa6d97cda2b55eed3499ea9239dc2790499f40119f208945bcc3583` |

### What passed

With the final compiler, unless it says another. "JIT" is `fogu run`.

| Area | What | How to repeat | Result |
|---|---|---|---|
| All the suites | unit tests, m1 to m5, std and compiler tests; m4 includes 2 to 32 cores, repeated | `scripts/bazel.sh test //...` | 8 of 8 pass (load 10 to 128) |
| `T?` through branches, loops and `&mut` | random programs with one read that nothing protects | `scripts/flow.py --seed 5000 --count 3000` | 294 end well, 2706 refused, 0 read a `nil` (25a60f3); seeds 9000 to 9499 on the final one, 0. Control: the compiler of e12e55d fails 13 of 300 |
| Ownership | random programs, JIT against executable, with Guard Malloc | `scripts/fuzz.py --guard --seed 7000 --count 40` | 22 ran, 18 refused, 0 differences. Earlier compilers: 92 ran in seeds 1–12, 100–159, 1000–1069 and 5000–5069, 0 differences |
| Views of text | 311 programs: source of the view × change × place | not in the repository; the cases that failed are tests | 76 right, 235 refused (451d625) |
| Freed memory | the programs of `tests/` with Guard Malloc | `scripts/guard.sh` | 78 programs, 0 failures. `deep_values` is too large for it |
| Lost memory | the same with `leaks` | `scripts/leaks.sh` | 74 programs, 0 failures. It skips those that end with live tasks |
| Long chains | 10,000 to 1,000,000 linked structs, freed and copied in `main` and in tasks, 1 and 4 cores | `bench/deep.py` | each freed once; 1,000,000 take 342 MB (5e97013) |
| Leaving halfway | `?` after a file was written, with half a struct, half a list, half the arguments, and in a `select` | `tests/m4/deep_resources.fg`, `tests/m4/select_try.fg` | nothing lost. A file or connection is not closed by its owner: section 6 |
| Damaged and extreme sources | 100,000 nested or repeated pieces; 750 mutants | `tests/compiler/robust.rs` has the smaller ones | always an error with a place, no crash and no hang (base), but see section 6 |
| Integers | the edges of 8 types: folded, named and at run time, -O0 and -O2, against Python | `scripts/arith.py --seed 2 --count 200` | 200 operations, 1200 runs, 0 bad |
| Memory against executable | exit code, output, errors and files of every program in `tests/` and `examples/`, -O0 and -O2, and signals | `scripts/same.py` | 138 programs, 0 differences. It leaves out those whose output depends on the time, the process or the port, and `err_stack_print`, where the depth depends on -O |
| Many tasks | 100,000 waiting on a channel; 100,000 on timers; 1, 2, 4 and 8 cores | `bench/cores.py` | none lost; the table of cores below |
| End with live tasks | 220 tasks alive when `main` ends, 100 runs for each of 1, 2, 4 and 16 cores | by hand | 400 of 400, exit 0 |
| Blocking calls | 40 tasks, each writes, reads, runs `sleep 0.2` and deletes; 1, 2, 4 and 16 cores | by hand | right; 0.4 to 1.1 s instead of 8 s |
| Deadlock | 50 blocked tasks, 1, 2, 4 and 16 cores | `tests/m4/err_deadlock*.fg` | reported every time |
| Error in a task, `main` waits | index and stack overflow, 1, 2, 4 and 16 cores | `tests/m4/err_stack*.fg` | 480 of 480: message and exit 1 |
| Little memory | `ulimit -n 12` with 16 cores; a request for too many bytes | by hand | an error and exit 1. macOS ignores `ulimit -v` |

Two rows need a word today. "All the suites" were 8 targets then; `main` has 9. And "Error in a task, `main` waits" names `err_stack*.fg`, but in `tests/m4/err_stack.fg` `main` does not wait: section 3 has what that program does with several cores.

### Cores

`bench/cores.py --runs 5`, executables of -O2, real time with the start of the process, load 26 to 46. With that load the numbers are only good to compare inside the table.

| Program | 1 core | 2 | 4 | 8 | Peak memory, MB |
|---|---|---|---|---|---|
| `hello`, best / median ms | 22 / 24 | 22 / 25 | 21 / 25 | 23 / 25 | 1, 1, 1, 1 |
| `split`, best / median ms | 1006 / 1629 | 734 / 817 | 462 / 526 | 340 / 355 | 1, 1, 1, 1 |
| `waiting`, best / median ms | 913 / 978 | 479 / 576 | 348 / 378 | 325 / 382 | 1, 1, 1, 1 |
| `many`, best / median ms | 1665 / 1957 | 133 / 139 | 175 / 185 | 262 / 295 | 398, 10, 46, 107 |
| `sleepers`, best / median ms | 1784 / 1898 | 1105 / 1181 | 774 / 910 | 879 / 929 | 397, 96, 161, 174 |

`many` gains more than the cores can give. With one core all the tasks exist before `main` goes on (398 MB); with several a task gets its memory only when a core takes it, and fewer exist at the same time (10 MB with 2). That is read from the code and fits the memory; it was not measured apart.

The rows of `many` and `sleepers` are of a compiler with 309ab15, which `main` does not have.

### An empty program

`print("hello")`, by `bench/sizes.py`. The 0.8 is 0.8.9, `fogu build --compile`, with a temporary home.

| | 0.8.9 | 0.9 (-O2) |
|---|---|---|
| Executable | 20,568,108 bytes | 390,608 bytes |
| With gzip | 8,040,023 | 168,508 |
| Needs | libSystem, libiconv, CoreFoundation, CoreServices, Security, SystemConfiguration | libSystem |
| Start to end, 40 runs, load 11 | best 21.8 ms, median 26.3 ms | best 10.0 ms, median 12.3 ms |
| Peak memory, 1 run | 5.2 MB | 0.6 MB |
| The compiler | 67,945,472 bytes | 71,045,664 bytes |
| sha256 of hello | `985f73f1236e0576…` | `1c84a1cae234d2ca…` |

The one of 0.8.9 is a fixed runtime of 20,567,896 bytes and 212 bytes of program. In the one of 0.9 the code is 241,216 bytes: Rust core 88,213, Rust std 60,038, gimli 43,393, rustc_demangle 17,531, addr2line 12,866, alloc 9,307, the runtime of Fôgu 8,407 and the program 2,016. gimli, addr2line and rustc_demangle are there for the backtraces of Rust.

### What that night left open, and what happened to it

| Then | Today |
|---|---|
| "No critical or serious defect is known to be open at 5878062" | Not true: a review of 0.9.0-beta.1 found more (sections 5 and 6) |
| A stack overflow in `main` of an executable: exit 139, no message, the buffer lost | Still so (section 6) |
| `x != nil && f(&mut x)` refused; a source that is not UTF-8 has no line; 20,000 variables are slow to compile | Still so (section 6) |
| A task stays on its core; nothing closes a connection by itself; the order of the lines of tasks | Still so (limits of section 6) |
| "These commits have not been through the CI" | Those that are in `main` have: the run of the CI in [Evidence](#evidence) is of `dd6a764` |
| The CI runs 8 programs on 32-bit ARM | 10 now (`tls` and `https` came with those modules), and still no test of `m1` to `m5` |
| Nothing by hand on Linux, on Windows or on ARM; no ThreadSanitizer; no real limit of memory; nothing that runs for hours | Still so (section 2) |
| `switch` was on another branch: run `scripts/flow.py` again when it arrives, with `switch` in it | `switch` is not in `main`, and `flow.py` does not run with `main` at all (section 9) |

## 9. The same scripts on 23 December 2026

The scripts of section 8 were run again for this page, by hand, each part in under five minutes. The compiler was the one of section 3 (the branch `v09-std-safety` at `8367142`, sha256 `4b3bbd6bb8e810ee5953aac4254415f03b4860c67a6acc1fbfdbfe419dbe0196`): **not `main`**, but `main` with pull request #26. The programs were those of `main` at `dd6a764`. Same machine as section 3, with a load of 5 to 78.

| Script | Command | Result | On 16–17 December |
|---|---|---|---|
| `scripts/arith.py` | `--seed 2 --count 200` | 200 operations, 0 bad | the same |
| `scripts/fuzz.py` | `--seed 7000 --count 40 --guard` | 22 ran (4 of them ended with an error of the program, as they should), 18 refused, 0 failures | the same counts |
| `scripts/flow.py` | `--seed 5000 --count 30` | **could not run**: 4 refused as expected, 26 refused for another reason, exit code 2. Its programs write through a `&mut T?`, which `main` refuses (section 6) | 3000 programs, 0 read a `nil`, with a compiler that had e12e55d and 1090ec0 |
| `scripts/guard.sh` | the programs of each suite, by name, in four parts | 85 programs that end well: 81 passed. `tests/m4/deep_values` says in its first line that it is not for this script. `tests/m4/deep_cores` had not ended after 40 seconds and was stopped: a timeout, not a failure and not a pass (the script has no limit of its own). `tests/std/https` failed once (`the other side closed the connection before TLS started`) and passed when run again. **`tests/std/tls` printed a wrong line in 4 runs of 4** (section 6); no read of freed memory was reported in any | 78 programs, 0 failures |
| `scripts/leaks.sh` | the same, in four parts | 74 programs, 0 failures (it skips those that end with live tasks) | 74 programs, 0 failures |
| `scripts/same.py` | the programs of `tests/` and `examples/` by name, in four parts, without those that the script itself leaves out | 138 programs, 0 differences. The 7 small programs that the script adds when it is called without arguments (signals among them) were **not run** | 138 programs, 0 differences, called without arguments |
| `bench/sizes.py` | on `print("hello")` built with `-O2` | 390,632 bytes, 168,426 with gzip; needs only `libSystem`. Code by origin, in bytes: Rust core 88,222, Rust std 60,054, gimli 43,402, rustc_demangle 17,534, addr2line 12,866, alloc 9,316, the runtime of Fôgu 8,311, the program 2,000 | 390,608 bytes |
| `bench/cores.py` | — | **exists, not rerun**: its programs `many` and `sleepers` have 100,000 tasks, and with this compiler 20,000 tasks of `many` took 61.6 seconds on one core (section 6) | the table of section 8 |
| `bench/deep.py`, `bench/bench.py`, `bench/programs_bench.py`, `bench/scale.py` | — | not rerun | `deep.py`: section 8 |

What these runs are not: none is of a compiler of `main`; none was on Linux or on Windows, where `guard.sh` and `leaks.sh` would use valgrind and have never run; and the two `--guard` runs see a read of freed memory only if the program does it in that run.

**Which of them can go in the CI.** `fuzz.py`, `same.py` and `arith.py` use only Python and end with an exit code: they should work on Linux, macOS and Windows, and have run only on macOS. `flow.py` too, when `main` accepts its programs. `guard.sh` and `leaks.sh` are for macOS and Linux. `scripts/err-modes.sh` needs only a shell. `bench/` is not for the CI: shared machines give no times. None of them is in the CI today.

## 10. The runs of 27 December 2026

**What was tested.** The compiler of commit `f420d5f`, built with `cargo build --release`; sha256 of the executable `e04ec07bb4c512d9a5f248360aa2ed74f1e094cee82bd8a0cded321e37625e1c`. That commit is of a branch where #31, #27 and #28 were put together before they were merged. Its tree is the same as that of `main` at `d5968e1`: `git diff f420d5f d5968e1` is empty.

**Where.** One machine: macOS 26.7.3, x86_64, Intel i7-1068NG7 (4 cores, 8 threads), 32 GB, with other work at the same time. Nothing of this section ran on Linux, on Windows or on ARM: there, the CI runs the suites (section 1), not these scripts.

| Script | Command | Result |
|---|---|---|
| `scripts/guard.sh` | without arguments | 130 programs with guarded memory, 0 failures. `tests/std/tls` failed in 2 of 5 more runs: see below |
| `scripts/leaks.sh` | without arguments | 114 programs, 0 failures. It skips those that end with live tasks |
| `scripts/fuzz.py` | `--seed 1 --count 100` | 61 ran (13 ended with an error of the program, as they should), 39 refused, 0 failures |
| `scripts/fuzz.py` | `--seed 7000 --count 40 --guard` | 22 ran (4 with an error), 18 refused, 0 failures |
| `scripts/arith.py` | `--seed 1 --count 60`; `--seed 2 --count 200` | 260 operations, 0 bad |
| `scripts/err-modes.sh` | without arguments | 51 programs, 408 runs: 49 OK, 2 KNOWN, 0 DIFF, 0 WRONG, 0 TIMEOUT (section 3) |
| `scripts/same.py` | without arguments | 196 programs, 0 differences |
| `scripts/repeat.sh` | `--times 5` | `cores`, `deep_cores`, `results`, `results_cores` and `shared`, each 5 times with each of 1 to 16 cores: 400 of 400, no timeout, no leak; load 4 |
| `scripts/flow.py` | — | **cannot run**: section 6, `*o = v` |
| `bench/bench.py`, `programs_bench.py`, `scale.py`, `deep.py` | — | not run |

**What `same.py` does not compare byte by byte.** `tests/std/http_problem` and `http_forge` print to `stderr` the seal of `http.problem`, whose key is new in each process. The first run of the script had 4 differences, all of them this seal. Now only its 64 digits are left out, only in those two programs and only in `stderr`; everything around them is compared. What the digits must be is checked apart: that there is a seal, that it has the right form, that a seal that is repeated in one run is repeated in the same places in the other, and that no seal is in two runs.

**`tests/std/tls` with guarded memory: the cause is known.** One line was sometimes `the other side closed the connection before TLS started` instead of the error of the certificate. It is time, not memory:

- the client opens the connection and only then reads the authorities of the system: about 0.4 s normally, about 4 s with guarded memory in a small program, on a machine with a load of 25 to 40, and more in the whole test. The server gives up after 10 s;
- with `SSL_CERT_FILE` and one certificate, which is read at once, the test passed 6 times of 6 with guarded memory;
- without guarded memory the same message comes when the server has `timeout = 1` and the client has `new tls.Options()`: the server says `timed out`, and the client says what the test shows.

It is an open minor defect (section 6).

### Cores

`bench/cores.py --runs 5`, executables of `-O2`, real time with the start of the process, load 4 to 6.

| Program | 1 core | 2 | 4 | 8 | Peak memory, MB |
|---|---|---|---|---|---|
| `hello`, best / median ms | 8 / 9 | 8 / 8 | 8 / 9 | 8 / 9 | 1, 1, 1, 1 |
| `split`, best / median ms | 605 / 606 | 310 / 314 | 171 / 173 | 159 / 159 | 1, 1, 1, 1 |
| `waiting`, best / median ms | 639 / 650 | 379 / 389 | 219 / 249 | 202 / 211 | 1, 1, 1, 1 |
| `many`, best / median ms | 941 / 947 | 122 / 127 | 102 / 104 | 106 / 110 | 398, 12, 37, 48 |
| `sleepers`, best / median ms | 1028 / 1055 | 480 / 489 | 438 / 444 | 432 / 448 | 399, 216, 238, 243 |

`many` and `sleepers` have 100,000 tasks each. From 4 to 8 there is almost nothing to gain, since the machine has 4 cores.

### B07: what grows with the square of the size

`fogu build -O2 bench/growth.fg -o growth && ./growth`.

With the code of beta.2, before the correction. The best of 3 runs, in ms, load 9 to 11. When the size doubles, the time is about 4 times as long, and for `map.remove` even more.

| Operation | Size | ms | Size | ms | Size | ms |
|---|---|---|---|---|---|---|
| `s += "abcdefghij"`, so many times | 20,000 | 90 | 40,000 | 412 | 80,000 | 1877 |
| `s.slice(i, i + 1)` for each character of a text | 20,000 | 274 | 40,000 | 1090 | 80,000 | 4506 |
| `m.remove(i)` for each key of a map, from the first | 2,000 | 4 | 4,000 | 41 | 8,000 | 194 |

After the correction, one run of the same program: `+=` 80,000 times in 1 ms, `slice` 80,000 times in 6 ms, and 8,000 `remove` in less than 1 ms. `tests/std/growth_time` does each of them hundreds of thousands of times.

### The size of an executable

`print("hello")` with `-O2`, by `bench/sizes.py`: 395,336 bytes, and it needs only `libSystem`. It was 390,632 on 23 December.

## 11. The candidate of 0.9.0

**What was tested.** The compiler of commit `aaaf068`, sha256 of the executable `be35de5590328f13773f0eef9ea860f8b11c2a2bd3c41941cbc1e58355fbce8a`: `main` at `912aa41` with one more change, in `bench/soak.py`. The same machine as in section 10, on 27 December 2026, with the two runs of the network below at the same time.

| Check | Result |
|---|---|
| suites `m1` to `m5` and `tests/std` | 0 failures |
| `scripts/guard.sh` | 132 programs with guarded memory, 0 failures |
| `scripts/leaks.sh` | 117 programs, 0 failures |
| `scripts/same.py` | 199 programs, 0 differences |
| `scripts/err-modes.sh` | 51 programs, 408 runs: 49 OK, 2 KNOWN, 0 DIFF, 0 WRONG, 0 TIMEOUT |
| `scripts/repeat.sh --times 5` | 5 programs with each of 1 to 16 cores: 400 of 400 |
| `scripts/fuzz.py --seed 1 --count 100` | 61 ran, 39 refused, 0 failures |
| `scripts/arith.py --seed 3 --count 200` | 200 operations, 0 bad |
| `cargo test --test compiler`; `--lib`; `-p fogu-std` | 133, 58 and 30 tests, 0 failures, on the same sources at `dee7829` |
| `bench/bench.py`, `scale.py`, `deep.py`, `programs_bench.py` | run to their end; the first two take some minutes; `programs_bench.py` needed a correction, since it only ran on Linux |

### The network for hours

`bench/soak.py`, two runs at the same time, ended by hand after 2 hours and 14 minutes. The plan was three days; **no run of days was made.** The server and the client in Fôgu were built by a compiler with the same runtime as the candidate, without the change of #34. In each run, 20 tasks of a client in Fôgu and 12 clients in Python, half of which go away in the middle of a request.

| | A server that is always there (4 cores) | A server killed every 10 minutes (2 cores) |
|---|---|---|
| Right answers: client in Fôgu; Python | 24,430,368; 5,164,992 | 24,441,218; 5,161,191 |
| Wrong answers | 0 | 0 |
| Requests that failed | 0 | 4300, while the server was not there; it was started again 12 times |
| Connections that went away in the middle | 837,106 | 837,907 |
| Memory of the server, MB, after 1, 15, 31, 62, 93 and 125 minutes | 12.7, 7.9, 6.6, 6.6, 6.8, 6.9 | starts again each time: between 4 and 14 |
| Memory of the client, MB, near the start and at the end | 1.4, 1.4 | 1.2, 1.2 |
| Open files and threads of the server | the same | the same |

After the first half hour the memory of the first server rose by 0.3 MB in an hour and a half. Two hours are too few to say whether that ends: **memory that grows very slowly would not be seen here.**

## 12. Measures made after the candidate

They are not in the tag `v0.9.0`: the scripts entered `main` after it. They were run with the executable of section 11, sha256 `be35de55…bce8a`, on macOS 26.7.3, x86_64, i7-1068NG7 (4 cores, 8 threads), on 27 December 2026. Load of the machine 3 to 5, with nothing else of ours running for the times of `select`.

### Blocks of memory in use

`bench/live.py --fogu PATH`, and the same with `--tls`, with 4 cores. Eight clients check each answer; some go away in the middle of a request or, with `--tls`, of the handshake. They stop before each count. *Blocks* and *bytes* are what the program asked for and did not give back; *process* is the "Physical footprint" of `vmmap`. The script fails if an answer is wrong, a request fails, the server ends, or the blocks rise.

| Run | Right answers | Wrong, failed | Blocks | Bytes, KB | Process, KB |
|---|---|---|---|---|---|
| HTTP, 50 s | 174,400; 352,400; 533,600; 717,600; 916,400 | 0, 0 | 414 at each count | 554 | 972, 984, 984, 988, 988 |
| HTTPS, 280 s | 330,060; 712,760; 1,063,760; 1,425,040; 1,811,560 | 0, 0 | 1195 at each count | 424 | 1684, 1736, 1752, 1780, 1796 |

In the second, 45,159 connections went away in the middle. The blocks do not rise, but **the memory of the process does**: by 52, 16, 28 and 16 KB from one count to the next, 112 KB in all.

In one more run of 50 s with `--tls`, `vmmap` was compared between the first count and the fourth: 1460 to 1588 KB, 128 KB more. Of these, 48 KB are three more stacks of tasks, which each core keeps to use again, up to 64 (`SPARE`, in `crates/fogu-std/src/runtime/task.rs`). The other 80 KB are pages of the allocator of the system that hold nothing in use: the bytes in use rose by 1 KB. The stacks have a limit; that the pages of the allocator stop growing was **not** shown.

`bench/live.py --tls --seconds 200 --rest 15`: five times 40 s of the same load and 15 s of rest, with a count before and after each rest.

| | Right answers | Blocks | Bytes, KB | Pages of the allocator, KB, before and after the rest | Process, KB, before and after |
|---|---|---|---|---|---|
| 1 | 263,840 | 1193 | 423 | 860, 860 | 1612, 1612 |
| 2 | 526,840 | 1193 | 424 | 880, 880 | 1648, 1648 |
| 3 | 782,200 | 1193 | 424 | 892, 892 | 1660, 1660 |
| 4 | 1,043,820 | 1193 | 424 | 896, 896 | 1664, 1664 |
| 5 | 1,301,680 | 1195 | 424 | 908, 908 | 1692, 1692 |

No answer was wrong and no request failed. In a rest the allocator gives nothing back. Its pages rose by 20, 12, 4 and 12 KB from one count to the next: slower than at first, but they had not stopped after 1.3 million requests.

### HTTPS for 40 minutes, with 16 counts

`bench/live.py --tls --seconds 2400 --counts 16`, 4 cores, on 27 December 2026, the same machine and executable. The computer did not sleep; for the last 20 minutes it also built the compiler and ran its tests. The question was whether the pages of the allocator stop growing. **They do not, in this run.**

| | Right answers | Blocks | Bytes, KB | Pages of the allocator, KB | Process, KB |
|---|---|---|---|---|---|
| 1 | 915,760 | 1195 | 424 | 832 | 1632 |
| 2 | 1,839,460 | 1195 | 424 | 868 | 1684 |
| 3 | 2,774,420 | 1195 | 424 | 876 | 1692 |
| 4 | 3,705,220 | 1195 | 424 | 884 | 1700 |
| 5 | 4,639,040 | 1195 | 424 | 888 | 1704 |
| 6 | 5,571,260 | 1195 | 424 | 904 | 1736 |
| 7 | 6,485,040 | 1195 | 424 | 904 | 1736 |
| 8 | 7,429,940 | 1195 | 424 | 912 | 1744 |
| 9 | 8,389,580 | 1195 | 424 | 920 | 1792 |
| 10 | 9,265,560 | 1195 | 424 | 948 | 1820 |
| 11 | 10,134,720 | 1195 | 424 | 964 | 1836 |
| 12 | 10,932,540 | 1195 | 424 | 968 | 1840 |
| 13 | 11,755,840 | 1194 | 424 | 988 | 1876 |
| 14 | 12,647,220 | 1195 | 424 | 992 | 1880 |
| 15 | 13,549,020 | 1195 | 424 | 1004 | 1892 |
| 16 | 14,452,100 | 1195 | 424 | 1016 | 1904 |

14,452,100 right answers, none wrong, no request failed, and 361,884 connections went away in the middle.

- **What the program holds does not grow:** the same 1195 blocks (once 1194) and 424 KB at each count. No leak of what the program asks for was seen.
- **The pages of the allocator do:** from 832 to 1016 KB, 184 KB in 13.5 million answers, about 14 KB for each million. They rose by 80 KB from the first count to the eighth and by 96 KB from the ninth to the last, so not even more slowly. They hold more and more room that is free, which is what fragmentation looks like; the cause was not looked for.
- **The process** went from 1632 to 1904 KB.

A limit was not shown, and none is claimed. How long it goes on, and whether another allocator or Linux and Windows do the same, was not measured.

### `select` with a time limit

`fogu build -O2 bench/select.fg`, then `FOGU_CORES=N select TASKS`: each task waits in a `select` for a channel where nothing comes and for a limit of 1 to 500 ms. Seven runs of each, one after the other; milliseconds. Each run has to count as many answers as tasks.

| Cores | Tasks | Each run | Median | Range |
|---|---|---|---|---|
| 1 | 100,000 | 1388, 1342, 1406, 1356, 1399, 1384, 1373 | 1384 | 1342 to 1406 |
| 1 | 200,000 | 2614, 2581, 2742, 2595, 2622, 2638, 2714 | 2622 | 2581 to 2742 |
| 4 | 100,000 | 808, 828, 829, 812, 818, 812, 811 | 812 | 808 to 829 |
| 4 | 200,000 | 1037, 1052, 1615, 1036, 1459, 1481, 1039 | 1052 | 1036 to 1615 |

With one core, twice the tasks take twice the time (1.9). With 4 cores and 200,000 tasks the runs fall into two groups, near 1.04 and near 1.5 seconds; section 14 says why. Two sizes do not show how the time grows beyond them.

## 13. Races between cores, in the runtime

`scripts/tsan.sh 10`, on 27 December 2026, on the machine of section 12: the runtime at `a2fefd8`, after 0.9.0, with a nightly Rust of 26 December and ThreadSanitizer. **No race was detected in the parts in Rust, with these tests.** That is all it says.

The build of the detector has two changes, which are not in any other: it is told of each change from the stack of a task to that of another, and the fence before the last reference to a channel is freed is a read of the same counter, since it does not follow fences. `runtime/channel.rs` says why that read is enough.

**Does the detector see the tasks of Fôgu?** Without that, no report would mean nothing.

| `tests/race`, 10 runs each | Reported |
|---|---|
| two tasks on different cores write the same number, with nothing between them | 10 |
| the same, with a lock | 0 |
| two tasks of one core, which take turns | 0 |

**The tests**, with 4 cores, 10 runs each:

| | What it does | Reported |
|---|---|---|
| `handles` | 15,000 tasks, whose results are received, abandoned, discarded or chosen with a time limit | 0 |
| `channels` | 4 senders and 4 receivers on two channels, with room for 0, 1, 2 and 64 values: blocks of memory that change owner, `select`, time limits, closing, and who has the last reference; a long text that 4 tasks read; calls that other threads make (`runtime/worker.rs`) | 0 |

**Would `channels` see a mistake?** The runtime was made wrong on purpose, in a copy, 5 runs each. In all three the test itself passes, and only the detector sees it:

| Weaker than it has to be | Reported |
|---|---|
| giving back the lock of a channel | 5 |
| counting the references to a channel | 5 |
| the read before a channel is freed | 5 |

The first form of the test missed the last two: who freed the channel had nearly always just used its lock. It has a case for that now.

**Not covered:** the code that the compiler makes from `.fg` files; `fogu:tls` and `ring`; the network, the files, processes and signals of the library; any system other than macOS x86_64; more than 4 cores; and every order of events that did not happen. A race between two plain threads, made on purpose, was missed in 7 runs of 30: one run without a report proves little.

## 14. Why `select` with 200,000 tasks took 1.0 or 1.5 seconds

It is not `select`, nor the timers: it is starting the tasks while others end. `bench/starts.fg` says when the last task began. In 12 runs of `starts 200000 1 500` with 4 cores (27 December 2026, the machine and the executable of section 12) that was between 526 and 1491 ms, and the program always ended 482 to 550 ms after: the longest limit is 500 ms.

A task that begins needs a stack. Each core keeps up to 64 (`SPARE`, in `runtime/task.rs`); past that, the stack of a task that ends goes back to the system, and a new one is asked for. In a sample of 2 s of a run with 1,500,000 tasks, `munmap`, `mprotect` and `mmap` are the first, second and fourth of the places where the cores were.

**The same with more stacks kept.** The runtime was built with `SPARE` at 1024 and compared with that of 64, in 40 runs each, one of each in turn. A run is slow if its last task began after 600 ms; that was decided before.

| Stacks kept by each core | Slow runs | Median of when the last task began | Range |
|---|---|---|---|
| 64, as published | 13 of 40 | 496 ms | 478 to 1028 |
| 1024 | 3 of 40 | 493 ms | 480 to 838 |

The probability of such a difference by chance is 0.5% (Fisher, one side). Before it there was a trial of 10 runs each, with 2 slow ones and none. A first series of 40 is not counted, since the computer went to sleep in the middle; it had 16 and 8. So the stacks are a cause, and not the only one: 3 runs were slow with 1024 too.

**It was left as it is.** Four cores that keep 1024 stacks may hold some 64 MB after many tasks, where now they hold 4. That is a choice between time and memory for a version that changes the runtime, not for 0.9.1. Only seen on macOS; Linux and Windows were not measured.

## 15. The candidate of 0.9.1

**What was tested.** The compiler of commit `fff0a55`, sha256 of the executable `c75f0157abbd799d83953d7b622bff81d8a06463011cc3ab9e45b1c20585a3c9`, on the machine of section 12, on 27 December 2026. What came after it in the branch changes only this page. The whole CI passed on the same commit: run [52161660183](https://github.com/Edmilson-Soares/fogu/actions/runs/52161660183), every job the first time, among them the one that installs the extension in VS Code.

| Check | Result |
|---|---|
| suites `m1` to `m5` and `tests/std` | 0 failures |
| `scripts/guard.sh` | 133 programs with guarded memory, 0 failures, after one was repeated (below) |
| `scripts/leaks.sh` | 117 programs, 0 failures |
| `scripts/same.py` | 200 programs, 0 differences |
| `scripts/err-modes.sh` | 51 programs, 408 runs: 49 OK, 2 KNOWN, 0 DIFF, 0 WRONG, 0 TIMEOUT |
| `scripts/repeat.sh --times 5` | 5 programs with each of 1 to 16 cores: 400 of 400 |
| `scripts/fuzz.py --seed 2 --count 100` | 62 ran, 38 refused, 0 failures |
| `scripts/arith.py --seed 4 --count 200` | 200 operations, 0 bad |
| `cargo test --release --test compiler`; `--lib`; `-p fogu-std` | 133 tests, and the other two without failures |

**What did not pass at first.**

- `tests/std/closing` with guarded memory: 186 requests had entered and not 200, when the program stopped waiting for them. Four of these checks ran at the same time and the computer went to sleep in the middle. Alone it passed 3 times of 3, and all of `tests/std` passed again on a free machine.
- `cargo test --test compiler` without `--release`: the stack overflow in the list of section 6. It is not new: the sources of 0.9.0 do the same.

The network for hours was not run again: the runtime differs from that of 0.9.0 only in what is compiled for the detector of races.

## 16. The release 0.9.2

**What was tested.** The compiler of commit `5cb4f87`, sha256 of the executable `89adfc53640c125e83d77ff86d7cdaab565c74b015f6cdedf72e33456c7bea28`, on the machine of section 12, on 28 December 2026. The commit of the release, `6369262`, is its merge into `main`, with the same files; this section was written after it. CI: run [52323787881](https://github.com/Edmilson-Soares/fogu/actions/runs/52323787881).

| Check | Result |
|---|---|
| suites `m1` to `m5`, `any`, `testlib`, `std` and `regress6` | 0 failures |
| `scripts/guard.sh` | 215 programs with guarded memory, 0 failures |
| `scripts/leaks.sh` | 203 programs, 0 failures |
| `scripts/same.py` | same: 348 programs, differences=0 |
| `scripts/err-modes.sh` | err-modes: 119 programs x 8 runs: ok=117 known=2 diff=0 (exit code or stderr: 0, stdout only: 0) wrong=0 timeout=0 |
| `scripts/repeat.sh --times 5` | shared: 80 of 80 passed, 0 failed, 0 over 60s |
| `scripts/fuzz.py --seed 3 --count 100` | fuzz: seeds 3 to 102: 63 ran (14 ended with an error of the program), 37 refused, failures=0 |
| `scripts/arith.py --seed 5 --count 200` | arith: seed 5: 200 operations, bad=0 |
| `cargo test --release --lib --test compiler` | 78 and 139 tests, 0 failures |

**Races.** `scripts/tsan.sh 10`: the race made on purpose was reported in 10 runs of 10; in `locked`, `turns`, `handles`, `channels` and `sync` none was, in 10 runs of each.

**The network, for 40 minutes, two programs at the same time.**

| | Right | Wrong | Failed | Cut by the client | Memory |
|---|---|---|---|---|---|
| `bench/live.py --tls --seconds 2400 --counts 16` | 11,775,120 | 0 | 0 | 294,842 | what the program holds: 1197 to 1199 blocks, 424 to 425 KB; the allocator: 840 to 992 KB, the same in the last 5 counts |
| `bench/soak.py --minutes 40` | 7,693,200 of the client in Fogu, and 1,548,194 of the others | 0 | 0 | 251,089 | the server: from 12.4 to 10.2 MB |

Both are with HTTP/1.1. HTTP/2, `http.sse`, `fogu:websocket` and `fogu:grpc` were tried against other programs (Go `x/net`, `curl`, Node and `@grpc/grpc-js`), also with invalid frames and floods, by hand and not in the repository. None of them ran for hours.

**The files of the release were made in several attempts of one run** ([52354252060](https://github.com/Edmilson-Soares/fogu/actions/runs/52354252060)), all of the same commit. In the first, on Windows, `tests/std/crypto.fg` failed once with 16 cores: it asked that a file of 49 encrypted bytes does not have the bytes 1 and 2 together, which happens by chance about once in 1400 files (187 times in 300,000 here, and all of them were decrypted right). The test now looks for the whole data. The other attempts waited for a macOS ARM machine, which GitHub did not have for some hours; the jobs that had already passed were not made again.

## Evidence

| What | Compiler | System | Result |
|---|---|---|---|
| The whole CI: the 12 jobs of the `build` workflow | `main` at `d5968e1` | GitHub Actions, run [52065034430](https://github.com/Edmilson-Soares/fogu/actions/runs/52065034430), 2026-12-27 | every job ended well, the first time. On Linux x86_64 and macOS arm64: `Executed 8 out of 10 tests: 10 tests pass`. On Windows: 57 unit tests, 130 tests of the compiler, the 5 suites `m1` to `m5` and `tests/std`, and the examples (40 runs) with each C compiler |
| The CI of each pull request, before its merge | #31 at `d368349`, #27 at `2b0a724`, #28 at `995e474` | runs [52043071531](https://github.com/Edmilson-Soares/fogu/actions/runs/52043071531), [52046632368](https://github.com/Edmilson-Soares/fogu/actions/runs/52046632368), [52054211954](https://github.com/Edmilson-Soares/fogu/actions/runs/52054211954) | every job ended well. For #31 and #28 the job of macOS arm64 was repeated once, since GitHub had no machine for it the first time: no test had run |
| The scripts and the measures of section 10 | `f420d5f`, the same tree as `d5968e1`; sha256 `e04ec07b…5e1c` | macOS 26.7.3, x86_64, i7-1068NG7; 2026-12-27 | section 10 |
| `tests/m4/err_stack`, executables at `-O0` and `-O2`, 100 runs for each of 1, 2, 4 and 8 cores | the same | the same | the table of section 3 |
| The open defects of section 6 | the same | the same | section 6 |
| The runs of 23 December | the branch `v09-std-safety` at `8367142` | the same machine | section 9; history |
| The runs of 16–17 December | three compilers of the branch `v09-validation` | the same machine | section 8; history |

What was **not** done for this page: nothing was run on Linux, Windows or ARM outside the CI; no detector of races on the code made from `.fg` files; no run of days; `fogu --version` does not print a commit, so the tie between the executable and `f420d5f` is the folder where it was built, and its sha256.
