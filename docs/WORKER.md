# `sync.Worker`: the design

**Not available yet.** The runtime has its part (`crates/fogu-std/src/runtime/worker.rs`, not tested), and the compiler has nothing of it. This is what was decided, so that it can be written.

```
const w = sync.Worker(work)?                            // a function
const p = sync.Worker("./primes.fg", { queue: 8 })?     // a file, compiled into the program
print(w.call(10)?, p.call("count", 1000)?)
w.close()
```

A worker is a thread with a core of its own. Calls run one at a time and in order, and who calls waits without stopping the other tasks. The tasks that a worker starts stay in it, and go on between the calls.

## What can be a worker

- A function of the program, or one written in the call. It cannot capture local variables.
- A file whose path is a literal, relative to the file with the call. It is compiled into the program.
- Code in a text, or a path only known at run time, is a compile error: the program has no compiler.

## Separate variables

Each worker of a file has its own top-level variables:

- `modules.rs` loads the file and what it imports again, as other modules. Modules without top-level variables, and which import only such modules, are shared with the program, so their structs are the same type on both sides.
- The variables live in a block of the worker (`fogu_sync_variables`) and not in globals of the executable. A function generated for each file gives them their values at the start and frees them at the end.
- The top level of a worker file is checked before that of the program, because `call` needs its variables to be known.

`cores.rs` then refuses what would share memory. It follows calls, tasks and the functions created inside what a side reaches:

- a worker made of a function may read the `const` of the program, but no variable that changes, nor a `const` with functions, nor `fogu:signal`;
- the program does not reach the variables of a worker file, nor a worker file those of the program.

## The type and `call`

`Worker` is a `shared struct` (`docs/M4.md`). Its type also says which function or file it is, so `call` is resolved by the compiler:

- the function is instantiated with the types of the arguments of each call. For a file, the first argument is the name, as a literal;
- the result is `(T, error)`. An error that the function returns is the error of the call;
- arguments and results are copies; what is new moves. Channels are shared. Functions, references and pointers are refused, also inside other values;
- a pack has the place of the result, whether the arguments were taken, and the arguments. A function generated for each call (`Run` in `worker.rs`) runs with it.

Members as in Fogu 0.8: `close()`, `closed`, `source`, `core`, `queue` (1024 if not given), `queued`, and `done`, a channel that gives `{reason, message, code}` once. `reason` is `closed`, `failed` or `exited`.

## Errors

- A run-time error, or a deadlock, in a call is the error of that call, and the worker goes on.
- In another task of the worker it ends the worker (`failed`), and so does `process.exit` anywhere in it (`exited`). The calls that wait, and the next ones, get an error that says so.

## Differences from Fogu 0.8

- A run-time error in a background task ends the worker.
- A call that waits for ever is only reported when all the cores wait.
- What a failed call held stays in memory until the program ends, and so do the sockets that a worker left open.
- A stack overflow ends the program.

## Before it can be used

- `fs` and `process` keep state for the first core only (`crates/fogu-std/src/system`): it has to be per thread, or have a lock.
- Tests: 1, 2, 4 and 16 cores many times, leaks, errors inside calls, many workers, and the programs of Fogu 0.8 (`tests/spec/sync_worker*.fg`, `worker_*.fg`).
- A measurement, on a quiet machine, that workers that compute use several cores.

With `any`, options can come in a variable, and a call can use a name only known at run time, with results of several types.
