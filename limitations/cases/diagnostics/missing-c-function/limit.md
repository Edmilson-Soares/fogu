# `fogu run` crashes without a word when a C function does not exist

- **Property:** `f is declared and not found  =>  exit > 0 and the message has the name of f`.
- **0.9.2:** true for `fogu build` (the linker says it), false for `fogu file.fg`: signal 11, nothing in the output or the errors, not even what was printed before. A wrong letter in the name is enough.
- **Why:** the JIT of LLVM gives the address 0 to a name that it does not find, and the program jumps to it.
- **Rust, C:** the linker refuses: `Undefined symbols: _no_such_function`.
- **Solution:** in `jit_main_with` (`src/codegen/llvm.rs`), before `main` is called, look up each declared function without a body that has no mapping (`dlsym(RTLD_DEFAULT, name)`; `c_function` already does it on Windows) and end with `error: the C function 'x' does not exist: is its library in "link"?`, with the place of the `extern fn`. Names of LLVM (`llvm.`) are left out, and those that LLVM itself supplies. Cost: one lookup for each `extern fn` when the program starts in memory (not measured); nothing for the executable.
- **Not known:** which helpers of LLVM (`__divti3` and the like) `dlsym` does not find on each Linux: the check must only cover what the program declares.
- **Review:** only the functions that the program uses: one that is declared and never called works today.
