# An arm with the name of a constant takes every value

- **0.9.3:** solved. The name of a constant of the file, or imported by name, is its value in an arm. A program that used such a name for any value does not compile ("does not say what to do with any other value"), so none changes its meaning in silence. An arm after one for any value is still dropped without a word: `values/match-dead-arm`.

- **Property:** `const RED = 1` and an arm `RED => r` give `r` if and only if `x == 1`, or the program does not compile.
- **0.9.2:** false. `RED` in the arm is a new name that takes any value: `name(1), name(2), name(3)` is `red red red`, with no error and no warning. The arms after it are dropped by the parser, also `2 => ...` after `n => ...`. Documented ("a name takes any value"), but whoever comes from Rust, C or Go writes this, and it compiles.
- **Rust:** the name of a constant in a pattern is its value; an arm that cannot run is a warning. **C:** `case RED:` is the value.
- **Solution:** two errors when it compiles. (1) An arm after one for any value: "this arm never runs, `RED` takes any value"; `match_arms` in `src/frontend/parser.rs` already knows it (`rest`). (2) A name in an arm that is already a constant of the file, of an import or of the block: "write `x if x == RED`". It is in the check, not the parser, which does not know the names. Later the name can mean the value, as in Rust. Cost: no time when it runs; a program that reuses a constant's name in an arm on purpose has to rename it.
- **Not known:** how many programs reuse such a name on purpose. (1) alone catches every `match` where the constant is not the last arm.
- **Review:** the specification says that a name takes any value: it is the design, with a trap in it. To refuse it would refuse programs that compile, so the rule is for the user to decide; if so, only for constants of the top of a file and those that are imported.
