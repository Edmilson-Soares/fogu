# The zero bytes of another program disappear

- **Property:** `len(received) == len(written)  or  err != nil`.
- **0.9.2:** false. `process.run` and `process.stdin` take out every zero byte: 8 bytes are written, 6 arrive, with no error. `find -print0` gives `onetwo`: two names become one that does not exist. `run("cat", ["photo.png"])` gives a damaged picture. `docs/STDLIB.md` does not say it; `fs.readText` and `tcp.read` give an error for the same bytes. Bytes that are not UTF-8 stay in the `String`, which `readText` also refuses.
- **Rust:** `Output.stdout` is a `Vec<u8>`; who wants text calls `String::from_utf8`, which can fail.
- **C:** `fread` gives the number of bytes.
- **Solution:** the rule that `fogu:fs` already has. `Output` gets `data` and `errorData` (`bytes`), and `stdin.readBytes()` and `stdin.receive()` are added; the functions of text give the error `it is not text: it has a zero byte`. In `crates/fogu-std/src/system`: `Output::take` in `process.rs` and `fogu_io_stdin_take` in `io.rs`, where the two `retain(|c| *c != 0)` go away. Cost: `stdin.readLine()` returns `String?` and has no place for an error, so it changes its type or ends the program; for `run` nothing changes in the programs that only read text.
- **Not known:** if a program depends on the zeros being left out (output of `git -z` or `/proc/*/cmdline` read as one text).
- **Review:** `readAll` has no place for an error, so an input that is not text ends the program and says why; `stdin.readBytes()` takes any. An error in `run` leaves no `Output` where the bytes could be, so they come from a function of their own, `runBytes`, and no public type changes.
