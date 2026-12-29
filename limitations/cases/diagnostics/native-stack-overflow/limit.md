# An executable that overflows its stack says nothing and loses its output

- **Property:** `overflow of the stack  =>  an error is written and all that was printed before is in the output`.
- **0.9.2:** true in a task (`error: stack overflow in a task`, code 1), under `fogu test`, and in memory (the handler of the Rust in the compiler). False for the executable of `fogu build`: signal 11, no message, and `before` is lost because it was still in the buffer of the C library.
- **Rust:** says that `main` overflowed its stack and keeps the output (signal 6). **C:** the same as Fôgu: signal 11, silent, output lost.
- **Solution:** the runtime already has it: `watch_main_stack` (`crates/fogu-std/src/runtime/system/unix.rs`), used only by `fogu test`. Call it where `main` begins, for programs with a function that can call itself (the graph of calls says it), and also in memory, so that the message and the code 1 are the same in all modes. For the output: a flag that is set while the runtime is inside a stream; in the handler, `fflush` only if it is not set. Cost: four calls to the system at the start, 2 to 3 µs measured here, 64 KB of reserved memory, and one store for each print.
- **Not known:** a function of C that overflows while it holds the lock of `stdout` without the flag would block in `fflush`: an `alarm` or a write of the message first is needed. Windows was not tried.
- **Review:** `memory/main-stack-overflow` was the same case and is here now. The handler is always installed; with a stack without a limit (`ulimit -s unlimited`) there is nothing to watch.
