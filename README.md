# Fogu - experimental compiler (Rust + Inkwell + LLVM)

Fogu is a statically typed language with inference and ownership, compiled to native code. Typed values need no garbage collector; only programs that may make a cycle of objects (`any`) have a small one, for those cycles.

    source text -> tokens -> AST -> types and ownership -> Fogu IR (SSA, GVN, SCCP) -> LLVM IR -> object -> executable

A program starts in `fn main()`, and the top level of the file then only has declarations. A short one may leave `main` out, and its statements run in order:

```
const name = "Fogu"

fn main() {
    print("Hello,", name)
}
```

The language is in development. What exists today is described by milestone:

| | |
|---|---|
| `docs/M1.md` | numbers, text, control flow, functions |
| `docs/M2.md` | ownership, references, pointers, calling C |
| `docs/M3.md` | structs, lists, maps, errors, optionals, functions as values |
| `docs/M4.md` | tasks, channels, `select` |
| `docs/M5.md` | `main` and modules |
| `docs/DYNAMIC.md` | `any`: objects, and lists and maps with mixed values |
| `docs/STDLIB.md` | the standard modules: every `fogu:*`, one by one |
| `docs/EFFECTS.md` | `fogu check --effects`, experimental: which files, network, processes... each function and each package may use |
| `docs/PACKAGES.md` | projects, `fogu add`, libraries from git, `fogu --compile`, and code in C, Rust, Zig or Go (`link`) |

Where it is going: `docs/SPECIFICATION.md` and `docs/PLAN.md`. How the compiler works: `docs/ARCHITECTURE.md` and `docs/PIPELINE.md`.

## Install

Linux and macOS:

    curl -fsSL https://raw.githubusercontent.com/Edmilson-Soares/fogu/main/install.sh | sh

Windows:

    powershell -c "iex (irm https://raw.githubusercontent.com/Edmilson-Soares/fogu/main/install.ps1)"

