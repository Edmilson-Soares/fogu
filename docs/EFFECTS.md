# What a program may use: `fogu check --effects`

**Experimental, new in 0.9.3.** It lists; it does not stop anything: **it is not a sandbox**. A program that says `nothing` was read by the compiler, not locked in. The language has no new syntax, and a program that is compiled without the option is compiled exactly as before.

```
fogu check --effects main.fg          # each function, then the program and each package
fogu check --effects                  # the project of this folder; with --lib, or in a library: what its exports may use
fogu check --effects --json           # one line of JSON
```

## What it says

For each function of the program, which of these it may use, also through all that it calls, and the shortest chain that explains it:

| | |
|---|---|
| `files` | reads, writes or looks at the disk; also the certificates and the fonts of the system |
| `network` | connections, servers, names of machines |
| `processes` | starts, ends or waits for other programs; signals |
| `environment` | variables, arguments, the current folder, the user's temporary folder, the system, the number of cores |
| `clock` | reads the time, or waits (`time.sleep`, `<-timeout(ms)`, the limit of a connection) |
| `randomness` | numbers that nobody can repeat, and `math.random` |
| `foreign` | calls a function in C, or in another language |
| `unsafe` | follows or moves a pointer, or calls C, in the code of the program or of a package (not in the standard modules) |

A `?` means **possible, not certain**. This is part of `examples/workers.fg`, where `worker` calls functions that come from a channel:

```
worker(chan<fn(): int>, chan<int>)  workers.fg:8
    clock?       worker > any fn(): int > fn at workers.fg:13 > fogu:time.sleep > timeout
square(int)  workers.fg:12
    nothing
slow(chan<bool>)  workers.fg:19
    clock        slow > fogu:time.sleep > timeout
```

`certain` is about who is called, not about whether the line runs: what is under an `if` that is never true is listed too.

After the functions comes `all of this program`, and then **one summary for each package**, with what its own functions and its top level may do:

```
== package greet
    files        save > fogu:fs.exists > fogu:fs.kind > fogu_io_kind
    clock        top level of lib.fg > fogu:time.now > fogu_time_now
    and all that the functions that it receives use
    not looked at (nothing calls them, and they have parameters without types): loose
```

- *the functions that it receives*: the package calls functions that others give it. What those do belongs to who wrote them.
- *not looked at*: the compiler reads a function without types only where it is called, so it does not know what this one would do. In this program it does nothing, because nothing calls it.

With `--json`: `{"functions":[{"name","place","uses":[{"capability","certain","chain"}],"errors"}],"packages":[{"name","uses","receives","unseen"}]}`; the first package is the program. A program with an error gives that error, as `fogu check --json`.

## The rule: what is not certain is listed

| | |
|---|---|
| a function that a parameter brings | who calls says which one it is: `apply((x) => x + 1)` uses nothing, although `apply` alone may be given anything. The same for `map`, `filter` and `sort` |
| any other value that is a function (from a list, a field, a channel, a variable of the module) | every function of the program with the same type, with `?` |
| `any`: `x()` and `x.name()` | every function that is a value, and every method of a struct that is in an `any`, with `?` |
| C | `foreign`, and all the others with `?`: nobody knows what C does. Also the functions that C was given |
| `link` in `fogu.json` | everything with `?`, in `main`, although nothing is called: a library can run code when it is loaded |
| a library (`--lib`) | a function that comes from outside may use everything |
| the top level of every file | belongs to `main` too, because it runs when the program starts |
| a native function that nobody classified | everything with `?`. A test refuses a new one without its line |

## How it was checked

`tests/compiler/effects.rs` has programs with each capability directly, through other functions, a value, a closure, an `any`, a method, a constructor, `defer`, a task, the top level, C and a package.

`scripts/effects.py` (macOS, no special rights; not in the CI) compares the answer with what programs really did: it puts a small library into each executable (`scripts/effects_trace.c`, `DYLD_INSERT_LIBRARIES`) that writes the functions of the system that are called, and by which native function. It cannot see what the system does by itself inside one of its own functions, nor what C calls without passing by the library of the system. What the runtime and the system do for themselves (below) is left out of the comparison.

On 2026-12-30, on a macOS x86-64:

- **150 random programs** (`--random 150 --seed 7`) that pass calls through functions, lists, maps, `any`, methods, constructors, tasks, channels and `defer`; each of their 1371 functions ran alone. Nothing that a function did was missing. Of what was said to be certain, 74% did happen in that run (987 of 1335); of what had a `?`, 46% (344 of 751).
- **243 programs of `tests/`**: nothing missing either, after the corrections. The first run found native functions with an incomplete line: `process.run` also looks at files, and `tls.describe` and `security.strength` read the clock. 122 of the 513 native functions were seen using something; the others were classified by reading them. `tests/std/ssh.fg` was not measured.

