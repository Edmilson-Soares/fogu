# Fogu: pipeline, contracts and pass order

## 1. Order

```
source → lexer → parser → modules → types → ownership → lowering → Fogu IR (slots)
  verify(cfg,types)
  [opt]                         opt over slots             verify
  [ssa]  mem2reg                pruned SSA                 verify + verify_promoted
  [opt]                         opt over SSA               verify + verify_promoted
  [--sccp]  sccp  → opt                                    verify + verify_promoted
  [--gvn]   gvn   → opt                                    verify + verify_promoted
  [-O2]     once  → opt                                    verify + verify_promoted
  → LLVM IR (two passes for the phis) → LLVM -O0..-O3 → executable / JIT
```

Normal configuration: `opt → mem2reg → opt`, and `once → opt` with `-O2` and `-O3`. `--sccp` and `--gvn` are explicit and optional and require SSA.
When both are active the order is always SCCP and then GVN.

**What the passes do not see yet.** In Fogu, integer arithmetic checks for overflow, and the lowering emits it as calls to
internal helpers (`__fogu_add`, `__fogu_mul`, …), like `float` operations. Only `once` knows what these calls do. No other pass looks inside a call: GVN does not number them and SCCP does not
compute them. On programs made of arithmetic, such as `examples/redundant.fg` and `examples/loop_constants.fg`, `--gvn` and `--sccp`
therefore find nothing. They work on comparisons, `bool` values and constants that go through branches. The helpers are marked
`alwaysinline`, so LLVM is the one that optimizes across them.

**Checks made once.** `once` (`src/ir/once.rs`) gives a loop a second copy without the checks that can be made before it: that the last index is below the length of the list, and that what goes into the arithmetic is at most 2^30, so that no result overflows. These conditions are computed in front of the loop. If they are true the copy runs. If one is false the loop as it was written runs, with every check, and an error comes at the same pass, with the same message and line, as with `-O0`. It only takes a loop that cannot change the length of a list, with counters that go up or down by the same step. `tests/m3/loops.py` makes loops at random and compares `-O0` with `-O2`.

**What LLVM is told.** The backend says which addresses always have a value (`dereferenceable`, `nonnull`, `align`), which kinds of memory never overlap (TBAA), and gives a small function that calls itself up to three copies to put where it is called. `fogu run -O2` lets LLVM use every instruction of the processor. `fogu build` makes an executable for any processor of the target.

## 2. Per-phase contracts

| Phase | Precondition | Postcondition |
|---|---|---|
| lowering | program with checked types and ownership | valid CFG, all blocks reachable, variables in slots |
| opt (slots) | valid CFG | same; no `condbr c,X,X`; edges and phis updated atomically |
| mem2reg | slots; every read dominated by a write | no slots/load/store; pruned phis; no trivial or dead phis (`verify_promoted`) |
| opt (SSA) | valid SSA | same; idempotent (a second run changes nothing) |
| SCCP | promoted SSA | same; only removes unreachable edges/blocks, substitutes proven constants, resolves phis; never removes traps or calls |
| GVN | promoted SSA | same; only replaces with an equivalent dominating value; calls, loads and stores are never numbered; `div`/`rem` only by another identical dominating division |
| once | promoted SSA | same; the original loop is still there, unless nothing had to be checked; no check is dropped without a condition in front that implies it |
| backend | verified IR | LLVM IR verified by `module.verify()`; phis in two passes; each `fogu_*` of the runtime is declared with the types that it has there (`tests/compiler/abi.rs`, with pointers of 64 and of 32 bits) |

`check_owned` looks at ownership (`src/ir/owned.rs`), after the same phases as `verify_promoted`, in a debug build and in `tests/compiler`; a release build does not run it, because it takes up to 4% of a compilation with `-O0` each time. On every path a value is freed at most once and not used after that, and one that a function made and kept in its temporary is not forgotten at a `ret` nor in a loop. It follows values through `phi` and calls. It does not follow a value that is in the memory of another one, nor those that count references (channels, functions, `any`). It needs SSA.

Global invariants: determinism (same input, same textual IR), idempotence of the optimizer, no pass
invents `undef`, one CFG edge corresponds to exactly one phi entry.

## 3. Flags

| Flag | Effect |
|---|---|
| (none) | `opt → mem2reg → opt`, and `once → opt` with `-O2` or `-O3` |
| `--no-ssa` | keeps slots (diagnostics). Still runs `opt` |
| `--no-opt` | **no** Fogu pass; implies `--no-ssa` (unless `--ssa` is given) |
| `--fogu-opt`, `--ssa` | explicit forms of the default behavior; they win over `--no-opt`/`--no-ssa` |
| `--sccp`, `--gvn` | optional passes; error if SSA is off |
| `-O0..-O3` | LLVM level (independent of Fogu passes) |

**`--no-opt` is not a synonym of `--no-ssa`.** They are different dimensions: `--no-ssa` turns off slot promotion
but leaves the optimizer running over slots; `--no-opt` turns off all Fogu passes. The matrix entry
`--no-opt --ssa` (mem2reg only, no optimizer) is valid and tested.

Contradictory combinations rejected: `--no-ssa --ssa`, `--no-opt --fogu-opt`, `--gvn`/`--sccp` without SSA.

## 4. Benchmark methodology

The same programs in Fôgu, Rust and C, and how they are measured, are in `research/benchmarks/`.
`bench/bench.py` (compilation/IR/execution tables), `bench/measure.py` (interleaved measurement, CPU pinned with
`taskset`, warm-up, quantiles min/p25/median/p75/p90/max and deviation), `bench/programs_bench.py` (6 larger
programs × 4 configurations × -O0/-O2), `bench/scale.py` + `gen_scale.py` (SCCP cost vs size).
The `bench/results*.md` files are historical: they were measured with the previous syntax, where arithmetic was not checked.
Rules: release build, equal results verified before measuring, median and distribution (never just one value),
comparison only between interleaved measurements in the same session. The VM does not expose hardware counters.
