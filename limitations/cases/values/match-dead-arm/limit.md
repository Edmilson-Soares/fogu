# An arm after one for any value is dropped without a word

- **Property:** if an arm can never run, the compiler says so.
- **0.9.3:** false. In `match x { n => ..., 2 => "two", _ => ... }` the arms after `n` never run, and nothing says it. It was a part of `values/match-constant`, whose other part is solved.
- **Rust:** a warning, "unreachable pattern". **C:** `default` may be anywhere, and does not hide the cases after it.
- **Solution:** the parser already knows it (`rest`, in `match_arms` of `src/frontend/parser.rs`). An error would refuse programs that compile today; a warning needs a way to give one, which the compiler does not have.
- **Not known:** how many programs have such an arm.
