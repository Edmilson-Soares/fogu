# `fogu fmt` changes a text of a file with Windows line ends

- **Property:** `run(fmt(p)) = run(p)` for every program `p`.
- **0.9.2:** false. In a file with `\r\n`, a text of two lines has 4 characters before `fmt` and 3 after. `format` replaces every `\r\n` with `\n`, also inside texts, *before* it takes the tokens that it later compares, so its own guard ("would change this program") cannot see it. The comment of the module promises that "strings stay as they are written".
- **Behind it:** the value of a text depends on the line ends of the file. The same commit gives other results when git converts them (`core.autocrlf`), without `fmt`.
- **Rust:** the compiler reads `\r\n` as `\n`, so the length is 3 in both. **C:** has no such text; the compiler treats both line ends as one.
- **Solution:** as Rust: in `string()` of `src/frontend/lexer.rs`, a `\r` just before a `\n` is not added to the literal (`\r` written as an escape stays). That is not enough for `\r\r\n`, which lost one more at each `fmt`: also compare the tokens of the original text in `format`, not of the replaced one. Cost: one comparison for each `\r`; the value changes for programs that count on `\r\n` in a literal, which goes in the notes of the version.
- **Not known:** whether a program of someone depends on the `\r`.
