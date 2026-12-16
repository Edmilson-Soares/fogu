# v0.4 performance validation (stabilization milestone)

> Historical data: measured with the programs in the previous syntax (v0.4 or earlier), which no longer exists.

The three benchmarks left pending in M7 were run in full with the v0.4.0 release binary: `bench/programs_bench.py` (-O0: 25 repetitions; -O2: 15), `bench/bench.py` and `bench/scale.py`. The per-program v0.3/v0.4 comparison is in `bench/results_v04.md` (identical objects).

Environment: VM with 2 CPUs, no hardware counters; `taskset` on CPU 1 and interleaved execution in the first two; times in ms (wall clock). The programs are those of `bench/programs` (v0.4) with the N of `programs_bench.py`. The script checks that the 4 variants of each program return the same exit code.

## Reading (what the tables allow us to state)

- **Same results as v0.3:** the 48 pairs (program × level × variant) have the same N and the same exit code as `bench/results_programs.md` (v0.3).
- **Absolute times:** they differ from the historical tables by 6.5% in the median (maximum 25%, in `nested_sum -O0`, and uniform across the four variants). Since that shift is the same in all the variants and the generated code is identical to that of v0.3 (objects byte by byte, see `results_v04.md`), it is an effect of the state of the machine between sessions and not of v0.4. No conclusions about absolute performance are drawn between sessions.
- **Between variants (same session):** the same conclusions as v0.3 hold: Fogu's own passes have a small effect with `-O0`, and LLVM's `-O2` dominates; the differences between variants stay within the measured deviation, and `vs 1st` at `-O2` shows noise of ±8%.
- **Cost of the passes (`scale.py`):** SCCP is linear in the `wide` and `chain` families and quadratic in the constructed worst case (`ripple`), as already seen in v0.3; v0.4 does not change it.

## `programs_bench.py` -O0

### collatz (N=300000, exit=186, -O0)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 242 | 280 | 292 | 306 | 307 | 311 | 17.5 | 1.00x |
| normal | 223 | 252 | 274 | 282 | 284 | 285 | 19.1 | 0.94x |
| sccp | 222 | 254 | 266 | 283 | 284 | 286 | 17.8 | 0.91x |
| sccp+gvn | 223 | 259 | 283 | 284 | 286 | 287 | 16.8 | 0.97x |

### primes (N=1500000, exit=235, -O0)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 201 | 226 | 237 | 238 | 238 | 240 | 13.0 | 1.00x |
| normal | 197 | 233 | 234 | 235 | 236 | 238 | 12.5 | 0.99x |
| sccp | 194 | 229 | 234 | 235 | 236 | 240 | 12.5 | 0.99x |
| sccp+gvn | 198 | 234 | 234 | 235 | 235 | 237 | 11.7 | 0.99x |

### gcd_sum (N=3000, exit=144, -O0)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 267 | 316 | 327 | 333 | 337 | 342 | 18.1 | 1.00x |
| normal | 253 | 297 | 322 | 323 | 326 | 340 | 19.2 | 0.99x |
| sccp | 254 | 308 | 322 | 323 | 324 | 351 | 18.3 | 0.99x |
| sccp+gvn | 255 | 312 | 322 | 323 | 326 | 346 | 18.4 | 0.99x |

### state_machine (N=60000000, exit=224, -O0)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 635 | 713 | 771 | 810 | 826 | 831 | 64.8 | 1.00x |
| normal | 540 | 610 | 650 | 687 | 690 | 703 | 51.4 | 0.84x |
| sccp | 537 | 619 | 660 | 686 | 694 | 697 | 49.0 | 0.86x |
| sccp+gvn | 537 | 618 | 639 | 683 | 687 | 692 | 47.8 | 0.83x |

### redundancy (N=30000000, exit=43, -O0)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 147 | 166 | 174 | 186 | 188 | 189 | 13.3 | 1.00x |
| normal | 138 | 152 | 160 | 176 | 177 | 179 | 13.1 | 0.92x |
| sccp | 138 | 147 | 157 | 172 | 176 | 177 | 13.5 | 0.90x |
| sccp+gvn | 141 | 155 | 164 | 179 | 180 | 181 | 13.0 | 0.94x |

