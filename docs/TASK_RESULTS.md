# RFC: task results

**Status: implemented after Fogu 0.9.0-beta.1, not released yet.** The guide is in `M4.md`; this document has the reasons.

`fg f()` gives back a handle, and `<-` on it waits for the result of `f`:

```
const a = fg loadUser(1)
const b = fg loadOrders(1)

const user, err = <-a
const orders, err2 = <-b
```

Fogu keeps one model of concurrency: `fg` launches, `<-` receives, channels connect tasks. There is no `async` or `await`.

## 1. Problem

In 0.9.0-beta.1 the result of `fg f()` is discarded, and a function that returns `(T, error)` cannot be launched, because its error would be lost. To get a result back, a program creates a channel and writes a function that sends on it. A channel cannot carry `(T, error)` either, so the pair needs a struct of its own.

## 2. Rules

### Launching

1. `fg f(x)` may be used as an expression. Its value is a handle of type `task<T>`, where `T` is what `f` returns: `task<int>`, `task<(User, error)>`, or `task` for a function without a result.
2. What a task takes does not change: copies and moved values, never references, pointers or `str` (`M4.md`).
3. `fg f(x)` as a statement works as before, and its result is discarded. With a function that can fail it is still a compile error.
4. When the task runs does not change: right away on one core, or when a core is free with `FOGU_CORES`.

### Receiving

5. `<-t` waits for the task to end and gives its result, which now belongs to whoever receives it.
6. The result is a `T`, not a `T?`. A channel gives `T?` because it can be closed; a task always ends with a result, or the program ends.
7. A result `(T, error)` follows the rules of a call that can fail: `const v, err = <-t`, or `(<-t)?` to propagate. The parentheses are needed because `<-t?` means `<-(t?)`; the compiler should suggest them.
8. For a `task` without a result, `<-t` is a statement that only waits. It gives no value, no `nil` and no error, and using it as a value is a compile error.
9. A function without a result and a function that gives `nil` stay different: the first is a `task`, the second a `task<T?>` whose result may be `nil`.
10. A function that gives no value but can fail is received with `const _, err = <-t`, or `(<-t)?`. Its handle has an inferred type, because the language has no name for that result.

### Ownership of the handle

11. A handle has one owner, like a `String`. `<-t` moves it, so receiving twice is the existing error `use of moved value 't'`. Two tasks cannot wait for the same result.
12. A handle can be a local variable, a parameter, a result, and an argument of another `fg`. In this version it cannot be a field, an element of a list or map, a value in a channel, a top-level variable, or something that a function value keeps. These limits also keep handles from forming cycles (section 5). Waiting for many tasks belongs to the task groups RFC.

### `select`

13. A handle can be in a receive case. Only the case that is chosen consumes it:

```
select {
    case user, err = <-a: show(user, err)
    case <-timeout(2s): print("too slow")
}
```

14. `case v, err = <-t` is new syntax, for results that can fail.
15. In the other cases the handle is still valid. After the `select` it counts as moved if any path that gets there consumed it, as with `if` today. So this is accepted, because the case that receives leaves the loop:

```
while true {
    select {
        case user, err = <-a: return show(user, err)
        case <-timeout(2s): print("still waiting")
    }
}
```

Without the `return` it is refused: the next turn could receive `a` again.

16. The handle of a case is a variable. `case x = <-fg f()` is refused, because the task would be lost if another case were chosen.

## 3. Handles that nobody receives

| Situation | What happens |
|---|---|
| The handle of a function that can fail is never used | compile error, as for an `err` that is never used today |
| `const _ = fg f()` | explicit discard: the task goes on, and its result and its error are freed with no message. It is not a receive, and does not wait |
| A handle leaves scope on some path without being received | the task goes on; its result is freed when it ends |
| The same, and the task ends with an error | the result is freed, and the error is written to stderr, once, with the function, the place of the `fg` and the original message |
| `main` ends first | as today: the tasks do not run again and what they had is reclaimed. A task that had not ended has no error to report. With several cores, whether it had ended is a matter of time |

A function can also return only an `error`. Here a result of type `error` counts as a function that can fail, and one that is not `nil` as a task that ended with an error. 0.9.0-beta.1 accepted `fg f()` for such a function and lost the error; it is now refused, as for `(T, error)`.

**Why not a compile error on every path.** The most common use would be refused:

```
const a = fg loadUser(1)
const b = fg loadOrders(1)
const user = (<-a)?       // leaves the function here if it fails, with b not received
const orders = (<-b)?
```

**Why not wait at the end of the scope.** The error of `a` would arrive only after `b` ended, and a task that never ends would hang the function without a visible reason. Task groups can offer that wait explicitly.

**Why not end the program.** The function already returned the first error to someone who may handle it. A second one, from work that was abandoned, should be seen but should not decide for them.

When cancellation exists, abandoning a handle could also ask the task to stop. That is for the cancellation RFC to decide.

## 4. States of a handle

Two sides use the block of a handle: the task, which ends, and the owner, which receives, abandons or discards. Each one leaves it once, and **the second to leave does what is left to do**. That is what makes every error reported at most once and every result freed exactly once.

| State | Task | Owner |
|---|---|---|
| `running` | runs | has the handle, and may be waiting |
| `completed` | ended, result in the block | has the handle |
| `abandoned` | runs | left without receiving |
| `discarded` | runs | left with `_` |
| `consumed` | ended | received the result |

