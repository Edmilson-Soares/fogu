# Any task unlocks the mutex of another one

- **Property:** `unlock(m) by t is accepted  =>  t locked m`.
- **0.9.2:** false. A task that never called `lock` unlocks it, with no message, and then two tasks can be inside. An `unlock` too many is only an error if nobody has the mutex.
- **Documents:** `STDLIB.md` says "one task at a time" and nothing about who may unlock. The comment in `std/sync.fg` says "between `lock` and `unlock`".
- **Rust:** does not compile: only the guard unlocks, and it does not go to another thread.
- **C:** `PTHREAD_MUTEX_ERRORCHECK` gives `EPERM`; the default kind is undefined.
- **Solution:** keep the task that has the permit in the channel of the mutex, set it in `fogu_sync_take` and when the permit is handed on in `fogu_sync_give`, and end with `unlock of a mutex that another task locked`. `current()` already gives the number of a task. Only for `Mutex`: a permit of a `Semaphore` may be given back by another. Cost: one field and one comparison.
- **Not known:** whether some program gives a locked mutex to another task on purpose, as Go permits. A `Semaphore(1)` does that.
- **Review:** a program that gives a locked mutex to another task works today, Go permits it and the page does not forbid it: first the rule, then the check. The number of a task is an address that is used again, so a new task could pass for one that ended.