### nested_sum (N=600, exit=147, -O0)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 163 | 164 | 164 | 165 | 166 | 186 | 5.0 | 1.00x |
| normal | 156 | 156 | 157 | 160 | 163 | 176 | 4.3 | 0.96x |
| sccp | 156 | 157 | 158 | 161 | 164 | 169 | 3.4 | 0.96x |
| sccp+gvn | 155 | 157 | 158 | 159 | 161 | 162 | 2.1 | 0.96x |

## `programs_bench.py` -O2

### collatz (N=300000, exit=186, -O2)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 35 | 36 | 42 | 45 | 45 | 45 | 4.1 | 1.00x |
| normal | 35 | 36 | 42 | 45 | 45 | 46 | 4.2 | 1.00x |
| sccp | 35 | 38 | 43 | 45 | 45 | 47 | 4.0 | 1.02x |
| sccp+gvn | 35 | 36 | 42 | 45 | 45 | 46 | 4.2 | 0.99x |

### primes (N=1500000, exit=235, -O2)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 180 | 181 | 218 | 229 | 230 | 230 | 22.3 | 1.00x |
| normal | 180 | 180 | 204 | 229 | 230 | 232 | 22.7 | 0.94x |
| sccp | 180 | 181 | 192 | 230 | 230 | 230 | 23.4 | 0.88x |
| sccp+gvn | 180 | 180 | 194 | 224 | 231 | 233 | 21.9 | 0.89x |

### gcd_sum (N=3000, exit=144, -O2)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 222 | 243 | 253 | 275 | 283 | 284 | 21.3 | 1.00x |
| normal | 223 | 233 | 248 | 261 | 282 | 286 | 20.3 | 0.98x |
| sccp | 223 | 226 | 251 | 271 | 284 | 286 | 23.4 | 0.99x |
| sccp+gvn | 223 | 236 | 254 | 275 | 284 | 284 | 21.2 | 1.01x |

### state_machine (N=60000000, exit=224, -O2)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 251 | 254 | 283 | 310 | 320 | 323 | 27.1 | 1.00x |
| normal | 252 | 276 | 285 | 320 | 322 | 323 | 26.5 | 1.01x |
| sccp | 252 | 264 | 305 | 320 | 322 | 323 | 28.6 | 1.08x |
| sccp+gvn | 251 | 272 | 281 | 306 | 322 | 324 | 24.8 | 0.99x |

### redundancy (N=30000000, exit=43, -O2)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 100 | 105 | 113 | 126 | 126 | 127 | 10.6 | 1.00x |
| normal | 99 | 111 | 123 | 126 | 127 | 127 | 9.3 | 1.09x |
| sccp | 105 | 112 | 126 | 126 | 127 | 127 | 8.3 | 1.11x |
| sccp+gvn | 101 | 113 | 120 | 126 | 126 | 126 | 8.2 | 1.06x |

### nested_sum (N=600, exit=147, -O2)

| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |
|---|---|---|---|---|---|---|---|---|
| no-passes | 3 | 3 | 3 | 3 | 3 | 3 | 0.1 | 1.00x |
| normal | 3 | 3 | 3 | 3 | 3 | 3 | 0.1 | 1.00x |
| sccp | 3 | 3 | 3 | 3 | 3 | 3 | 0.0 | 1.00x |
| sccp+gvn | 3 | 3 | 3 | 3 | 3 | 3 | 0.1 | 1.00x |

## `bench.py`

## Compilation and IR (median of 15 `-O0` builds; `passes` = time of Fogu's passes)

