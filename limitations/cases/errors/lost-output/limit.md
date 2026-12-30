# What is printed and cannot be written is lost

- **Property:** `exit == 0  =>  every byte printed was written`.
- **0.9.2:** false. With the disk full the file is empty, nothing is said and the exit code is 0.
- **Rust:** `println!` panics; with `writeln!` the error is a value. `BufWriter` loses it in `drop`, so `flush` is needed.
- **C:** `printf` returns it and nobody looks; `fflush` or `fclose` at the end must be checked, as GNU coreutils does (`close_stdout`).
- **Solution:** the runtime keeps the first `errno` of a write that fails and, at the end or in `exit(0)`, ends with an error and the code 1. A closed output (`EBADF`) is a choice of who started the program. Written on the branch `v093`.
