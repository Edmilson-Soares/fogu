# sort takes some 13 times the time of Rust

- **Property:** `time(sort) < 5 * time(Rust)`, for 2 million ints.
- **0.9.2:** false: 1.5 s against 0.11 s in Rust and 0.38 s with `qsort` of C, all with the time of making the list. It grows as n log n: no danger, only slow. The peak of memory is 88 MB against 39 and 31.
- **Why:** `list_sort` in `std/prelude.fg` sorts a list of positions, so each comparison reads `l[order[b]]` and `l[order[a]]`: four accesses with a check and two jumps in memory. It copies `other` to `order` after each pass.
- **Rust:** `sort` moves the values themselves and uses what is already in order (driftsort). **C:** calls a function for each comparison.
- **Solution:** for a list of numbers, `char` or `duration`, copy the elements and call a `fogu_list_sort(h, kind)` of the runtime, which is `sort_unstable` of Rust over `items(h)` (equal numbers cannot be told apart; `total_cmp` for floats, but with -0.0 equal to 0.0 it has to be the stable one, and this also solves the NaN of `sort-order`). Text and `sort(f)` stay as they are. Cost: one function in `runtime/list.rs` and one choice in `check.rs`.
- **Not known:** how much of this goes away with the faster `l[i]` that is being made: measure again after it.
