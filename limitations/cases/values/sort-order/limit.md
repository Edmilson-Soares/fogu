# sort leaves lists out of order: a decimal key, and a NaN

- **Property:** `s = l.sort()` is a permutation of `l`, and for numbers `i < j => s[i] <= s[j]`.
- **0.9.2:** two ways to break it, both silent.
  - By a `float` key, `(x, y) => x.price - y.price` is refused with the note "use int(...)". Following it (`hint.fg`), 1.9 - 1.2 is 0, "equal", and the prices 1.2 1.9 1.5 1.1 come out as 1.2 1.9 1.5 1.1: not sorted at all.
  - One NaN in 16 values: 776 neighbours out of order in 200 lists. `<` with a NaN is always false, so the merge stops comparing what is behind it. Nothing is lost: it is still a permutation.
- **Rust:** `sort` of floats does not compile; `sort_by(f64::total_cmp)` puts the NaN last. **C:** `return a - b` in a `qsort` of doubles has the same trap, and a NaN there is undefined.
- **Solution:** in `list_sort` (`std/prelude.fg`) compare floats with a total order: `b < a || (a != a && b == b)`, the NaN last. In `check.rs`, `"sort"` accepts a function that gives `int` or `float`, and `list_sort_by` compares with `0.0` (a NaN counts as equal). Cost: one more comparison for floats, none for the others.
- **Not known:** with a function, a NaN in the key still breaks the order; only a built-in `compare(a, b)` with a total order solves that, and it would also serve texts, which have no `-`.
- **Review:** the program that follows the wrong advice can never be right: what is asked is that the comparison with floats works, or that nobody gives that advice.
