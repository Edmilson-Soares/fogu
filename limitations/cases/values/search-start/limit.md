# A search reads all the text, also when it finds at the start

- **Property:** `cost(s.contains(t)) = O(position of t)`; k searches that find at once cost O(k).
- **0.9.2:** false. Each search is O(n): 20 000 in a text of 80 KB take 1.06 s, and 40 000 in 160 KB take 4.12 s, 4 times as much. Rust and C: 0.005 s. A loop that consumes a text (find a separator, take a part, go on) is quadratic, and there is no `index_of(t, from)` to avoid it.
- **Why:** `text()` in `crates/fogu-std/src/base/text.rs` begins with `from_utf8_lossy`, which checks every byte. All the methods do it, but only for the searches is the rest O(1).
- **Rust:** a `str` was checked when it was made. **C:** `strstr` stops where it finds.
- **Solution:** a text with a `Head` already keeps whether it is UTF-8 (`Head::count`): when it is known, `from_utf8_unchecked`. The first search checks, the others do not. Short texts (< 128 bytes) have no `Head` and need none. With `text-from-outside` solved, no check is needed. Add `index_of(t, from)`, which `bytes` has. Cost: a few lines, no change of the language.
- **Not known:** a literal of 128 bytes or more has no `Head` and would still be checked each time.
- **Review:** the check of UTF-8 stays for who has not made it: a text that came from C can be invalid.
