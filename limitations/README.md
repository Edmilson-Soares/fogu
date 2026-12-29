# Limits of Fôgu: find, compare, solve

Each limit is a case that a program checks, with the same thing in Rust and C beside it. An opinion is not a result.

- [LIMITS.md](LIMITS.md): what was found, what is solved and what is open.
- [COMPARISON.md](COMPARISON.md): architecture, memory, concurrency, compilation and libraries beside Rust and C.
- [SEEN.md](SEEN.md): seen, and not a case yet.

```
python3 check.py --fogu /path/to/fogu            every case; what was validated is skipped
python3 check.py --fogu /path/to/fogu errors     one area, or area/case
python3 check.py --fogu ... --show area/case     what each run gave
python3 check.py --fogu ... --force              also what was validated
python3 check.py --fogu ... --limits             every case, and writes LIMITS.md
python3 check.py --judge confirmed area/case     after the review: gives it an identifier
python3 check.py --state                         which conclusions are current
```

## A case

`cases/<area>/<name>/`, with a short name in words and hyphens:

- the programs: `.fg`, and `.rs` and `.c` where they can do the same. Small: one idea in each.
- `case.json`: `title` (the property, in words), `level` (`blocker`, `consolidation`, `later`), `runs`, `properties`, and `repeat` and `timeout` (seconds, 60) if they are needed; `about`: the source files of Fôgu that the conclusion is about.
- `limit.md`: the property as mathematics, what 0.9.2 does, what Rust and C do, one recommended solution with its cost and where it goes in the compiler or runtime, and what is not known.

A run has `source` (built with optimization; add `"compile": true` when the compiler's own result is what matters), `args`, `env`, or `shell`, which receives `$EXE`, `$WORK` (a temporary folder), `$CASE` and `$FOGU`.

A property is an expression over the runs, and it says what is **right**: it fails while the limit exists and holds when it is solved. Each run has `code`, `out`, `err`, `cpu` (seconds, the median of `repeat`), `peak` (bytes), `wall`, `timeout` and `steady` (all repeats gave the same). Examples:

| Kind | Property |
|---|---|
| equivalence | `fogu.out == rust.out == c.out` |
| implication | `fogu.code != 0 or 'saved' in fogu.out` |
| conservation | `int(fogu.out.split()[0]) == int(fogu.out.split()[1])` (made = freed, sent = received) |
| growth | `n2.cpu < 3 * n1.cpu` (double the work, not four times the time) |
| bound | `long.peak < short.peak + 8 * MB` (what a loop frees does not stay) |
| ratio | `fogu.cpu < 3 * rust.cpu` |

## The hashes

Two, because a result and a conclusion do not grow old together. Both are SHA-256.

- **Validation** (`validated.json`): the files of the case, the executables that were made from them, the versions of `rustc` and `cc`, the system and `check.py`. The same hash is not run again. After a change in Fôgu the programs are compiled again, and only those whose **executable changed** run: the executable has all of the generated code and of the runtime that the result depends on, so there is no list of dependencies to keep by hand. A case about the compiler itself (`compile`, or a `shell` with `$FOGU`) depends on the whole compiler. Only a case whose properties all hold is kept: what fails runs every time.
- **Investigation** (`investigated.json`): the case with its `limit.md`, and the source files of Fôgu named in `about` (paths in the repository). When one of them changes, `--state` says `CHANGED SINCE`, and the conclusion is read again. It has the identifier (`L001`), which never changes and is not used twice, and the verdict of the review.

A hash proves that the contents are the same. It does not prove that the property was well chosen or that a solution is right: that comes from the tests and from the review. A measure of time also depends on the load of the machine, and is only sure up to a wide margin.

## The rounds

1. **Understand** what the documents promise.
2. **Imagine** how that promise could break.
3. **Run** it: a case for each one that breaks, and for a promise worth keeping.
4. **Judge**: someone else tries to show that the case is wrong. Only then does it have a place in `LIMITS.md`.

The rounds repeat, and stop when one ends with no new limit confirmed.

## Who does what

One investigator for each area, so that no two look at the same thing; a reviewer who did not write the case; and one coordinator, who gives the identifiers and joins what is repeated. Investigators do not change Fôgu. What is corrected, and in which version, is decided after the review.
