# A borrow that is over still refuses

- **Property:** `no path from here uses the reference  =>  the owner is free`.
- **0.9.2:** false in three common forms, all right and accepted by Rust. It is safe, but the program has to be written in another way:
  - `self.add(self.name.len())`: the argument is an `int`, and `self` was already borrowed for the call;
  - `if c { print(len(r)) } else { l.push([3]) }`: `r` is used in the other branch only;
  - `const w = if len(t) > 1 { const k = t ...`: the condition gave a `bool`, and still holds `t`. The message names "the expression around", which is nowhere in the program.
- The documents say that a borrow counts until the end of its statement ("Conservative borrows"), and give `m["c"] = d + "?"` as the example. The first form is worse than that: it is how a method calls another.
- **Rust:** accepts the three (two-phase borrows, and lifetimes that follow the paths). **C:** has no rule.
- **Solution:** in `own.rs`, by order of value and of cost: (1) in `TKind::Call`, look at the arguments that give a number, `bool` or `char` before the one that is `&mut`, when that one is only the address of a variable, and evaluate them first in `lower.rs`; (2) after the condition of a value `if`, give back what it borrowed, as `&&` and `||` already do; (3) in `TStmt::If`, end in each branch the borrows that neither the branch nor what comes after mentions, with care for loops, where "after" is also the next iteration. None accepts a program where two uses overlap.
- **Not known:** (3) in the presence of `defer`, which reads variables at the end of every path.
- **Review:** a documented rule (M3). The arguments run from left to right and stay so: only the check changes, because the address of a variable is not read before the call.
- **0.9.3:** true in the three. A borrow is of a path, each branch ends what it does not use, and a number gives back what it borrowed (`docs/M2.md`). `defer` is written out in each way out of the function before this analysis, so what it reads counts as a use there (`tests/m2/cerr_path_defer.fg`). `scripts/borrows.py` compares it with Rust.
