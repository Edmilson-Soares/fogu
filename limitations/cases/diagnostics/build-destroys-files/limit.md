# `fogu build` can overwrite its source and delete the files beside the output

- **Property:** `the files that build changes = {output}`, and `"wrote x"  =>  x exists`.
- **0.9.2:** false in three ways, all with the code 0:
  - `build a.fg -o a.fg` replaces the source with the executable;
  - `build a.fg -o b` overwrites and then deletes a `b.o` that was there;
  - `build a.fg -o c.o` says `wrote c.o` and deletes it.
- **Why:** `build_executable_for` (`src/driver/mod.rs`) uses `out.with_extension("o")` for the object, and the same for the archive of the runtime, and removes them at the end.
- **Rust:** refuses to overwrite the source, and keeps its objects in a temporary folder. **C:** clang keeps the objects apart; it does overwrite the source (tried), GCC is said to refuse.
- **Solution:** the object and the archive go to a new temporary folder with a random name, removed at the end; and before anything is compiled, an error if the output is one of the source files of the program (compare after `canonicalize`). In `src/driver/mod.rs` and `cli.rs`, about 20 lines, no cost. Two builds with outputs `app.x` and `app.y` at the same time stop sharing `app.o`, too.
- **Not known:** whether the collision of two builds at once gives a wrong executable: it follows from the names, not tried.
- **Review:** a blocker: a source is lost, and with the code 0. Two more forms were found. Two builds at once with the outputs `app.x` and `app.y` gave the wrong executable in 25 of 25 pairs, because both used `app.o`. And `fogu build script`, for a source without an extension, needs no `-o` to replace it. The files are compared by identity, so a hard link or a name with other capitals is also seen.