Time added to `fogu check`: 4 to 30 ms at best on the largest programs of `tests/std` (`http.fg`, `socketio.fg`, `webrtc.fg`; up to 43 ms in the middle of 9 runs), on a machine that was busy, where the whole `fogu check` took 0.3 to 2 s. With the option no code is generated, so the command is not slower. Without it, nothing of this runs.

## The standard modules

| | |
|---|---|
| nothing | `json.parse`, `html.escape`, `image.decode`, `http.text`, `jwt.decode`, `path.join` |
| `files` `environment` | `path.safeJoin` (it follows the links of the disk), `image.measure` (the fonts of the system) |
| `files` | `html.templates` |
| `clock` | `jwt.verify` (is the token still valid?) |
| `randomness` | `http.problem` (the key that seals the message) |
| `files` `environment` `clock` | `log.info` (`FOGU_LOG`, the time, and a file if `setOutput` chose one) |
| `files` `processes` `environment` `clock` | `shell.text` |
| `network` `clock`, `files?` `environment?` `randomness?` | `http.get`: only `https://` needs the certificates, and the address is not known before it runs |

`import * as process from "fogu:process"` is already `environment`: its top level reads the arguments.

## What it does not say

- **It is not a sandbox**, and not a proof against code that wants to hide. A program with `unsafe` or C can change the memory of another part, and what that part does is no longer what was read. Another program that it starts does what it wants: only `processes` is shown.
- **Which** file, which address or which variable: `files` is the same for a file of the cache and for `~/.ssh`. Reading is not separated from writing.
- The terminal (`print`, `stdin`), the memory, the processor, and the end of the program (`process.exit`, an index out of a list) are not capabilities here.
- What the runtime does for itself: its clock for the tasks, the variables `FOGU_*`, the random keys of hash tables. Nor the files that the system reads to find the address of a name, nor what `fogu run` does before the program, such as reading `.env`.
- What other places could call: `--effects` answers for this program. The same package in another program is another question; for all of its exports, check the package itself, as a library.
- **`errors` is not finished.** It shows, for a function that gives an error, the texts of each `error(...)` that may reach it, with `...` for what is only known when it runs, and `any error of the program` when one comes from a channel, an `any` or a variable of the module. It counts an error of a function that is called even if it was handled there, and what the native functions say is only `...`.

Where it is imprecise, it is always by saying more: two functions with the same type are the same when they come from a list or a field; a server is a list of handlers, so each one counts for all; one conversion of a function to or from `any` makes every value that is a function possible in every such call.

## Is it useful to audit a package?

Yes, for the first question: *why does a package that formats dates need the network?* The chain gives the place to read. It is most useful as a difference between two versions of a package, and `--json` is made for that. It is not a reason to trust one: see above. `fogu audit` does not use it.

## Open proposal: effects in signatures

Nothing of this is decided, and nothing of it is in the language: `fn save(p: str) uses files`, checked by the compiler.

- **What it would give.** An interface that says what it may do, and an error when an update of a package starts to use something else. The same can be had without syntax, with a list in `fogu.json` that `fogu check` compares with this answer.
- **What it would cost.** In the programs of `examples/` and `tests/std`, 231 of 643 functions use something, and would need the word; it would be written by hand. Adding a line of log to one function would change the signature of all those that call it. The type of a function (`fn(int): int`) would need its effects too, or a variable for them, in `map`, `sort`, every handler of `fogu:http` and every callback: that is the largest part, and it enters each error message. `any` would need everything, or a check when the program runs.
- **For the programs that exist**, it would have to be optional: without the word, what the compiler finds; with it, an error if there is more.
- **Blood** (github.com/anomalyco/blood; its README and `docs/guide/effects.md`, read on 2026-12-30) does declare them: `fn page_size() -> u64 needs { std.sys.Fs }`, and `fails { ... }` for the errors. A function that uses a service of the system has to say so, and `main` or a test gives the service with `provide`, so a test can put a file system in memory in its place. Its purpose there is that replacement, more than auditing. That guide does not say how a function that is a value carries its needs, nor what happens with C. Fôgu infers, and replaces nothing.

**Recommendation.** Keep the inferred list, with no syntax. If it proves useful, the next step is the list of allowed capabilities for each package in `fogu.json`, which costs the language nothing. Write effects in signatures only if replacing services in tests becomes a goal: for auditing, they do not pay what they cost.