It installs the latest release in `~/.fogu/bin`, after checking its SHA-256, and adds that folder to your `PATH`. The same command updates it. `FOGU_VERSION=0.9.2` chooses a version, and `sh install.sh --uninstall` removes it. The files are also in the [releases](https://github.com/Edmilson-Soares/fogu/releases).

On Windows, `fogu.exe` has no digital signature yet ([why](docs/SIGNING.md)), and an antivirus may stop it or the command above. *Windows Security > Virus & threat protection > Protection history* says what was stopped. If it is Microsoft Defender, tell Microsoft that the [file is wrongly detected](https://www.microsoft.com/wdsi/filesubmission), and [tell us](https://github.com/Edmilson-Soares/fogu/issues) the name of the threat. You can also download the `.zip` from the releases and compare its SHA-256 with the one in `SHA256SUMS` (`Get-FileHash`). You do not have to turn the antivirus off.

The rest of this page is for building the compiler from its source.

## Requirements
- Rust >= 1.85
- LLVM 19 with headers (`apt install llvm-19-dev libpolly-19-dev libzstd-dev zlib1g-dev`, or `scripts/setup_llvm.sh`) and a linker (`cc`).
  For another LLVM version, change the feature in `Cargo.toml` (e.g. `llvm21-1`) and keep Inkwell pinned.

## Usage
Builds and tests are done with Bazel (`scripts/bazel.sh` points to LLVM 19 and the cache); Cargo still works.

    export FOGU_STD=--host                                     # the runtime in Rust only for this machine; without it, for the installed targets
    scripts/bazel.sh build //:fogu
    scripts/bazel.sh test //...                              # everything
    scripts/bazel.sh test //... --nocache_test_results       # validate a milestone: really runs

    cargo build
    cargo test
    cargo run -- run examples/hello.fg                      # runs it at once, in memory (JIT)
    cargo run -- build run examples/hello.fg                # compiles to a native executable and runs it
    cargo run -- check examples/hello.fg                    # only checks it
    cargo run -- build examples/fib.fg -o fib -O2
    cargo run -- build examples/fib.fg --emit fogu-ir         # tokens|ast|fogu-ir|llvm-ir|asm|obj
    cargo run -- build examples/fib.fg --emit llvm-ir -O2   # compare -O0 with -O2
    cargo run -- build examples/fib.fg --stats --emit fogu-ir # metrics and time per phase

| | |
|---|---|
| `fogu app.fg`, or `fogu run app.fg` with options | LLVM compiles it in memory and runs it there: it starts in a moment, writes no file and needs no C compiler (only `link` does). For development and scripts |
| `fogu build app.fg` | a native executable, which runs without `fogu`. To distribute |
| `fogu build run app.fg` | the same, and runs it. In a project, or with `-o`, the executable stays |
| `fogu --compile app.fg` | the executable to distribute, optimised, in `dist/`; `--target linux-arm64,windows-x64` or `all` makes those of other systems |

The first three have the same optimisation options (`-O0` to `-O3`, `-O0` without one). What comes after the file goes to the program (after `fogu run app.fg`, what begins with `-` needs a `--` before it), and the exit code of the program is that of `fogu`. `fogu jit` is the old name of `fogu run`.

    fogu app.fg a b                  # a file that begins with `#!/usr/bin/env fogu` also runs by itself
    fogu .                            # the project of this folder; also another folder: fogu ./tools
    fogu -e 'print("hi")'             # code, which can use all of `std`
    fogu -p 'std.math.sqrt(2.0)'      # the value of an expression

While you write a program:

    fogu --watch app.fg              # runs it again when a .fg, fogu.json or .env changes; also `fogu run --watch`
    fogu dev                          # a script of fogu.json; `fogu new` writes this one

```json
"scripts": {
  "dev": "fogu --watch main.fg",
  "deploy": "scp dist/app \"$SERVER:\""
}
```

A script runs with the shell in the folder of the project, and receives the arguments that follow its name. `fogu .` runs the script `start`, if there is one. The scripts of packages never run. `fogu check --watch` and `fogu test --watch` also exist. When a program is stopped to run again it receives `SIGTERM`, and has 3 seconds to end.

`fogu run`, `fogu build run`, `fogu test` and the scripts read the file `.env` of the project (`NAME=value` per line), which `process.env(name)` gives. The variables that the system already has stay, and `FOGU_DOTENV=0` ignores the file. The executables of `fogu build` do not read it. It can have passwords: `fogu new` leaves it out of git.

`fogu build --target <system>` compiles for another system or processor: `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` (static: they run on any Linux, with nothing installed), `linux-armv7` and `linux-armv6` (static, for 32-bit ARM: see below), the same two with `-gnu` (with the C library of the system), `x86_64-pc-windows-gnu`, `x86_64-apple-darwin` or `aarch64-apple-darwin`. In a project the executable goes to `build/<target>/`. LLVM is ready for all of them; the C compiler that links is another one:

For a Raspberry Pi, compile on your computer and copy the executable, which needs nothing there:

| System of the Raspberry Pi | |
|---|---|
| 64 bits (Pi 3, 4, 5, Zero 2) | `fogu build app.fg --target linux-arm64`; `fogu` itself also runs there, with the download `linux-arm64` |
| 32 bits, Pi 2 or later | `fogu build app.fg --target linux-armv7` |
| 32 bits, any of them (also the first and the Zero) | `fogu build app.fg --target linux-armv6` |

`uname -m` says which: `aarch64`, `armv7l` or `armv6l`. The 32-bit targets are linked with `zig`; in them, `int` still has 64 bits, `size_t` of C is `usize`, and dates of files after January 2038 are wrong. `fogu` itself does not run on a system of 32 bits.

`fogu build app.fg --target wasm32-wasi` makes `app.wasm`, a program for WebAssembly, which node, wasmtime or a browser runs. It is experimental, and has no tasks and no network: [docs/WASM.md](docs/WASM.md).

- between two Macs, the one of Apple already does it;
- for Linux and Windows, the cross compiler of GCC (`x86_64-linux-gnu-gcc`, `aarch64-linux-gnu-gcc`, `x86_64-w64-mingw32-gcc`);
- for any of them, if that one is missing, [zig](https://ziglang.org/download), or a C compiler in `FOGU_CC` that compiles for that system.

An executable for Windows has an icon: that of Fôgu, or the one of `"app": { "icon": "..." }` in `fogu.json` (`docs/PACKAGES.md`). Those of macOS and Linux have no place for one, and do not change.

The exit code is 0, or 1 after an error. `FOGU_MEMCHECK=1` makes the program report how many values are still alive when it ends.

The programs in `examples/` declare what they print in comments (`// expect-out:`, one per line) and the exit code (`// expect-exit:`). `scripts/smoke.sh` checks them in JIT and native.

## Releases

Pushing a tag with the version that `fogu --version` prints builds, tests and publishes the compiler for Linux, macOS and Windows, with the VS Code extension (`.github/workflows/release.yml`). The version is `VERSION` in `src/driver/cli.rs`, and also in `Cargo.toml` and in `package.json` and `package-lock.json` of `editors/vscode`, which has the same version:

    git tag v0.9.1 && git push origin v0.9.1

`scripts/package.sh macos-x86_64` makes the same package locally, in `dist/`. A program compiled with `fogu` needs a C compiler (`cc`) on the machine that builds it.

| Platform | |
|---|---|
| `linux-x86_64`, `linux-arm64` | need glibc 2.35 or newer: Ubuntu 22.04, Debian 12 |
| `macos-x86_64`, `macos-arm64` | |
| `windows-x86_64` | a `.zip`; programs need MinGW-w64 (`gcc`) or `clang` |

Download the file of your platform from [Releases](https://github.com/Edmilson-Soares/fogu/releases):

    tar -xzf fogu-<version>-<platform>.tar.gz
    mkdir -p ~/.fogu/bin && mv fogu-<version>-<platform>/fogu ~/.fogu/bin/
    export PATH="$HOME/.fogu/bin:$PATH"

The executables are not signed by Apple: macOS blocks one that was downloaded with a browser until `xattr -d com.apple.quarantine ~/.fogu/bin/fogu`.

On Windows, extract the `.zip` and put `fogu.exe` in a folder of the `Path`. For the programs, `winget install BrechtSanders.WinLibs.POSIX.UCRT` installs MinGW-w64.

LLVM is inside the executable. 32-bit ARM needs a port first (`docs/PLAN.md`).

To build the compiler itself on Windows, in Git Bash, with Rust, the C++ tools of Visual Studio, `clang-cl` and 7-Zip: `scripts/setup_llvm.sh` and then `CC=clang-cl scripts/install.sh` (Cargo: Bazel is not set up for Windows).

## Projects and packages

    fogu new hello && cd hello
    fogu run                          # no file: the project says where it starts
    fogu test                         # the tests of the files *.test.fg
    fogu fmt                          # the usual layout: indentation, spaces, blank lines (--check: only say)
    fogu add user/repo@^1.2.0         # a library from GitHub; also any git URL, an archive or ./folder
    fogu --compile                    # dist/hello: the executable to distribute

The details are in `docs/PACKAGES.md`.

## License

MIT, in `LICENSE`. The compiler, and the programs that it makes, also have code of others (LLVM in the compiler; the standard library of Rust and its crates; the crates of the runtime, and in a program with TLS rustls and ring; musl in the programs for Linux musl, and the C runtime of mingw-w64, winpthreads and libunwind in those for windows-gnu): their notices are in `THIRD_PARTY_LICENSES`, and they go with the executables that you distribute.

## VS Code

`editors/vscode` has the extension: highlighting, errors while typing, run, outline, definitions and completion.

    cd editors/vscode && npm ci && npm run package && code --install-extension fogu-lang.vsix

It finds `fogu` in the `PATH`, in `~/.fogu/bin/fogu` or in the setting `fogu.path`.

## Optimizer options

With no options, `fogu` runs the Fogu IR optimizer and its own SSA (pruned `mem2reg`).
`--gvn` and `--sccp` are optional; `--no-ssa` keeps variables in slots (diagnostics);
`--no-opt` turns off all of Fogu's own passes. `--fogu-opt` and `--ssa` are the explicit forms
of the normal configuration. Details, and what the passes do not see yet, in `docs/PIPELINE.md`.

    python3 bench/bench.py          # benchmarks (use `cargo build --release`)
