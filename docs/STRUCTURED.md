# Structured concurrency

**Status: experimental in 0.9.3.** `sync.group` and `Mutex.with`, both written in `std/sync.fg`. There is no new syntax, no change to the compiler or the runtime, and what existed before means the same.

```
const stop = sync.Cancel()
const err = sync.group(stop, (g) => {
    g.run(() => load("users", stop, out))
    g.run(() => load("orders", stop, out))
    return nil
})
```

When `sync.group` returns, **every task launched with `g.run` has ended, and every failure of theirs is in `err`**.

## 1. What `fg` alone guarantees

Each answer is from a small program, run with `FOGU_CORES` 1 and 4 with the same result.

| Question | Answer |
|---|---|
| The function that launched a task ends | the task goes on. Nobody waits for it |
| `main` ends | the tasks do not run again. **Their `defer` do not run either**; the memory is reclaimed |
| An error that is returned, and its handle is received | it arrives |
| The handle left its scope before | one line in stderr when the task ends, and the program goes on, with exit 0 |
| `const _ = fg f()` | lost on purpose, with no message |
| An index out of bounds and the like, in a task | ends the whole program, exit 1 |
| **A task that would fail after `main` ended** | lost: exit 0 and no message |
| **A task that failed, and whose handle is in another task that still runs when `main` ends** | lost: exit 0 and no message, although the error existed. (`exit(0)` does report it) |

So a program can end with 0 and lose a failure, in the two cases in bold. `docs/TASK_RESULTS.md` (section 3) says so for the first; the second follows from its section 4, "nothing more is reported", and is easy to miss:

```
fn fails(): error { return error("disk full") }
fn holds(t: task<error>) { sleep(50)  const e = <-t  print(e) }
fn main() { fg holds(fg fails())  sleep(10)  print("main ends") }   // exit 0, only "main ends"
```

The opposite also happens, and is a defect that is not corrected here: on several cores, an error that nobody received may be told **twice**, when another core ends the program with an error while the task that has the handle leaves it (`runtime/handle.rs`: `end` reports it although `report_pending` already did). `scripts/states.py` found it.

What a `Cancel` leaves, when a task sees it and returns:

- `defer` runs, and what the task had is freed. A connection is closed if a `defer`, or the end of its owner, closes it.
- A mutex stays locked if its `unlock` was after the `return` and not in a `defer`.
- `stop.cancelled` is true a moment before `stop.done` is closed. On several cores, a task that sees the first and then looks at `done` in a `select` with `default` may take the `default` (1 time in 2000, with a program made for it).
- A task that waits for something else does not see it: `<-c`, `m.lock()`, or a read of a connection. For a channel there is `select` with `stop.done`; a read ended only when the other side closed.

## 2. What was missing

`WaitGroup` waits but has no errors, and its `wait` can be forgotten. `<-t` has the error, but a `?` between two of them leaves the second without anyone. `Cancel` asks, but someone has to call it. The three together give the guarantee, if every program writes the same fifteen lines without a mistake. `sync.group` is those lines.

## 3. The form, and why

- **A function that takes the body**, not an object with `wait()`. The wait cannot be forgotten, and a `?` inside the body leaves only the body: the group still waits.
- **It returns `error`**, so the compiler already refuses to ignore it.
- **`g` is a reference.** The rules that exist refuse to keep it in a function value or to give it to a task, so nothing can be launched in a group that ended. Its type is not exported: a group without its wait cannot be made. A function that helps takes it as a parameter without a type (`fn more(g) { g.run(...) }`).
- **The tasks return `error`.** A handle cannot be in a list or a field, and an `error` cannot go through a channel, so the group keeps the text and the code. Results go through a channel or an `Atomic`.
- **`stop` is a parameter**, the `Cancel` that exists. The same one in an inner group makes a tree that stops together; a new one keeps a failure from asking the outer tasks. A limit of time is `stop.cancelAfter(5s)`.
- **All the failures are in one error.** The first has its code, and its text comes first; the others follow after `; `. A task that ends because it was asked to should return `nil`, or it adds to the text.

`m.with(fn(): error)` locks, runs and unlocks, also when the function fails. It answers `limitations/cases/tasks/mutex-left-locked` for those who use it. `lock` and `unlock` stay as they were, and so does `defer m.unlock()`, which is still the form for a function that gives a value.

## 4. Limits

- Nothing is ended by force. A task that never looks at `stop` makes the group wait for it, for ever if it never ends. If every task of the program waits, it is the usual deadlock error.
- The fields of `g` can be seen, because the language has no private ones. They are not part of what it promises: `g.run` is.
- Only the tasks of `g.run` count. One launched with `fg` inside them is as in section 1.
- An error that stops the program, and `exit`, do not wait for the group.
- The place where an error was made is not kept, only its text and its code. A code that is not of the first failure is lost.
- `() => error` is one type. If a function value of that type anywhere in the program uses a global that changes, a file or a process, the tasks of all the groups stay on the first core (`src/frontend/cores.rs`).
- `m.with` inside `m.with`, with the same mutex, waits for itself, as `lock` does.

## 5. How it was tested

`tests/std/sync_group.fg`, in memory and as an executable, with leaks, on 1 to 16 cores; five programs that have to be refused (`cerr_sync_group_*`, `cerr_sync_with_ignored`); and `scripts/states.py`, whose model has `sync.group` and `m.with` and goes through every order of the steps of small programs.

## 6. Not known

- Whether one text for many failures is enough, or programs need a list.
- How much a group costs: each task has a function value besides what `fg` has. Not measured.
- Whether the rule about the first core surprises programs that read files in one group and compute in another.

## 7. Proposed for later, and not implemented

| | Cost | What it breaks |
|---|---|---|
| when `main` ends, report the errors of the tasks that ended, whoever has the handle | small, in the runtime: the list exists (`handle::report_pending`) | a program would write lines in stderr that it does not write today |
| reads of connections, `lock` and `<-` that see a `Cancel` | one more case in each wait of the runtime | nothing, as another form of the call |
| handles in lists, and a group with results of a type | the argument that handles alone never make a circle (`TASK_RESULTS.md`, section 5) has to be made again | nothing |
| a warning for `fg` outside a group | the compiler has no warnings about concurrency | only noise |
| tasks that end with the function that launched them, by default | — | every program that launches a task and returns: not recommended |
