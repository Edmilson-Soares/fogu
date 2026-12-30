# WebAssembly

**Experimental.** `fogu build --target wasm32-wasi` writes a `.wasm`: a whole program, with the runtime and the modules that it uses, for a system with WASI preview 1, such as node, wasmtime or a browser with the functions of WASI. What it cannot do is refused when compiling, and is below.

    fogu build app.fg --target wasm32-wasi -O2     # app.wasm

The long name is `wasm32-wasip1`; `wasm` and `wasi` are the same. `fogu --compile --target wasm32-wasi` puts it in `dist/`; `--target all` does not make it. It is linked with the linker of `zig`, or with `wasm-ld` of LLVM, if `FOGU_CC` is another compiler. The C library is in `fogu`: nothing else is needed.

## To run it

With node, which has WASI (`node:wasi`, that node also calls experimental):

    node scripts/wasm-run.mjs app.wasm one two                # the arguments; the environment is that of node
    node scripts/wasm-run.mjs --root folder app.wasm          # `folder` is `/` for the program

With wasmtime:

    wasmtime app.wasm one two
    wasmtime --dir folder::/ --env NAME=value app.wasm

In a browser, some library has to give the functions of WASI, such as `@bjorn3/browser_wasi_shim`:

```js
import { WASI, File, OpenFile, ConsoleStdout, PreopenDirectory } from "@bjorn3/browser_wasi_shim";

const files = new PreopenDirectory("/", new Map([["data.txt", new File(new TextEncoder().encode("hello"))]]));
const wasi = new WASI(["app"], [], [
  new OpenFile(new File([])),                                       // the input
  ConsoleStdout.lineBuffered((line) => console.log(line)),
  ConsoleStdout.lineBuffered((line) => console.error(line)),
  files,
]);
const module = await WebAssembly.compileStreaming(fetch("app.wasm"));
const instance = await WebAssembly.instantiate(module, { wasi_snapshot_preview1: wasi.wasiImport });
const code = wasi.start(instance);
```

The program runs to its end before the page goes on: a long one goes in a `Worker` of the page.

## What works

Numbers, with the checks of overflow, division and range; text, lists, maps, structs, classes, closures, `any`; errors with `?`, `defer`; `print`; arguments, environment, input and exit codes; files, in the folders that the system gives; clocks, waiting, random numbers; channels, when the same task sends and receives. A fatal error has the same message and place as in the other systems, and the code 1. `FOGU_MEMCHECK=1` works.

Of `fogu:*`, what needs none of the list below: `crypto`, `password`, `jwt`, `json` and the other formats, `regex`, `html`, `markdown`, `zip`, `excel`, `image`, `plot`, `fs`, `path`, `log` and more.

What is different:

- `process.os` is `"wasi"`, and `process.arch` `"wasm32"`.
- There are no process numbers: `process.pid` is a random number, different each time that the program runs.
- Files are only in the folders that who runs the program gives. The current folder is `/`, and `fs.tempDir()` is `TMPDIR`, or `/tmp`, which has to exist.
- The zone of the system is not known: local time is UTC.
- The memory is at most 4 GiB. `int` has 64 bits, and `usize` in `extern fn` has 32.
- The end of the stack: the system that runs the program ends it, with its own error (`Maximum call stack size exceeded`, `memory access out of bounds`), and not with `error: stack overflow`. The stack is below everything else in the memory, so what goes past its end leaves the memory, and never writes over data. As the program does not go on, lines that it had not written yet (the output is not a terminal) are lost.
- wasmtime only gives the exit codes below 126 as they are.

## What is refused

`fogu build` follows what the program can reach from `main`, also inside the modules. It gives an error, with the place in the program, for:

| | |
|---|---|
| `fg`, and what uses tasks | `sync.Worker`, and functions of the modules that start one |
| the network | `fogu:http`, `fogu:net`, `fogu:tls`, `fogu:websocket`, `fogu:socketio`, `fogu:grpc`, `fogu:webrtc` |
| other programs | `process.run` and `process.spawn`, `fogu:shell`, `fogu:ssh` |
| signals | `fogu:signal` |
| `process.execPath()` | WASI does not say where the program is |
| the strength of a password in `fogu:security` | the library asks the time to JavaScript, which only a browser has |

    error: WebAssembly has no tasks ('fg')
     --> app.fg:3:5

A method of an `any` is only known when the program runs. If the program calls one, every method of its structs counts as reached.

`link` of `fogu.json` takes C, which is compiled for WebAssembly, and `.a` or `.o` files that are already for it. Libraries of the system, Rust, Zig and Go are refused. WebAssembly checks the types of each call, so an `extern fn` with other types than those of the function in C does not link: `size_t` and `long` have 32 bits there.

## Tasks

A task has its own stack, and changes to another one when it waits. A program for WebAssembly cannot see its stack of calls, so it cannot do that by itself. Running a task to its end when somebody waits for it is not the same: two tasks that send to each other would never end. What would be right, on one core:

- **The stack switching of WebAssembly** (`cont.new`, `resume`, `suspend`), which is a proposal: when the engines have it, `runtime/system/wasm.rs` needs only `Stack::new` and `switch`, as in the other systems. This is the way that asks for less.
- **Asyncify** of Binaryen rewrites a finished `.wasm` so that its functions can leave and come back. It works in any engine, but is another tool, not in LLVM, and makes what can wait larger and slower.
- **Coroutines of LLVM**: each function that may wait becomes one. It needs nothing after LLVM, but it also reaches the functions of the runtime that call the program.

Until one of them is done, `fg` is refused.

## Sizes

At `-O2`, and compressed with gzip, which a web server does:

| | bytes | with gzip |
|---|---:|---:|
| `print("hello")` | 98,350 | 37,540 |
| a list, a map and text | 117,602 | 45,171 |
| `fogu:json` and `fogu:fs` | 243,095 | 97,812 |
| `tests/std/excel.fg` | 2,483,460 | |

Of the first one, most is the runtime: `print`, the end with an error, and the C library under them.

## What is missing

- Tasks, and with them the network: preview 1 of WASI cannot open a connection. Preview 2 can.
- `export fn`: a library that JavaScript calls, without `main`. The numbers are the easy part (`int` is a `BigInt` there). The values of the module have to be ready before the first call, a fatal error must leave the library unusable and not half done, and text needs a format for both sides. So it is not simple, and is not there.
- `fogu run` and `fogu test` for WebAssembly: `scripts/wasm.sh` runs the tests of the language.
- Debug information: the names of the functions are in the file, and the lines are not.

## How it is tested

`scripts/wasm.sh` compiles the programs of `tests/m1` to `m5`, `any` and `std`, runs them with node at `-O2` and `-O0`, and compares output, exit code, error and the memory left. A program is the same, or refused for a reason above; anything else is a failure.

On 2026-12-30, with node 26.13.1 on macOS x86_64, at both levels: 376 programs, 273 the same, 102 refused (87 of them for `fg`), 1 ended by the system because its stack ends (`m3/err_main_stack`), 0 failures. 9 of the refused ones have tasks only at the end, and run too with those as calls: the same. By hand, a program with arguments, environment and files ran in wasmtime 52.0.1, and in `@bjorn3/browser_wasi_shim` inside node; no real browser was tried.

The linker refuses a function of the runtime that the compiler declares with other types (`--fatal-warnings`), and a call by address with other types ends the program: each was wrong in one or two places, which no other system shows.
