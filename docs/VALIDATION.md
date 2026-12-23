# Validation: what is checked, by what, and what is not

This page says, for each property that Fôgu claims, which tests check it and what no test checks. It is the page that `docs/RELEASE.md` points at for its conditions 1, 2, 3, 6 and 7.

It describes the branch `main` at commit `dd6a764` (2026-12-23), version 0.9.0-beta.1 on the way to beta.2. Every count was taken from the tree at that commit with `ls` and `grep`; where something could not be checked, it says **not verified**.

## Three kinds of claim

They are kept apart in the whole page.

| Claim | What it means | What it does not mean |
|---|---|---|
| **Implemented** | the code is in the tree at the commit named | that it is right |
| **Tests pass** | a test that is named here checks it, and the suite ended well in a run that is named here | that the property holds for programs that no test has |
| **Evidence** | a result that can be repeated: the command, the commit of the compiler, the system and what came out, written in [Evidence](#evidence) | more than that one run on that one machine |

A number of tests is always written as "N cases tested". It is never a number of things "blocked" or "proved": 189 programs that the compiler refuses are 189 cases tested, not a proof that every wrong program is refused.

A failure, a timeout and a machine without resources are three different results, as `docs/RELEASE.md` says.

## 1. How to run each suite

All commands are run from the root of the repository. `FOGU` is the compiler to test; without it the scripts of `tests/` use `target/release/fogu`.

| Suite | Command | What it is |
|---|---|---|
| Everything, with Bazel (Linux, macOS) | `scripts/bazel.sh test //...` | 9 targets: the six suites of programs, the tests of the compiler, and the unit tests of the compiler and of the runtime. Add `--nocache_test_results` to be sure that every one runs |
| Everything, with Cargo | `cargo test` | the unit tests of the compiler, `tests/m1.rs` to `tests/m5.rs` (each calls its `run.sh`) and `tests/compiler`. **Not** `tests/std`, and not the unit tests of `crates/` |
| One suite of programs | `FOGU=bin/fogu sh tests/m3/run.sh` | `m1` `m2` `m3` `m4` `m5` `std` |
| Unit tests of the compiler | `scripts/bazel.sh test //:unit_tests`, or `cargo test --lib` | 52 `#[test]` in `src/` |
| Unit tests of the runtime | `scripts/bazel.sh test //crates/fogu-std:unit_tests`, or `cargo test -p fogu-std` | 19 `#[test]` in `crates/fogu-std` |
| Tests of the compiler | `scripts/bazel.sh test //:compiler_tests`, or `cargo test --test compiler` | 123 tests in the 12 files of `tests/compiler`: 103 functions with `#[test]`, and 20 that a macro of `lowering.rs` makes, one for each of its programs. On Windows 122: one is only for Unix |
| The examples | `scripts/smoke.sh [fogu]` | the 20 programs of `examples/`, in `run` and `build run`, both at `-O2` |
| `link` with Rust and C | `scripts/native.sh [fogu]` | `examples/native` in 4 modes, then `fogu test` |
| Programs for another system | `scripts/cross.sh build <target> <folder>`, then `scripts/cross.sh run <folder>` on that system | 10 programs of `tests/std`, each at `-O0` and `-O2` |
| The same failure in every mode | `FOGU=bin/fogu scripts/err-modes.sh [m1 m3 ...]` | section 3. Not in the CI |
| VS Code extension | `cd editors/vscode && npm ci && npm test` | 26 tests in `test/*.test.ts`, without VS Code |
| VS Code extension, inside VS Code | `editors/vscode/test/e2e/run.sh` | 4 suites; needs VS Code and a built extension. Not in the CI |
| Benchmarks | `python3 bench/bench.py`, `bench/programs_bench.py`, `bench/scale.py`, `bench/deep.py` | section 4, condition 6. Not in the CI |

What the suites of programs hold (files `*.fg`; in `m5` each program is a folder with `main.fg`):

| Suite | Programs that run | Refused by the compiler (`cerr_*`) | End with an error (`err_*`) | Total |
|---|---|---|---|---|
| `tests/m1` | 6 | 0 | 16 (11 at run time; 5 are refused at compile time) | 22 |
| `tests/m2` | 9, and the 6 of `m1` again | 51 | 0 | 60 |
| `tests/m3` | 22 | 85 | 10 | 117 |
| `tests/m4` | 21 | 11 | 7 | 39 |
| `tests/m5` | 7 | 24 | 1 | 32 |
| `tests/std` | 20 | 18 | 12 | 50 |
| | 85 | 189 | 46 | 320 |

- A program that runs is run 6 times: `jit -O0`, `jit -O2`, `build run -O0`, `build run -O2`, `build run --gvn --sccp -O2` and `build run --no-opt -O0`. Each time the exit code must be 0 and the output equal to its `.out`; from `m2` on, `FOGU_MEMCHECK=1` must also report `fogu: 0 strings live`.
- A `cerr_*` program is compiled once (`jit`; in `std`, `check`): the exit code must be 1 and the text of its `.msg` must be in the errors. The line of the error is not compared.
- What is checked for `err_*` is different in each suite: the table is in section 3.

### What the CI runs, and where

`.github/workflows/build.yml` runs on each push to `main` and on each pull request; `release.yml` runs it again for a tag.

| Job | Machine | What it runs |
|---|---|---|
| `std` | ubuntu-24.04 | `scripts/std.sh --all`: the runtime for the 10 targets; `scripts/licenses.py --check` |
| `build` (4 jobs) | ubuntu-22.04 (x86_64), ubuntu-22.04-arm (arm64), macos-15-intel (x86_64), macos-15 (arm64) | `scripts/bazel.sh test //...` with Zig and Go required for `link`; `scripts/package.sh`; `scripts/native.sh`. On Linux, that the compiler needs no glibc newer than 2.35. On macOS arm64, programs for `x86_64-apple-darwin` are built and run |
| `windows / build` | windows-2022 | With Cargo, as Bazel is not set up there: `cargo build --release`; `scripts/smoke.sh` with gcc and with clang; `cargo test --release --no-fail-fast`; `tests/std/run.sh`; `scripts/native.sh` with gcc and with clang; the package |
| `cross` | ubuntu-24.04 | `scripts/cross.sh build` for `x86_64-pc-windows-gnu`, `aarch64-unknown-linux-gnu`, `armv7-unknown-linux-musleabihf` and `arm-unknown-linux-musleabihf` |
| `cross-run` (4 jobs) | windows-2022; ubuntu-24.04-arm; ubuntu-24.04 with `qemu-arm -cpu cortex-a7`; ubuntu-24.04 with `qemu-arm -cpu arm1176` | `scripts/cross.sh run`: the output of each program is compared with its `.out` |
| `vscode` | ubuntu-24.04 | `npm ci`, `npm run package`: types, the 26 tests, the build and the `.vsix` |

`install.yml` tries `install.sh` (ubuntu-22.04, ubuntu-24.04-arm, macos-15-intel) and `install.ps1` (windows-2022, with `powershell` and with `pwsh`) against the latest release. It runs only when one of those files changes, when a release is published, or by hand.

What follows from the files above:

- Linux and Windows are tested only in the CI. What is run by hand, as section 3, is run on one macOS x86_64 machine.
- The 19 unit tests of `crates/fogu-std` do not run on Windows (`cargo test` there is only the compiler's package; the log of the run named in [Evidence](#evidence) shows it). The one unit test of `crates/std-pack` is run by no job.
- `scripts/smoke.sh` runs only on Windows; on the other systems the examples run inside the tests of the compiler (`tests/compiler/integration.rs`), which Windows runs too.
- On 32-bit ARM only the 10 programs of `scripts/cross.sh` run, under QEMU. No program of `m1` to `m5` runs for a target that is not the machine of the job.
- Bazel keeps results in a cache that the CI restores. In the run named in [Evidence](#evidence) the 9 targets were executed. Whether a change that touches no input of a test (only a document, say) reports that test from the cache without running it was **not verified**.

## 2. Property → what checks it → what is not checked

"Run" below means the 6 modes of section 1. A path without a folder is in `tests/compiler`.

The column "Checked by" says that the tests are in the tree. That they pass is the CI run of [Evidence](#evidence): nothing in that column was run by hand for this page.

### The compiler

| Property | Checked by | Not checked |
|---|---|---|
| The lexer and the parser accept and refuse what the language says | `lexer.rs` (10 tests), `parser.rs` (16 tests) | No grammar is written down to compare with. No fuzzer that is guided by coverage |
| Whatever the source text, the compiler answers with a program or an error with a position: no panic, no hang | `robust.rs` (7 tests): 20 mutations of each file of `examples/` and `tests/m1`–`m4` (the test requires more than 200 files), 40 of each program of `tests/m5`, every prefix of one program, and limits for nesting and long expressions | The seeds are fixed, so each run tries the same texts. Only the front end and Fôgu's own passes are reached: the mutated programs are not given to LLVM and are not run. There is no `fuzz/` folder and no cargo-fuzz, libFuzzer or AFL target |
| The type rules: inference, no implicit conversion, constants, scopes, returns, calls, `main` | `check.rs` (17 tests); the 189 `cerr_*` programs; 5 `err_*` of `tests/m1` that are refused at compile time | No proof of soundness. A `cerr_*` test only looks for the message, once, in one mode. The compiler reports one error at a time, so each program tests one rule |
| Ownership, moves, views and references (`docs/M2.md`, `docs/M3.md`) | `tests/m2`: 51 programs refused and 9 that run; among the 85 refused of `tests/m3`, those about fields, elements, optionals and loops; `tests/m4`: `cerr_moved`, `cerr_moved_send`, `cerr_select_moved`, `cerr_borrow_param`; `tests/std`: `cerr_bytes_borrow`, `cerr_bytes_moved`, `cerr_keep_ref`, `cerr_callback_kept`, `cerr_temporary` | An accepted program is judged by its output and by the count of live values. No suite and no CI job runs a program under AddressSanitizer, valgrind or guarded memory, so a read of freed memory that does not change the output is not seen. No generator of random programs for ownership is in `main`. Pointers inside `unsafe` are not checked, by design |
| A program gives the same result in memory (`fogu run`) and as an executable, at every level of optimisation | Every program that runs, in the 6 modes (85 programs). `integration.rs`: the 20 examples and 6 programs of `bench/programs` in 11 configurations of passes, in memory and as executables. `gen.rs`: 200 random cases in memory and 200 as executables, each compared with an interpreter written in Rust for the test. `lowering.rs` (26 tests, 20 of them one small program each) | The random programs have only integers, variables, conditions, loops and function calls: no text, lists, structs, ownership or tasks. No test runs a program at `-O1` (one test only makes an object file with it), and `-O3` is only in 2 of the 11 configurations of the tests of the compiler. Known differences between modes are in section 3 |
| Fôgu's IR stays valid after each pass, and the passes keep the meaning | 26 unit tests in `src/ir` (`ssa` 10, `opt` 8, `cfg` 4, `sccp` 3, `gvn` 1); `ir.rs` (3 tests): random modules interpreted before and after the passes, and each kind of invalid IR that the verifier must refuse; `lowering.rs`: the verifiers accept every program in every configuration | The seeds are fixed. What LLVM does after Fôgu's IR is checked only by the results of the programs |

### Memory

| Property | Checked by | Not checked |
|---|---|---|
| A program that ends well has freed every value (`FOGU_MEMCHECK=1`) | Every program that runs in `m2` to `m5` and `std`, and the 6 of `m1` (run by `tests/m2/run.sh`): 85 programs × 6 modes must print `fogu: 0 strings live`. With several cores: see Tasks | The line says "strings", and the number is the count of values that are alive: one for each text, list, map, `bytes`, channel, struct and cell (`value` and `drop_value` in `crates/fogu-std/src/runtime/memory.rs`). It does **not** count the memory behind a value (the items of a list, the keys and values of a map, the data of `bytes`, the buffer of a channel), the stacks of tasks, or files and sockets. It is read once, at the end: memory that grows and is freed before the end is not seen. In a program that ends with tasks still alive the line is always 0 (`docs/M4.md`). A program that ends with an error frees nothing and is not counted. One leak that was corrected (261431a, section 5) was never seen by this count |
| No read of freed memory, no double free | Indirectly: the programs that the compiler refuses, and the results of the programs that run | No tool looks for it: see Ownership above |
| A request for more memory than there is ends with `error: out of memory` | The code path exists (`out_of_memory` in the runtime) | No test in `main`. No test makes an allocation fail on purpose |

### Errors at run time

| Property | Checked by | Not checked |
|---|---|---|
| Integer overflow, division by zero and conversions out of range end the program with an error, at every width and at every level | `tests/m1`: 11 `err_*` at run time (`err_overflow`, `err_divzero`, `err_i8_neg`, `err_u64_pow`, …), in 6 modes; `gen.rs`: `arithmetic_and_conversions_of_sized_types_match_rust`, and the random cases that end in an error; `tests/m3/err_elem_range`; `tests/std`: `err_abs_min`, `err_factorial_overflow`, `err_floor_nan` | `tests/m1/run.sh` compares the exit code and the output, not the message (there is no `.msg` in `m1`). `scripts/err-modes.sh` compares the messages between modes, and is not in the CI |
| An index out of bounds, a missing key, `pop` of an empty list and a wrong byte end the program with an error | `tests/m3`: `err_index`, `err_index_neg`, `err_neg_empty`, `err_neg_len`, `err_missing_key`, `err_pop_empty`; `tests/std`: `err_bytes_index`, `err_bytes_read`, `err_bytes_value` | `tests/m3/run.sh` runs an `err_*` once, with `jit`, and checks only that the exit code is 1: the 7 `.msg` and 10 `.out` files of those programs are read by no suite |
| An error at run time writes `error: <message>` and the exit code is 1, in every way of running | The 46 `err_*` programs, as the table of section 3 says for each suite; `integration.rs`: `errors_in_the_program_have_exit_code_1_and_a_position`; section 3 for the comparison between modes and cores | The message has no file and no line. The error ends the whole process, not only the task (section 6). Two programs differ between modes or cores (section 3) |

### Tasks, channels and cores

| Property | Checked by | Not checked |
|---|---|---|
| Tasks, channels, `select` and timers on one core | `tests/m4`: 21 programs that run, 11 refused, 7 that end with an error | Timers are checked on machines with other work: `late` and `late_deadline` discard the attempts where the machine paused |
| A deadlock is reported, with exit code 1 | `tests/m4`: `err_deadlock`, `err_deadlock_tasks`, with `jit` and `build run -O2` on one core and with `jit` on 4 | Other core counts only in section 3 |
| The same results with several cores, and no leak | `tests/m4/run.sh`: `cores` and `deep_cores`, built once, run 6 times with each of `FOGU_CORES=2, 3, 4, 8, 32` (30 runs each) with the count of live values; `shared` 5 times with 4 cores in memory; 5 `err_*` with 4 cores in memory. `tests/std/run.sh`: `net`, `http`, `tls`, `https`, `signal`, `json`, `bytes` and `binary` once with each of `FOGU_CORES=2, 4, 4, 4, 16`; `wake` 3 times with 4 cores. `dev.rs`: the option `--cores` | **No ThreadSanitizer and no other detector of races, anywhere.** The other 18 programs that run in `tests/m4`, and every program of `m1`, `m2`, `m3` and `m5`, run only on one core. Nothing decides or changes the order in which the cores run: a run tries whatever order the machine gives it. The repetitions are few (1 to 6 for each count) |
| A program has no data race, because the compiler keeps on the first core every task that reaches what is shared (`src/frontend/cores.rs`) | The results of `tests/m4/shared`, `globals`, `cores` | `cores.rs` has no unit test of its own. Which case of the analysis each program reaches was **not verified** |
| A core that waits for a socket wakes at once when another core has work for it | `tests/std/wake`: the slowest 1% of 3000 round trips under 5 ms, 3 times | A time measured on a shared machine |

### The standard modules

Each row has the programs of `tests/std` (6 modes, with the count of live values) and the unit tests of the native side in `crates/fogu-std`.

| Module | Checked by | Not checked |
|---|---|---|
| Text and lists (methods of the language) | `text`, `lists`, `functions`; `cerr_text_method`, `cerr_sort_struct`, `cerr_each_changes`, `cerr_map_nothing` | |
| `bytes` | `bytes`, `binary`; 5 `cerr_bytes_*`; 3 `err_bytes_*`; 2 unit tests (`runtime/bytes.rs`) | |
| `fogu:math` | `math` (its expected output is what Fôgu 0.8 prints for the same program); `err_abs_min`, `err_clamp`, `err_factorial`, `err_factorial_overflow`, `err_floor_nan`, `err_mean_empty`, `err_random_int`; `cerr_int`, `cerr_text`, `cerr_private`, `cerr_unknown`; 1 unit test | |
| `fogu:io` (`fs`, `path`, `process`, `system`) | `io`, `process`; `err_io_exit`; `cerr_io_list` | `path` has no test file of its own: it is used inside `io` (`safeJoin` twice). Nothing tests the names that Windows reserves |
| `fogu:json` | `json`; `err_json_push` | No fuzzing of the parser |
| `fogu:net` | `net` | Servers and clients are in the same program, on 127.0.0.1 |
| `fogu:http` | `http`, `https`; 8 unit tests (`network/http.rs`) | No fuzzing of the request parser. No test against another HTTP implementation. No test with many connections or for a long time (`scripts/wake_bench.fg` is for measuring by hand) |
| `fogu:tls` | `tls`, `tls_secrets` (with a text that must never be printed), `tls_system`; 2 + 3 unit tests (`network/tls.rs`, `network/roots.rs`) | Certificates are made for the tests (`tls.selfSigned`, and those of `tests/std/tls`). Whether `tls_system` talks to a server outside the machine was **not verified**. The cryptography itself is that of rustls and ring, and is not tested here |
| `fogu:signal`, `fogu:time` | `signal`, `time` | |
| `fogu:std` and the names of the modules | `std`, `names`; `cerr_reserved` | |
| `fogu:test` and `fogu test` | `fogu_test.rs` (4 tests) | |
| `fogu:crypto` | — | Not in `main` (section 7) |

On other systems: the Windows job runs all of `tests/std`; for the cross targets only `math bytes io json net http tls https signal time` run, comparing the output only.

### Packages, tools and platforms

| Property | Checked by | Not checked |
|---|---|---|
| `fogu add`, `fogu install`, `fogu.lock`, the store | `packages.rs` (13 tests, 12 on Windows; with git repositories in a local folder), among them `the_store_and_the_lock_are_verified` and `the_lock_of_0_8`; 5 unit tests in `src/driver/packages.rs`, 2 in `semver.rs` | `fogu run` does not compare a package of the store with `fogu.lock` before compiling it: an open defect that an outside review reported (section 6). No test uses the network or a real server of packages |
| `link`: code in C, Rust, Zig and Go | `packages.rs`: `links_c`, `links_c_without_tls_that_is_not_used`, `links_the_c_of_a_package_if_the_project_allows_it`, `links_zig_and_go` (the CI fails without Zig and Go); `scripts/native.sh` | |
| Projects, `fogu new`, `--compile`, `.env`, scripts, `--watch`, the command line | `project.rs` (6), `dev.rs` (5), `integration.rs` (11) | |
| Programs for another system (`--target`) | `project.rs`: `targets` makes an object file for 7 targets and looks at its first bytes; the CI jobs `cross` and `cross-run`: 10 programs × 2 levels for Windows (built on Linux with MinGW, run on windows-2022), Linux arm64, ARMv7 and ARMv6 (QEMU); macOS arm64 → x86_64 | Only the output is compared: no count of live values, no errors. For the static targets of 64-bit Linux (`x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`) no job runs the programs of `tests/std`: `fogu --compile` uses those targets on Linux, in tests of `project.rs`, and how much of a program those tests run was **not verified**. 32-bit ARM never ran on a real board in the CI. Windows on ARM and 32-bit Windows are not supported |
| The compiler on Windows | The job `windows / build`: the unit tests of the compiler, `m1` to `m5`, the tests of the compiler, `tests/std`, the examples and `link`, with gcc and with clang | Bazel does not run there. The unit tests of the runtime do not run there |
| The installers | `install.yml` | Only against a published release, and only when it runs (section 1) |
| The VS Code extension | 26 tests without VS Code (`core.test.ts` 12, `types.test.ts` 12, `perf.test.ts` 2), in the CI on Linux | The 4 suites inside VS Code (`test/e2e`) are run by hand; the script looks for VS Code where macOS has it. Never run on Windows or Linux by the CI |
| The notices of the code of others go with the executables | `scripts/licenses.py --check` in the job `std` | |

### What no test does

- No fuzzing guided by coverage, of the compiler or of any parser of the standard library.
- No sanitizer: no AddressSanitizer, no ThreadSanitizer, no valgrind, in the CI or in a script of `main`.
- No test that makes an allocation, a file or a socket fail on purpose.
- No run that lasts hours, and no test with thousands of connections.
- No benchmark in the CI, and no check that a change did not make programs slower.

## 3. The same failure in every way of running

A failure should have the same message and the same exit code in memory and as an executable, at `-O0` and at `-O2`, and with one core or several. The suites check part of that:

| Suite | `err_*` | Modes that its `run.sh` runs | What it compares |
|---|---|---|---|
| `m1` | 16 | the 6 modes | exit code 1 and the output; not the message |
| `m2` | 0 | — | it skips the `err_*` of `m1` |
| `m3` | 10 | `jit` | exit code 1 |
| `m4` | 7 | `jit`, `build run -O2`; 5 of them also `jit` with `FOGU_CORES=4` | exit code 1; a line of the errors equal to the `.msg`; for `err_stack_print`, a line of the output |
| `m5` | 1 | `jit -O0`, `build run -O2` | exit code 1, the output, and the `.msg` in the errors |
| `std` | 12 | `jit -O0`, `build run -O2` | exit code 1, and the `.msg` in the errors |

`scripts/err-modes.sh` does the rest. Each of the 46 programs runs 8 times: `jit -O0`, `jit -O2`, `build run -O0` and `build run -O2`, each with `FOGU_CORES=1` and with `FOGU_CORES=4`. The 8 runs must agree on the exit code, on every byte of the errors and on every byte of the output; the exit code must be 1, and the errors must have the text of the `.msg` if there is one. Nothing is taken out before comparing and no program is left out. A run that does not end in 60 seconds is a `TIMEOUT`, not a pass and not a difference. The script takes the compiler from `FOGU`, and takes the suites as arguments, so that each part is short:

    FOGU=bin/fogu scripts/err-modes.sh m1
    FOGU=bin/fogu scripts/err-modes.sh m3 m4 m5 std

### Last run

2026-12-23, macOS 26.7.3 (25G342), x86_64, Intel i7-1068NG7 (8 threads), with other work on the machine (load 6 to 25). Each suite was run apart, in 3 to 50 seconds.

The compiler was **not** that of `main`: it was the one of the branch `v09-std-safety` at `8367142`, which is `main` (`dd6a764`) with pull request #26 (section 7). `fogu --version` prints `fogu 0.9.0-beta.1`; the sha256 of the executable is `4b3bbd6bb8e810ee5953aac4254415f03b4860c67a6acc1fbfdbfe419dbe0196`. The programs were those of `main` at `dd6a764`. The numbers have to be taken again with a compiler of `main`.

| Suite | Programs | Runs | OK | DIFF | WRONG | TIMEOUT |
|---|---|---|---|---|---|---|
| `m1` | 16 | 128 | 16 | 0 | 0 | 0 |
| `m2` | 0 | 0 | — | — | — | — |
| `m3` | 10 | 80 | 10 | 0 | 0 | 0 |
| `m4` | 7 | 56 | 5 | 2 | 0 | 0 |
| `m5` | 1 | 8 | 1 | 0 | 0 | 0 |
| `std` | 12 | 96 | 12 | 0 | 0 | 0 |
| | 46 | 368 | 44 | 2 | 0 | 0 |

In the 44 programs that are OK, the message, the exit code and the output were the same in the 8 runs. The script ends with an error because of the two below; they are not hidden and not excused in the script. `m4` was run four times: the same two programs differed each time, `err_stack_print` always in the output only, and `err_stack` in the output only once and in the exit code and the errors too the other three times.

### Known differences

**`tests/m4/err_stack`: with several cores the error may not be seen at all.** The program starts a task that overflows its stack, and `main` does not wait for it. On one core the task runs first: `error: stack overflow in a task`, exit code 1, every time. On several cores `main` goes on, prints `unreachable`, and ends; if it ends before the task overflows, the program has ended, with exit code 0 and no message. `docs/M4.md` says so ("wait for the tasks that matter"); it is a property of the language today, and the test was written for one core. The script shows it as a difference in the output (`unreachable` is printed only with several cores) and, in some runs, in the exit code and the errors. The same executables, 100 runs each:

| | `FOGU_CORES=1` | 2 | 4 | 8 |
|---|---|---|---|---|
| `-O0`: exit code 1 with the message | 100 | 13 | 58 | 97 |
| `-O0`: exit code 0, no message | 0 | 87 | 42 | 3 |
| `-O2`: exit code 1 with the message | 100 | 82 | 93 | 98 |
| `-O2`: exit code 0, no message | 0 | 18 | 7 | 2 |

`tests/m4/run.sh` runs this program only on one core. `err_stack_print`, where `main` waits for the task, gave the message and exit code 1 in its 8 runs.

**`tests/m4/err_stack_print`: how much is printed before the stack ends depends on the mode.** The message and the exit code are the same in the 8 runs. The output is not: the program prints a line for each level of recursion, and the level where the 512 KB of a task's stack end depends on the size of each call, which is not the same code in every mode. Last level printed: 10909 with `-O0` (in memory and as an executable), 10910 with `jit -O2`, 16366 with `build run -O2`. The number of cores changes nothing. That `-O2` is not the same code in memory and in an executable is seen here; why was **not verified**.

Seen while preparing this page, outside the 46 programs:

- **A crash is reported in two ways.** When a program is ended by the system (as by the open defect B01 of section 6), `fogu run` ends with the code of the signal (139) and writes nothing, since the program runs inside the compiler; `fogu build run` writes `program terminated by the system: signal: 11 (SIGSEGV)` and ends with 1.
- **A stack overflow in `main`** (not in a task) is not an error of Fôgu. `fogu run`: exit code 134, with a message of the Rust runtime (`thread 'main' has overflowed its stack`), and what was printed before is kept. `fogu build run`: `signal: 11 (SIGSEGV)`, exit code 1, and what was printed before and was still in the buffer is lost.

## 4. The conditions of `docs/RELEASE.md`

For each condition that points here: what is shown today, and what is not. Conditions 4 and 5 are seen in `docs/STDLIB.md` and in the `build` workflow.

### Condition 1: no known defect of ownership or memory

Shown today:

- 189 programs that must be refused are refused, and 85 programs end with no value alive, in the CI run of `dd6a764` ([Evidence](#evidence)).
- Section 5 lists the defects of this kind that were found, with the commit that corrects each and the test that stays.
- No use after free, double free, race or growing leak is known to be open.

Not shown:

- **One known critical defect is open in `main`:** a field of type `list`, `map` or `chan` without a default value is a null pointer, and using it ends the program by a signal (B01, section 6). It is a read of a null pointer, not a use after free. Its correction is in pull request #27. `docs/RELEASE.md` says that one known critical defect stops a release, also a beta.
- That there is no other. No tool looks for reads of freed memory or for races (section 2). The notes of 0.9.0-beta.1 tell of runs of the ownership tests with guarded memory on macOS: no script in `main` does them, so nobody can repeat them from this repository.

### Condition 2: no wrong result, and the same result in memory and as an executable

Shown today:

- 85 programs give the output that is written down in 6 modes; 20 examples and 6 more programs in 11 configurations; 400 random cases agree with an interpreter (section 2).
- 44 of the 46 programs that end with an error give the same message, exit code and output in 8 ways of running (section 3), with the compiler named there.

Not shown, or known to differ:

- The four differences of section 3: what is printed before a stack overflow in a task; an error in a task that `main` does not wait for, on several cores; how a crash is reported; a stack overflow in `main`.
- The open defects of section 6 that lose a result (B03, B09).
- Random programs with text, lists, structs or tasks: there are none.

### Condition 3: the tests of the runtime and of several cores pass, repeated, with 1 to 16 cores

Shown today:

- Every program runs with one core (the default), in every CI job.
- `tests/m4/run.sh` repeats 2 programs 6 times with each of 2, 3, 4, 8 and 32 cores, and a third 5 times with 4; `tests/std/run.sh` runs 8 programs with 2, 4 (3 times) and 16 cores, and `wake` 3 times with 4 (section 2). The CI runs each suite once for each of its 5 systems.

Not shown:

- "1 to 16": the core counts that are used are 1, 2, 3, 4, 8, 16 and 32. No test uses 5 to 7 or 9 to 15.
- "The tests of the runtime": 11 programs that run, `wake` and 5 that end with an error run with more than one core as part of a suite. The other 18 programs of `tests/m4` do not.
- "Repeated": 6 times at most, and only for 2 programs. No script repeats a suite N times and writes down how many times it passed, with the commit and the machine. One run of the CI for each commit is the only record.
- For the errors, section 3 has one run of each suite with 1 and 4 cores (four of `m4`), and 100 runs of one program with 1, 2, 4 and 8.
- No detector of races.

### Condition 6: the benchmarks and the sizes of the executables can be repeated with a script

Shown today:

- The scripts are in `bench/`: `bench.py` (the passes and the time of a build), `programs_bench.py` with `measure.py` (the 6 programs of `bench/programs`), `scale.py` with `gen_scale.py` (the cost of a pass as the program grows) and `deep.py` (long chains of values). `scripts/wake_bench.fg` measures a server by hand.

Not shown:

- **No result of 0.9 is recorded.** The three files of results in `bench/` say at their top that they are historical: they were measured with an earlier syntax that no longer exists.
- No script in `main` measures the size of an executable.
- Whether the scripts of `bench/` still run with 0.9.0-beta.1 was **not verified** for this page: none was run.
- No result has its commit, system and processor beside it, as `docs/RELEASE.md` asks.

### Condition 7: the known limits are published, with how serious each is

Shown today: section 6 of this page. The limits of each module are in `docs/STDLIB.md`, and those of the language in `docs/M1.md` to `docs/M5.md`.

Not shown: whether the site has the same list was **not verified** here (the site is in another repository).

## 5. Defects found and corrected

Only defects whose correction is in `main`, with the commit and the test that keeps each from coming back. Those corrected in open pull requests are in section 7.

**Critical:** freed memory, a wrong result, or a crash without an error, in a program that the compiler accepts. **Serious:** memory that grows, a program that does not end, a result or a secret that is lost or shown, or a right program that is refused or does not build. **Minor:** the rest.

| | Defect | Cause | Commit | Test |
|---|---|---|---|---|
| Critical | A view of a checked `String?` read freed text: `if o != nil { let v: str = o  o = "x" + str(2)  print(v) }` | the borrow looked at the declared type, and did not know `String?` | 451d625 | `tests/m3/cerr_opt_view`, `cerr_opt_view_return`, `cerr_opt_view_ternary` |
| Critical | Freeing or copying a long chain of values overflowed the stack (fewer than 1,000,000 structs in `main`, 100,000 in a task) | the code that frees a value called itself for what was inside | 08a0895 | `tests/m4/deep_values`, `deep_resources`, `deep_cores` |
| Critical | After a loop that might not run, or that left with `break`, a `T?` was read as if the body had checked it: exit by a signal, or a wrong number with `int?`. The same with the error of a pair | what the body knew was still believed after the loop | c453aea | `tests/m3/cerr_opt_for`, `cerr_opt_for_break`, `cerr_opt_for_continue`, `cerr_opt_for_int`, `cerr_opt_while_break`, `cerr_pair_loop`, `opt_loops` |
| Critical | `${s}` in a template, with `s` a `String?` that is `nil`, ended by a signal | templates did not look at the type | 8b76fd2 | `tests/m3/opt_template`, `cerr_template_opt`, `cerr_template_list` |
| Critical | `for x in g[i]`: a body that changed `i` went on in another list; a negative index was counted again from the end of a list that the body made longer | the index was evaluated again in each pass | fc36f0d, 33113b5 | `tests/m3/for_index` |
| Serious | `const r = &make()` never freed the temporary | an expression that the check did not know was accepted; now it is refused | 451d625 | `tests/m3/cerr_ref_temp_call` |
| Serious | A loop over a list whose body adds an element never ended | the loop also visited what its body added | eb17fd3 | `tests/m3/for_changes` |
| Serious | A task that started others and always found a value in its channel never gave them a turn: 20,000 tasks kept 84 MB. A loop of `select` with `default` did not end on one core | starting a task, and taking `default`, never gave a turn | c614183 | `tests/m4/turns` |
| Serious | A `?` in an operation of a `select` lost a block of memory each time | the block was made before the operations were evaluated | 261431a | `tests/m4/select_try` runs that path; the loss itself is seen only with a tool of the system (`leaks`), which no suite runs |
| Serious | Keys could be chosen so that all fell in one place of a `map`, and stop a core | the hash had no secret start | 9c19035 | unit test `chosen_keys_spread` (`crates/fogu-std/src/runtime/map.rs`) |
| Serious | Timers that ended while their core was busy went on in the reverse order | not written in the commit | b5fe98f | `tests/m4/late`, `late_deadline` |
| Serious | `fogu:http`: `insecure` and `ca` of one call were also trusted at every host that a redirect led to | the options were set once for the chain of redirects | 4a441bb | `tests/std/https` |
| Serious | `fogu:http`: a redirect from https to http was followed without a word, and the request went again in clear text | no rule for the change of scheme | 44590f3 | `tests/std/https` |
| Serious | `fogu:tls`: an error could print a key, or the password of an address | a value that was not PEM was read as a file name and shown; the user and password were cut at the wrong place | 07f7118, 470e4b9 | `tests/std/tls_secrets`, with the text that must not appear |
| Serious | Windows, several cores: a core that waited for sockets was not woken by another, and a server fell from tens of thousands of requests a second to about 2100 | the wake-up of Windows did nothing | 0018b65 | `tests/std/wake` (945c408) |
| Serious | Windows, 4 cores: after a failed TLS handshake the client sometimes saw a reset instead of the alert of the server | the socket was closed right after the alert | 4a7d5ed | `tests/std/tls` with several cores, which failed at times before; no new test |
| Serious | No program with TLS linked for `windows-gnu` | a symbol that two objects share was made local | 2b3c430, d6e7f8f | unit test `the_names_of_a_comdat_stay_for_others` (`crates/std-pack`), which no CI job runs; the cross jobs link and run `tls` and `https` |
| Minor | A library of `link` brought TLS into every program on macOS and Windows (about 1.4 MB on macOS) | the question "does the program use TLS" was skipped | a15bddf | `links_c_without_tls_that_is_not_used` (`tests/compiler/packages.rs`) |
| Minor | `math.round` gave another result on Windows | the C library of the system | 21a8514 | unit test `round_is_exact` (`crates/fogu-std/src/base/math.rs`) |

## 6. Open defects and known limits

At `dd6a764`. The severities are those of section 5; "Limit" is something the design does not do yet, and says so.

### Open defects

"Reproduced" means: with the compiler of section 3, on 2026-12-23. The others come from an outside review of 0.9.0-beta.1 and were not repeated for this page.

| | Defect | State |
|---|---|---|
| Critical | **B01.** A field of type `list`, `map` or `chan` without a default value is a null pointer. `struct Box { items: list<int> }` and `new Box().items.len()` end by a signal. Reproduced | corrected in pull request #27 |
| Serious | **B03.** The result of a function that returns only `error` can be ignored: `check(1)` as a statement is accepted, and the error is lost. Reproduced | corrected in pull request #27 |
| Serious | **B06.** `fogu run` compiles a package of the store without comparing it with `fogu.lock`: a file changed after the install is run | corrected in pull request #28 |
| Serious | **B02.** `int("abc")` and `float("abc")` end the program, and `main` has no function that gives an error instead. With text that comes from outside, one request ends a server | pull request #26 adds `parseInt` and `parseFloat` |
| Serious | **B05.** `fogu:http`: the text of an error decides whether the client sees it | pull request #26, as a first step; the full correction needs errors with a code |
| Serious | **B07.** `+=` on text copies the whole text each time; `slice` counts characters from the start; `map.remove` moves everything after the key. The cost grows with the square of the size | open; after beta.2 |
| Minor | **B04.** A `repeat` with a huge count ends inside the runtime without the error `out of memory` | pull request #26 |
| Minor | **B08.** `path.safeJoin` accepts the names that Windows reserves (`con.txt`) | pull request #26 |
| Minor | **B09.** `fs.readText` replaces bytes that are not UTF-8, without an error | pull request #26 |
| Minor | A stack overflow in `main` is not an error of Fôgu, and an executable loses what it had printed (section 3). Reproduced | open |

### Limits

| | Limit | Where it is said |
|---|---|---|
| Serious for a server | An error at run time (an index, a missing key, an overflow, a division by zero, a conversion) ends the whole process, not the task | `docs/M1.md`, `docs/M4.md` |
| Serious | With several cores, an error in a task that `main` does not wait for may never be seen: exit code 0 (section 3) | `docs/M4.md` |
| Minor | An error at run time does not say the file or the line | seen in every message of section 3 |
| Limit | A program that ends with an error frees nothing | `docs/M2.md` |
| Limit | Files and connections are not closed at the end of a scope | `docs/STDLIB.md` |
| Limit | A task cannot be cancelled; there is no `WaitGroup` or `Mutex` | `docs/M4.md` |
| Limit | Tasks take turns: a loop that never waits keeps its core | `docs/M4.md` |
| Limit | A task stays on the core where it started. A task that reaches a global that changes, a file, a process, a signal or a C function stays on the first core, and nothing tells the programmer which tasks those are | `docs/M4.md` |
| Limit | With several cores the order of the lines that tasks print is not fixed | `docs/M4.md` |
| Limit | Pointers in `unsafe` are not checked | `docs/M2.md` |
| Limit | A reference does not leave the function where it is made: there are no lifetime annotations | `docs/M2.md` |
| Limit | The compiler reports one error at a time | `tests/compiler/check.rs`, `the_first_error_is_the_one_reported` |
| Limit | `fogu:http` has no HTTP/2 and no WebSocket; the headers of a message have up to 64 KB and 100 names. `fogu:tls` does not look at the `keyUsage` of a server certificate | `docs/STDLIB.md` |
| Limit | On 32-bit ARM, dates of files after January 2038 are wrong | `README.md` |
| Limit | The executables of a release are not signed: macOS blocks one that a browser downloaded | `README.md` |

No list of limits is complete: this one has what is known.

## 7. After merge

Three pull requests are open and are **not in `main`**. Nothing in this section is counted in the sections above. When each is merged, the lines here move to the sections named, with the commit of the merge, and the counts of sections 1 and 2 are taken again.

| Pull request | What it corrects | Tests that it adds | To update here |
|---|---|---|---|
| #26, `v09-std-safety` | B02 (`parseInt`, `parseFloat`), B04, B05 as a first step, B08, B09; adds `fogu:crypto` | `tests/std`: `parse`, `err_int_text`; `err_repeat_huge`, `err_pad_huge`; `http_problem`, `http_forge`, `http_input`; `path_names`; `utf8`; `crypto`. Unit tests `sizes`, `seal`, `windows_names` in `crates/fogu-std` | Section 5: five rows. Section 6: take them out. Section 2: a row for `fogu:crypto`, the row of `out of memory`, the gaps of `path`. Section 1: `tests/std` becomes 60 programs (27 run, 18 refused, 15 with an error). Section 3: run `err-modes.sh std` again for the 3 new programs |
| #27, `v09-field-defaults` | B01 (fields that hold a list or a map start empty; `chan` and `char` need a value), B03 (an ignored result that is only an `error` is refused) | `tests/m3`: `field_containers`, `field_paths`, `field_task`, `field_output_kept`, 4 `cerr_field_*`; `error_only`, `error_discard`, `error_inferred`, `error_hints`, `error_hints_more`, `err_error_only_main`, the `cerr_ignored_error*`, `cerr_error_unused*`, `cerr_spawn_error*` and `cerr_try_*`; 9 `limit_unchecked_*`. `tests/m3/run.sh` starts to compare the `.out` and `.msg` of `err_*` | Section 5: two rows. Section 6: take them out, and add as limits the cases of an unchecked error that the new rule does not see (the 9 `limit_unchecked_*` say which). Section 1: `tests/m3` becomes 164 programs (40 run, 113 refused, 11 with an error). Sections 2 and 3: the rows of `m3`. Section 4, condition 1: no known critical defect, if nothing else was found |
| #28, `v09-lock-verify` | B06 (a package is compared with `fogu.lock` before it is compiled) | `tests/compiler/packages.rs`: `a_package_that_changed_is_never_compiled`, `the_store_is_not_believed_by_itself`, `what_is_compiled_is_what_was_verified`, `a_package_has_no_links`, `a_package_is_reached_by_its_name`, `the_objects_of_a_package_are_those_of_its_files` | Section 5: one row. Section 6: take it out. Section 2: the row of packages and its count of tests (18 in the branch) |

The counts in this table were taken from the branches on 2026-12-23 and may change before the merge.

## Evidence

| What | Compiler | System | Result |
|---|---|---|---|
| The whole CI: the 12 jobs of the `build` workflow | `dd6a764` | GitHub Actions, run [51212462593](https://github.com/Edmilson-Soares/fogu/actions/runs/51212462593), 2026-12-23 | every job ended well. In the job of Linux x86_64: `Executed 9 out of 9 tests: 9 tests pass`. In the job of Windows: 52 unit tests, 122 tests of the compiler and the 5 suites `m1` to `m5` passed, then `tests/std`, and the examples (40 runs) with each C compiler |
| `scripts/err-modes.sh`, the 6 suites | the branch `v09-std-safety` at `8367142`, sha256 `4b3bbd6b…dbe0196`; not `main` | macOS 26.7.3, x86_64, i7-1068NG7, load 6 to 25; 2026-12-23 | 46 programs, 368 runs: 44 OK, 2 DIFF (section 3) |
| `tests/m4/err_stack`, executables at `-O0` and `-O2`, 100 runs for each of 1, 2, 4 and 8 cores | the same | the same | the table of section 3 |
| B01, B03 and the stack overflow in `main`, each with `jit -O0` and `build run -O2` | the same | the same | sections 3 and 6 |

What was **not** done for this page: no suite was run by hand, so "tests pass" rests on the CI run above; no benchmark was run; nothing was run on Linux or Windows outside the CI; `fogu --version` does not print a commit, so the tie between the executable and `8367142` is the folder where it was built, and its sha256.
