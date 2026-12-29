# A function in C that waits stops all the tasks

- **Property:** `longest wait of the other tasks < time of the call`.
- **0.9.2:** false, and documented (`docs/PACKAGES.md`: "the other tasks of Fogu wait"): a task that wakes each 2 ms waits 303 ms for a `usleep` of 300 ms. A task that reaches a function in C stays in the first core, and with more cores the tasks of that core wait and those already on another go on (3 ms with a `tick` that uses no global variable; here it uses one). Why it hurts: a query in sqlite or a `getaddrinfo` stops a whole server, and nothing in the program shows it.
- **Rust:** the call goes to another thread (`thread::spawn`, or `spawn_blocking` of tokio): 2 ms. **C:** the same with `pthread_create`.
- **Solution:** a declaration that says it: `extern blocking fn sqlite3_step(p: *mut u8): i32`. The call goes to a pool as `FILES` of `runtime/worker.rs` (`Pool::call`), and for the task it is a wait, as `sleep` is. The rules of ownership:
  - numbers and pointers are copied. A `str` is copied into the job: another task may change what it was a view of, and at the end of `main` the stack of the task goes away while C still reads it;
  - `&mut x` of a local is refused as an argument for the same reason; memory of C (`malloc`) is allowed;
  - what is returned is a number or a pointer. Text that belongs to C and is of the thread (`strerror`, `errno`) must be read in the same job, so it needs a function in C around it;
  - the program does not end in the middle of a call (`Effect::Changes`).

  It must not be the default: a library may ask for always the same thread (graphics, some handles), and a short call such as `abs` would cost a change of thread, some microseconds. `extern blocking("db") fn` could give a thread of its own to each name. In the compiler: the parser and the check of `extern`, the point of wait in the analysis of borrows, and a small function for each signature that unpacks the arguments.
- **Not known:** if a warning at run time ("a call to C took 300 ms and stopped 12 tasks") would be enough for a first version. It costs two readings of the clock for each call.
- **Review:** the default `extern fn` goes on stopping its core, so the program changes with the solution and will use `extern blocking fn`.
