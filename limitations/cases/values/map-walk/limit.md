# for k, v in m looks for each key again

- **Property:** `cost(for k, v in m) <= c * cost(for k in m)`, with a small c: the value is beside the key.
- **0.9.2:** false. 20 walks of a map of a million: 2.1 s with the value, 0.22 s with only the key, 0.17 s in Rust (which also includes making the map). A sample of the program has 9 in 10 of the time in `fogu_map_at`.
- **Why:** the loop is made in `src/frontend/check.rs` as `m[key_at(i)]`: for each entry, a hash and a search in the index, which jumps in memory. It is not the cost of a small map: it grows with the misses of the cache.
- **Rust:** the iterator gives the key and the value of one place.
- **Solution:** a `TKind::ValueAt(map, i)` beside `KeyAt`, lowered with `fogu_map_value_addr`, which exists and is used by `values()`. The map cannot change while `k` or `v` are used, so the position is right. `own.rs` treats it as `KeyAt`. Cost: one more kind of expression in `check.rs`, `own.rs` and `lower.rs`.
- **Not known:** after removals each position is found in O(log n) (`Holes::place`), also for the keys: a walk with values after removing 1 in 4 took some 3 times as long for each entry. A cursor in the loop would solve both.
- **Review:** `v` is read just after `k`, before the body runs: that is why it is right, and not because the map cannot change in the loop, which it can.