| program | configuration | insts | phis | blocks | GVN | SCCP consts | SCCP blocks | passes (ms) | build total (ms) | exe -O0 (B) |
|---|---|---|---|---|---|---|---|---|---|---|
| fib | raw (--no-opt) | 60 | 0 | 17 | 0 | 0 | 0 | 0.000 | 19.9 | 16000 |
| fib | opt (--no-ssa) | 48 | 0 | 17 | 0 | 0 | 0 | 0.060 | 21.0 | 16000 |
| fib | default (opt+ssa) | 34 | 5 | 17 | 0 | 0 | 0 | 0.190 | 19.7 | 16000 |
| fib | +gvn | 34 | 5 | 17 | 0 | 0 | 0 | 0.250 | 21.1 | 16000 |
| fib | +sccp | 34 | 5 | 17 | 0 | 0 | 0 | 0.250 | 20.2 | 16000 |
| fib | +gvn+sccp | 34 | 5 | 17 | 0 | 0 | 0 | 0.300 | 21.6 | 16000 |
| factorial64 | raw (--no-opt) | 36 | 0 | 8 | 0 | 0 | 0 | 0.000 | 20.7 | 15960 |
| factorial64 | opt (--no-ssa) | 29 | 0 | 8 | 0 | 0 | 0 | 0.040 | 21.2 | 15960 |
| factorial64 | default (opt+ssa) | 20 | 2 | 8 | 0 | 0 | 0 | 0.100 | 21.3 | 15960 |
| factorial64 | +gvn | 20 | 2 | 8 | 0 | 0 | 0 | 0.140 | 21.7 | 15960 |
| factorial64 | +sccp | 20 | 2 | 8 | 0 | 0 | 0 | 0.140 | 19.8 | 15960 |
| factorial64 | +gvn+sccp | 20 | 2 | 8 | 0 | 0 | 0 | 0.180 | 20.2 | 15960 |
| divmod | raw (--no-opt) | 38 | 0 | 17 | 0 | 0 | 0 | 0.000 | 20.4 | 16136 |
| divmod | opt (--no-ssa) | 33 | 0 | 17 | 0 | 0 | 0 | 0.060 | 19.6 | 16136 |
| divmod | default (opt+ssa) | 26 | 1 | 17 | 0 | 0 | 0 | 0.120 | 20.9 | 16136 |
| divmod | +gvn | 24 | 1 | 17 | 2 | 0 | 0 | 0.200 | 19.6 | 16136 |
| divmod | +sccp | 26 | 1 | 17 | 0 | 0 | 0 | 0.200 | 20.6 | 16136 |
| divmod | +gvn+sccp | 24 | 1 | 17 | 2 | 0 | 0 | 0.250 | 19.6 | 16136 |
| redundant | raw (--no-opt) | 36 | 0 | 5 | 0 | 0 | 0 | 0.000 | 20.8 | 15800 |
| redundant | opt (--no-ssa) | 24 | 0 | 5 | 0 | 0 | 0 | 0.040 | 20.6 | 15800 |
| redundant | default (opt+ssa) | 15 | 1 | 5 | 0 | 0 | 0 | 0.080 | 20.9 | 15800 |
| redundant | +gvn | 9 | 1 | 5 | 6 | 0 | 0 | 0.110 | 20.9 | 15800 |
| redundant | +sccp | 15 | 1 | 5 | 0 | 0 | 0 | 0.120 | 21.1 | 15800 |
| redundant | +gvn+sccp | 9 | 1 | 5 | 6 | 0 | 0 | 0.150 | 21.2 | 15800 |
| nested_branches | raw (--no-opt) | 20 | 0 | 13 | 0 | 0 | 0 | 0.000 | 21.2 | 15808 |
| nested_branches | opt (--no-ssa) | 10 | 0 | 7 | 0 | 0 | 0 | 0.040 | 20.0 | 15808 |
| nested_branches | default (opt+ssa) | 7 | 1 | 7 | 0 | 0 | 0 | 0.070 | 20.1 | 15808 |
| nested_branches | +gvn | 7 | 1 | 7 | 0 | 0 | 0 | 0.090 | 20.9 | 15808 |
| nested_branches | +sccp | 7 | 1 | 7 | 0 | 0 | 0 | 0.090 | 18.9 | 15808 |
| nested_branches | +gvn+sccp | 7 | 1 | 7 | 0 | 0 | 0 | 0.120 | 19.8 | 15808 |
| loop_constants | raw (--no-opt) | 29 | 0 | 8 | 0 | 0 | 0 | 0.000 | 18.9 | 15808 |
| loop_constants | opt (--no-ssa) | 27 | 0 | 8 | 0 | 0 | 0 | 0.050 | 19.7 | 15808 |
| loop_constants | default (opt+ssa) | 14 | 4 | 8 | 0 | 0 | 0 | 0.100 | 21.1 | 15808 |
| loop_constants | +gvn | 14 | 4 | 8 | 0 | 0 | 0 | 0.130 | 20.1 | 15808 |
| loop_constants | +sccp | 9 | 2 | 5 | 0 | 5 | 1 | 0.140 | 20.2 | 15808 |
| loop_constants | +gvn+sccp | 9 | 2 | 5 | 0 | 5 | 1 | 0.160 | 20.9 | 15808 |
| phi_chains | raw (--no-opt) | 28 | 0 | 10 | 0 | 0 | 0 | 0.000 | 21.4 | 15800 |
| phi_chains | opt (--no-ssa) | 20 | 0 | 10 | 0 | 0 | 0 | 0.040 | 20.5 | 15800 |
| phi_chains | default (opt+ssa) | 7 | 0 | 8 | 0 | 0 | 0 | 0.090 | 21.2 | 15800 |
| phi_chains | +gvn | 7 | 0 | 8 | 0 | 0 | 0 | 0.120 | 20.5 | 15800 |
| phi_chains | +sccp | 7 | 0 | 8 | 0 | 0 | 0 | 0.110 | 20.0 | 15800 |
| phi_chains | +gvn+sccp | 7 | 0 | 8 | 0 | 0 | 0 | 0.140 | 21.3 | 15800 |

