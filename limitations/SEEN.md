# Seen, and not yet a case

What the investigators saw in round 1 and did not write as a case. Each one is a candidate for the next round, not a conclusion.

## Tasks

- An error put in a field of a struct, or used only in a function that is never called, counts as checked. One can also be lost on one path when another is returned first. The same analysis as `error-replaced-in-loop` would see part of this.
- A program that listens to a signal never gets the message of a deadlock: it waits for ever.
- What was printed and is still in the buffer is lost when SIGTERM ends the program.
- `Once.do`: the second caller goes on before the first one ends (documented).

## The outside world

- `Command.timeout` ends the program and not those that it started.
- `run` keeps all the output: `yes` for 200 ms held 316 MB.
- Each `process.run` keeps about 0.5 KB for ever (`STARTED` in `system/process.rs`).
- `bytes` cannot be given to C. A text of a program or of C may not be UTF-8, and is then written to a file that `readText` refuses.
- `setTimeout` of the server does not limit a handler.
- Not tried: HTTP/2, TLS, SSE and UDP; Linux; names that are not UTF-8; a loss of power.
- An error in the reading of the input of the program counts as its end (`fogu_io_stdin_take`).

## Memory

- The borrow of one field of a struct covers the whole struct: two fields cannot be borrowed at once.
- Not tried: `sync.Worker` and functions in C under Guard Malloc.

## Values

- `for c in s.chars()` makes a text for each character: 0.95 s for 2 million.
- `list<u8>` and `list<bool>` use 8 bytes for each element (`bytes` is compact).
- There is no cheap way to take from the front of a list: `l = l.slice(1)` in a loop is quadratic.
- `-2 ** 2` is 4. In an `any`, 9007199254740993 `==` 9007199254740992.0 is true.
- `clone`, `contains`, `map` and `filter` took 3 to 5 times Rust in one quick measure each.

## Diagnostics

- An unterminated `"` is told at the last quote of the file, and a missing `}` at its end, without the place where they open.
- A type error inside a function without types points at its body, and not at the call.
- 400 early exits (`?`) with owned values make 2.4 MB of IR: it grows with the square.
- A command of `fogu` whose output is closed early ends with a panic of Rust, such as `fogu build --targets | head -3` ("failed printing to stdout: Broken pipe").
- Not tried: two builds at once whose outputs have the same name with other extensions (both use `app.o`).

## Found by an accident

- `fs.tempDir()` is the folder of the system and not a new one, and `fs.removeAll(fs.tempDir())` begins to delete the files of every program: a test of this repository did it on the machine of its author. There is no function that makes a new folder with a name of its own (`mkdtemp`), so each program puts a name together by hand.
