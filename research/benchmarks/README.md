# Fôgu beside Rust and C

The same programs in the three languages. They are here to find where Fôgu is fast, where it is not, and why, and to see when a version makes something slower. They are not here to prove that it is faster: a program stays when Fôgu loses, and the results name each one.

```sh
python3 research/benchmarks/run.py --fogu bin/fogu --save results.json
```

| folder | what it measures |
|---|---|
| `execution/` | arithmetic, loops, lists, calls: `fannkuch`, `fib`, `mandelbrot`, `matmul`, `nbody`, `sieve`, `sort`, `spectral` |
| `memory/` | maps, text and many small values: `maps`, `trees`, `words` |
| `concurrency/` | `tasks`: 50,000 of them and a channel |
| `results/` | what was measured for a version, with every run. Only final results, of the commit that they name. What `bench/results*.md` has is older, of other programs and another syntax, and the two are not to be compared |

Not here yet: HTTP, TCP, files, processes, JSON, locks and `select`, compile time, size of the executable, and the time to start.

## How it is measured

- Each program prints a result that depends on all of its work, and the three have to print the same.
- Each language is built as its users build it: `fogu build -O2`, `rustc -C opt-level=3`, `cc -O3`. None is told which processor it has. `fogu run` does use every instruction of the processor, so it can be faster than what is here; it is not what is compared.
- The three run in turns, at least ten times. The time is the median, with the median absolute deviation beside it.
- The time of the processor is measured too, with the load of the machine before and after each program. The two times differ when a program waits or uses several cores.
- The memory is the peak that the system reports, which on macOS also counts memory that the program has given back. In `words` that is most of it: of 28 MB, about 11 are in use.
- `Rust / Fôgu` is the time of Rust over the time of Fôgu: above 1, Fôgu took less.
- A fingerprint (SHA-256 of the sources, the compilers, their options and the machine) says when a saved result still counts. It does not say that a result is right: that is what the runs are for.

## What is not equal

The programs do the same work, each in the way of its language. Where the languages choose another algorithm, a second program in Rust (`nearer.rs`) takes the one that is nearer to that of Fôgu. Its ratio says how much is the language and how much is the choice:

- **Checks.** Fôgu checks each index and each overflow, and ends the program with the line. Rust checks the index, and with these options not the overflow. C checks nothing.
- **`maps`, `words`.** The map of Rust uses SipHash by default, which costs more than the hash of Fôgu (a multiplication with a number that only the process knows). `nearer.rs` has a hash as short, with a number that anyone can read. C has no map: its version has one made for the program.
- **`sort`.** `sort()` in Rust keeps the order of equal values; `nearer.rs` uses `sort_unstable()`, which takes less time. Fôgu orders numbers by their digits when there are many.
- **`trees`.** Rust and C ask the system for each node. Fôgu has its own memory for small values.
- **`tasks`.** The standard library of Rust has threads of the system and no tasks. Against a library like Tokio the result would be another, and that comparison is missing here.
