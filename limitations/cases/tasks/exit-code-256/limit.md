# `exit(256)` says that all went well

- **Property:** `exit(n) and n != 0  =>  the system sees a code that is not 0`.
- **0.9.2:** false. `fogu_io_exit` (`crates/fogu-std/src/system/io.rs`) keeps `code & 255`, so 256, 512 and so on are 0. A program that ends with its number of failures passes in a script when it has 256.
- **Rust:** `std::process::exit(256)` has the same defect; `ExitCode` takes a `u8` and avoids it.
- **C:** `exit(256)` has the same defect; the program has to limit it, as here.
- **Solution:** in `fogu_io_exit`, a code outside 0 to 255 ends with 255. Cost: one comparison. `exit(-1)` is still 255. On Windows codes have 32 bits, and the mask of today also cuts them.
- **Not known:** nothing.
- **Review:** only a code that is not 0 and has its 8 bits at 0 changes, to 255. `exit(-2)` goes on giving 254.
