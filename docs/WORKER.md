# `sync.Worker`

A function that runs beside the program, one call at a time, on another core if there is one.

```fg
import * as sync from "fogu:sync"

fn work(n: int): int { return n * n }

fn main() {
    const w = sync.Worker(work)
    print(w.call(10)?)          // 100
    w.close()
}
```

- `w.call(...)` takes the arguments of the function and waits for the result. The other tasks go on meanwhile.
- Calls run one at a time, in the order in which they came, whatever task makes them. For several at once, make several workers, or start tasks with `fg`.
- The result is `(T, error)`: an error that the function returns is the error of the call, with its code. A function that returns nothing, or only an error, gives an `error`.
- `w.close()` lets the call that runs end. Those that wait, and the next ones, get an error with the code `CLOSED`.
- `w.closed` says if it is closed, and `w.queued` how many calls wait.

The compiler checks each call: the number and the types of the arguments are those of the function. A worker can be sent to other tasks, as a channel.

## What can be a worker

A function of the program, or one written in the call: `sync.Worker((a, b) => a * b)`. It runs on another core, so it cannot capture local variables, nor reach what only one core may change: a global `let` that changes or has an owner, a file, a process. A global `const` can be read. The compiler refuses the others and says why.

The arguments and the result are copied or moved, as in a channel. Channels and the other types of `fogu:sync` can be arguments, and are shared.

With one core (`FOGU_CORES` not set) it works in the same way, without anything running at the same time.

## Differences from Fogu 0.8

- Only functions: not files, nor code in a text. So there are no separate variables for each worker.
- A mistake that stops a program (an index out of the list, a division by zero) stops all of it, also inside a worker: in 0.8 it was the error of the call.
- There is no `queue`, `done`, `source` or `core`.

## How it is made

`Worker` is a `shared struct` of `std/sync.fg`: a channel with a lock, whose permit is the turn. The compiler writes, for each `call`, a hidden function that takes the turn, runs the function and gives the turn back, and starts it as a task that prefers a core without work (`fogu_spawn_worker`). The result comes as that of any task.
