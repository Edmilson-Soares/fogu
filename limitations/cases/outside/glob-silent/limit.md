# `glob` leaves out what it cannot read, and says nothing

- **Property:** `result == { p : p matches }  or  err != nil`.
- **0.9.2:** false. With `data/b` without permission, `glob("data/**/*.txt")` gives only `data/a/1.txt`, and the program ends with 0. A backup made with it is not complete, and nobody knows. It is worse because `fs.list` gives `PERMISSION_DENIED` for the same folder. A folder without descriptors left (`EMFILE`) goes by the same line of code. `exists`, a `bool`, also says `false` for what it could not look at.
- **Rust:** `read_dir` gives a `Result` for the folder and for each name.
- **C:** `glob` has `GLOB_ERR` and a function for the errors; without them it is silent too, as the shells are.
- **Solution:** `glob(pattern): (list<String>, error)`, where a folder that does not exist (`NOT_FOUND`, `NOT_A_FOLDER`) is still nothing and any other error is returned. In `crates/fogu-std/src/system/io.rs`, `glob` changes `names(...).unwrap_or_default()` for that rule, and `fogu_io_glob` tells it as `fogu_io_list` does. Cost: the type changes, and each call needs a `?`; the page of the library says that types do not change in 0.9.x but for a defect, and this is one. Without that: a new `fs.find` with the error, and a line about it in `glob`.
- **Not known:** how many programs search on purpose in folders that they cannot read (`/**`).
- **Review:** the type of `glob` stays: it tells the problem in stderr, as the errors of abandoned tasks are, and the new `find` gives it as an error. A second place was silent too: a name without `*` in a folder that cannot be read (`symlink_metadata(..).is_ok()`). As the administrator nothing is closed, and the runs of Rust and C do not give 1.
