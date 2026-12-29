# The error of a task that ended is lost when the program does not end by `main`

- **Property:** `a task ended with an error and nobody received it  =>  the error is in stderr once, for every end of the program`.
- **0.9.2:** true only when `main` ends. With `process.exit(0)` nothing is said and the code is 0. With an index out of bounds or a deadlock only that message appears. The deadlock is the worst: a task that fails before `wg.done()` gives `deadlock`, and its error, which is the cause, is hidden.
- **Documents:** `TASK_RESULTS.md` says that the report is made when the handle leaves its scope. It does not say what happens with `exit` or a fatal error.
- **Rust:** loses it too: a `JoinHandle` that is dropped says nothing. The case shows a list of pending errors, by hand.
- **C:** nothing.
- **Solution:** a list of handles in the state `Completed` with an error (`runtime/handle.rs`): in at `fogu_task_end`, out when the owner receives or leaves. `fogu_io_exit` and `die` write what is there. Cost: two pointers in the block and a lock, only for tasks that fail. `die` may run with a lock taken or in a handler of a signal: there it must only try the lock.
- **Not known:** whether `exit(0)` with an error pending should also end with 1. The case does not ask for it.
