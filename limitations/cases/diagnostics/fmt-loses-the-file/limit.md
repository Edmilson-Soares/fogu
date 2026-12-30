# `fogu fmt` empties a file that it cannot write

- **Property:** `fmt(f) fails  =>  bytes(f) = bytes before`.
- **0.9.2:** false. With the disk full (here a limit of 0 bytes a file) the file ends with 0 bytes. The exit code is 2, so the error is seen, but the source is gone.
- **Why:** `std::fs::write` in `src/driver/fmt.rs` cuts the file to 0 and then writes. An interruption between the two has the same effect (not reproduced).
- **Rust, C:** the language does not solve it: the programs here write a file beside and rename it.
- **Solution:** write `.<name>.fogu-tmp` in the same folder, `sync_all`, copy the permissions, `rename`; on an error remove it. A symbolic link is resolved first. One function in `src/driver`, also for `fogu.json` and `fogu.lock`. Cost: one more file and one sync for each file that changes.
- **Not known:** whether `packages.rs` and `project.rs` write the same way everywhere: not tried.
- **Review:** `fogu add` lost `fogu.json` in the same way. A file that cannot be written goes on being refused, although a `rename` would not ask; in a folder where nothing can be created the file is written in place, as before. Hard links and extended attributes are lost with the `rename`.
