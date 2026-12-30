# With free cores, `main` stops because it takes the task that it launched

- **Property:** `a core is free  =>  a time that ends at t wakes its task near t`.
- **0.9.2:** false. With `FOGU_CORES=4`, one task that computes and `select` with `timeout(50ms)`: the time was late in 10 of 10 turns here. When the task never ends, `main` never goes on, with three cores asleep.
- **Why:** the one who waits calls `schedule`, which finds nothing ready and takes the new task from `QUEUE` (`start_queued`, `runtime/task.rs`) before the core that was woken gets there. A task does not change cores, so everything that waits in the first core (timers, signals, connections, `main`) waits for the end of the computation. It is a race: with one launch, 2 of 6 runs were on time.
- **Documents:** `M4.md` says that a task that computes keeps its core and that a timer may be late. It also says that a task waits for "a core without work", and here there were three.
- **Rust and C:** threads of the system, which are interrupted. Rust gives 0 late.
- **Solution:** a core where something waits (`main`, timers, `waits`) does not take from `QUEUE` while another core is asleep: it wakes that one. The calls of `sync.Worker` already have a queue that the first core does not take (`WORK`), for this reason. Cost: one wake-up more for a task that is very short.
- **Not known:** with every core computing the wait is still late. That needs points of interruption in loops, a larger design.