| From | Event | To | What is done |
|---|---|---|---|
| `running` | the task ends | `completed` | keeps the result; wakes the owner if it waits |
| `running` | the owner abandons | `abandoned` | nothing |
| `running` | the owner discards | `discarded` | nothing |
| `completed` | the owner receives | `consumed` | moves the result to the owner; frees the block |
| `completed` | the owner abandons | end | reports the error, if there is one; frees the result and the block |
| `abandoned` | the task ends | end | reports the error, if there is one; frees the result and the block |
| `discarded` | the task ends | end | frees the result and the block |

No other transition exists. `const _ = fg f()` on one core may find the task already `completed`; it then frees everything with no message.

- **Each transition is one step**, made with the lock of the block, as in channels, and never by checking separate flags. If the task ends with an error at the moment the owner abandons, one of the two is second, and that one reports.
- **An error in `completed` is not reported** while the owner can still receive it.
- **Waiting is part of `running`:** the owner leaves its `Op` in the block. In a `select` another case may win; `Op::claim` decides which, and the owner then takes its `Op` out of the block before going on.
- **When `main` ends**, its handles leave scope as in any function, so a `completed` error that nobody received is reported. After that no task runs again, and nothing more is reported.

### The result

The result never points into the stack of the task, which is reused when the task ends. It moves twice: from the task to the block, and from the block to the owner. A `String`, a list, a map or a struct is already an address of memory outside the stack, so what moves is the address and nothing is copied. References cannot be returned, as today, and a `str` that leaves a function is always a literal.

## 5. Errors and deadlock

- An error that ends the program, such as an index out of bounds, still ends it from any task. `<-` receives only errors that were returned.
- **Handles alone cannot form a cycle.** Order the tasks so that each comes after all its descendants, and after the tasks that its creator launched before it, with their descendants. A task can only have a handle of a task that comes before it in this order:
    - of a task that it launched itself;
    - given to it when it was launched, so already held by its creator at that moment;
    - inside a result that it received, which was held by a task that comes before it.

  Every wait therefore goes backwards, and none can close a circle.
- This depends on rule 12. A handle in a channel, in a top-level variable or in a shared function value could reach a task that is already running, and the argument would fail. Whoever relaxes that rule has to look at this again.
- Cycles that also use channels are still possible, and the existing detection finds them. Its message mentions both: "waiting on channels or tasks".

## 6. Implementation

The runtime needs a small block for each handle: its state, the result (one value, or a value and an error), who waits, and the function and place of the `fg` for the message.

| Part | Change |
|---|---|
| `parser.rs` | `fg` in an expression, `task<...>` in a type, `case v, err = <-t`. `fg` and `task` are still not reserved words |
| `check.rs` | the type `task<T>`; `<-` on it; where it may be stored; the handle that is never used; `fg` with a function that returns only `error` |
| `own.rs` | `<-` consumes a handle and borrows a channel; the join after `select` |
| `cores.rs` | a task launched with a handle follows the same rule for leaving the first core |
| `lower.rs` | the task writes its result in the block; the end of the scope abandons the handle |
| `runtime/handle.rs` | the block, and waking who waits with the `Op` that channels and `select` use, which already works between cores |

A program that does not use handles must give the same Fogu IR as before.

The runtime comes first, because it can still change the design. Each phase has its tests, with sanitizers where there are several cores; they are not left for the end.

| Phase | Work | Done when |
|---|---|---|
| 1 | states, and the report of errors | every transition of section 4 has a test in Rust; no result is freed twice or lost |
| 2 | storing and moving the result | values of every kind outlive their task |
| 3 | waiting and waking with `Op` | it works between cores, with no lost wake-up and nothing from ThreadSanitizer |
| 4 | parser, types and ownership | receiving once and abandoning are checked by the compiler |
| 5 | `select` | only the case that wins consumes the handle |
| 6 | the whole, in JIT and native | the same results in both, without leaks; the same Fogu IR for programs without handles |

## 7. Tests

1. Results of each kind: number, `String`, list, struct, `T?`, `(T, error)`, `(nil, error)` and none.
2. The task ends before `<-`, and after it.
3. Compile errors: receiving twice, receiving in a loop, a handle that is never used, and each forbidden place of rule 12, and `<-t` of a `task` used as a value.
4. Each row of section 3, looking at stderr and at the memory.
5. `select`: result first, timeout first, waiting again in a loop, and the loop of rule 15 without the `return`, which is refused.
6. A handle given to another task, before and after its own task has ended.
7. A deadlock with a task and a channel.
8. A task that ends with an error at the moment its handle is abandoned, many times and on several cores: one message each time, never two and never none.
9. A program that uses no handles: the same Fogu IR.
10. All of these in JIT and native, with one core and with several, without leaks, and with ThreadSanitizer.

## 8. Decided

1. An abandoned task that fails writes to stderr, once, and the program goes on (section 3).
2. `<-t` gives `T` and not `T?` (rule 6).
3. Handles cannot be in lists or maps until task groups exist (rule 12).

## 9. After this

1. **Cancellation:** cooperative, with propagation and release of resources.
2. **Task groups:** waiting for many tasks, and what to do when one fails.
3. **Stacks:** measure before changing. Each task reserves 512 KB of address space, but the system only gives memory to the pages it touches. The cases to study are 32-bit systems, where address space is short, and tasks that once went deep and keep those pages.
