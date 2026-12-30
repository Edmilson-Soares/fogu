# After `off`, a signal is ignored

- **Property:** `nobody listens to s  =>  s has its normal effect`.
- **0.9.2:** false, and documented: "A signal that the program listens to does not end it any more, also after `off`".
- **Why it hurts:** a program cannot say "I heard the first one, let the second one end me". While it waits in its cleanup, each `SIGTERM` and Ctrl+C is taken and dropped in silence: after `signal.wait()` two more `SIGTERM` did nothing during the 4 s of the cleanup. The second signal ends the program only when it computes.
- **Rust:** the standard library has no signals.
- **C:** `signal(SIGTERM, SIG_DFL)` gives the normal effect back. Go has `signal.Reset`.
- **Solution:** when `off` takes out the last listener of a name, the runtime puts back the handler that was there before (`fogu_signal_watch` needs its inverse). A signal that is already waiting to be read is sent again. Cost: one function in the runtime for each system. Programs that use `off` to ignore a signal need another way: `signal.on(name, fn(s) { })`.
- **Not known:** what Windows does here; it was not run.
- **Review:** the page says it, so `off` stays: the solution is a function more, `signal.reset(name)`, and the program changes with it.
