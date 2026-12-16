> Historical data: measured with the programs in the previous syntax (v0.4 or earlier), which no longer exists.

## Compilation and IR (median of 15 `-O0` builds; `passes` = time of Fogu's passes)

| program | configuration | insts | phis | blocks | GVN | SCCP consts | SCCP blocks | passes (ms) | build total (ms) | exe -O0 (B) |
|---|---|---|---|---|---|---|---|---|---|---|
| fib | raw (--no-opt) | 60 | 0 | 17 | 0 | 0 | 0 | 0.000 | 26.4 | 16000 |
| fib | opt (--no-ssa) | 48 | 0 | 17 | 0 | 0 | 0 | 0.080 | 24.7 | 16000 |
| fib | default (opt+ssa) | 34 | 5 | 17 | 0 | 0 | 0 | 0.230 | 24.5 | 16000 |
| fib | +gvn | 34 | 5 | 17 | 0 | 0 | 0 | 0.250 | 25.1 | 16000 |
| fib | +sccp | 34 | 5 | 17 | 0 | 0 | 0 | 0.310 | 23.6 | 16000 |
| fib | +gvn+sccp | 34 | 5 | 17 | 0 | 0 | 0 | 0.350 | 25.2 | 16000 |
| factorial64 | raw (--no-opt) | 36 | 0 | 8 | 0 | 0 | 0 | 0.000 | 22.5 | 15960 |
| factorial64 | opt (--no-ssa) | 29 | 0 | 8 | 0 | 0 | 0 | 0.040 | 22.2 | 15960 |
| factorial64 | default (opt+ssa) | 20 | 2 | 8 | 0 | 0 | 0 | 0.100 | 22.7 | 15960 |
| factorial64 | +gvn | 20 | 2 | 8 | 0 | 0 | 0 | 0.140 | 23.7 | 15960 |
| factorial64 | +sccp | 20 | 2 | 8 | 0 | 0 | 0 | 0.130 | 22.0 | 15960 |
| factorial64 | +gvn+sccp | 20 | 2 | 8 | 0 | 0 | 0 | 0.190 | 24.1 | 15960 |
| divmod | raw (--no-opt) | 38 | 0 | 17 | 0 | 0 | 0 | 0.000 | 24.7 | 16136 |
| divmod | opt (--no-ssa) | 33 | 0 | 17 | 0 | 0 | 0 | 0.060 | 20.0 | 16136 |
| divmod | default (opt+ssa) | 26 | 1 | 17 | 0 | 0 | 0 | 0.160 | 23.0 | 16136 |
| divmod | +gvn | 24 | 1 | 17 | 2 | 0 | 0 | 0.230 | 26.0 | 16136 |
| divmod | +sccp | 26 | 1 | 17 | 0 | 0 | 0 | 0.210 | 22.3 | 16136 |
| divmod | +gvn+sccp | 24 | 1 | 17 | 2 | 0 | 0 | 0.330 | 23.7 | 16136 |
| redundant | raw (--no-opt) | 36 | 0 | 5 | 0 | 0 | 0 | 0.000 | 24.1 | 15800 |
| redundant | opt (--no-ssa) | 24 | 0 | 5 | 0 | 0 | 0 | 0.040 | 23.0 | 15800 |
| redundant | default (opt+ssa) | 15 | 1 | 5 | 0 | 0 | 0 | 0.080 | 22.0 | 15800 |
| redundant | +gvn | 9 | 1 | 5 | 6 | 0 | 0 | 0.110 | 22.1 | 15800 |
| redundant | +sccp | 15 | 1 | 5 | 0 | 0 | 0 | 0.120 | 23.4 | 15800 |
| redundant | +gvn+sccp | 9 | 1 | 5 | 6 | 0 | 0 | 0.150 | 23.4 | 15800 |
| nested_branches | raw (--no-opt) | 20 | 0 | 13 | 0 | 0 | 0 | 0.000 | 22.9 | 15808 |
| nested_branches | opt (--no-ssa) | 10 | 0 | 7 | 0 | 0 | 0 | 0.050 | 22.7 | 15808 |
| nested_branches | default (opt+ssa) | 7 | 1 | 7 | 0 | 0 | 0 | 0.080 | 22.1 | 15808 |
| nested_branches | +gvn | 7 | 1 | 7 | 0 | 0 | 0 | 0.090 | 22.3 | 15808 |
| nested_branches | +sccp | 7 | 1 | 7 | 0 | 0 | 0 | 0.100 | 22.7 | 15808 |
| nested_branches | +gvn+sccp | 7 | 1 | 7 | 0 | 0 | 0 | 0.110 | 23.4 | 15808 |
| loop_constants | raw (--no-opt) | 29 | 0 | 8 | 0 | 0 | 0 | 0.000 | 24.4 | 15808 |
| loop_constants | opt (--no-ssa) | 27 | 0 | 8 | 0 | 0 | 0 | 0.050 | 22.9 | 15808 |
| loop_constants | default (opt+ssa) | 14 | 4 | 8 | 0 | 0 | 0 | 0.100 | 24.4 | 15808 |
| loop_constants | +gvn | 14 | 4 | 8 | 0 | 0 | 0 | 0.140 | 23.6 | 15808 |
| loop_constants | +sccp | 9 | 2 | 5 | 0 | 5 | 1 | 0.140 | 20.8 | 15808 |
| loop_constants | +gvn+sccp | 9 | 2 | 5 | 0 | 5 | 1 | 0.170 | 23.9 | 15808 |
| phi_chains | raw (--no-opt) | 28 | 0 | 10 | 0 | 0 | 0 | 0.000 | 23.1 | 15800 |
| phi_chains | opt (--no-ssa) | 20 | 0 | 10 | 0 | 0 | 0 | 0.040 | 25.5 | 15800 |
| phi_chains | default (opt+ssa) | 7 | 0 | 8 | 0 | 0 | 0 | 0.100 | 24.9 | 15800 |
| phi_chains | +gvn | 7 | 0 | 8 | 0 | 0 | 0 | 0.140 | 22.9 | 15800 |
| phi_chains | +sccp | 7 | 0 | 8 | 0 | 0 | 0 | 0.130 | 23.5 | 15800 |
| phi_chains | +gvn+sccp | 7 | 0 | 8 | 0 | 0 | 0 | 0.150 | 23.1 | 15800 |

## Run time (median, ms)

| program | configuration | -O0 | -O2 |
|---|---|---|---|
| heavy_redundant | raw (--no-opt) | 375 | 221 |
| heavy_redundant | opt (--no-ssa) | 348 | 214 |
| heavy_redundant | default (opt+ssa) | 343 | 222 |
| heavy_redundant | +gvn | 368 | 213 |
| heavy_redundant | +sccp | 340 | 212 |
| heavy_redundant | +gvn+sccp | 360 | 218 |
| heavy_loop_constants | raw (--no-opt) | 179 | 47 |
| heavy_loop_constants | opt (--no-ssa) | 191 | 44 |
| heavy_loop_constants | default (opt+ssa) | 188 | 48 |
| heavy_loop_constants | +gvn | 206 | 44 |
| heavy_loop_constants | +sccp | 252 | 46 |
| heavy_loop_constants | +gvn+sccp | 236 | 49 |