## Run time (median, ms)

| program | configuration | -O0 | -O2 |
|---|---|---|---|
| heavy_redundant | raw (--no-opt) | 377 | 207 |
| heavy_redundant | opt (--no-ssa) | 352 | 220 |
| heavy_redundant | default (opt+ssa) | 359 | 199 |
| heavy_redundant | +gvn | 311 | 197 |
| heavy_redundant | +sccp | 358 | 220 |
| heavy_redundant | +gvn+sccp | 302 | 220 |
| heavy_loop_constants | raw (--no-opt) | 187 | 47 |
| heavy_loop_constants | opt (--no-ssa) | 148 | 39 |
| heavy_loop_constants | default (opt+ssa) | 198 | 47 |
| heavy_loop_constants | +gvn | 209 | 41 |
| heavy_loop_constants | +sccp | 252 | 47 |
| heavy_loop_constants | +gvn+sccp | 213 | 37 |

## `scale.py`

| family | K | blocks | insts | rounds | evaluations | passes without SCCP (ms) | passes with SCCP (ms) | SCCP (ms) |
|---|---|---|---|---|---|---|---|---|
| wide | 50 | 155 | 416 | 3 | 166 | 0.86 | 0.96 | 0.10 |
| wide | 200 | 605 | 1616 | 3 | 616 | 2.79 | 2.63 | -0.16 |
| wide | 800 | 2405 | 6416 | 3 | 2416 | 9.13 | 10.19 | 1.06 |
| wide | 3200 | 9605 | 25616 | 3 | 9616 | 62.31 | 67.05 | 4.74 |
| rotate | 25 | 5 | 104 | 3 | 112 | 0.20 | 0.31 | 0.11 |
| rotate | 50 | 5 | 179 | 3 | 187 | 0.26 | 0.44 | 0.18 |
| rotate | 100 | 5 | 329 | 3 | 337 | 0.39 | 0.66 | 0.27 |
| rotate | 200 | 5 | 627 | 3 | 634 | 0.70 | 1.10 | 0.40 |
| rotate | 400 | 5 | 1227 | 3 | 1234 | 1.26 | 2.07 | 0.81 |
| ripple | 25 | 5 | 105 | 26 | 940 | 0.19 | 0.37 | 0.18 |
| ripple | 50 | 5 | 180 | 51 | 3115 | 0.26 | 0.63 | 0.37 |
| ripple | 100 | 5 | 330 | 101 | 11215 | 0.41 | 1.32 | 0.91 |
| ripple | 200 | 5 | 628 | 201 | 42214 | 0.68 | 2.88 | 2.20 |
| ripple | 400 | 5 | 1228 | 401 | 164414 | 1.25 | 11.65 | 10.40 |
| ripple | 800 | 5 | 2428 | 801 | 648814 | 2.40 | 43.63 | 41.23 |
| chain | 50 | 5 | 259 | 3 | 313 | 0.26 | 0.32 | 0.06 |
| chain | 200 | 5 | 1009 | 3 | 1213 | 0.64 | 0.77 | 0.13 |
| chain | 800 | 5 | 4009 | 3 | 4813 | 2.63 | 2.75 | 0.12 |
