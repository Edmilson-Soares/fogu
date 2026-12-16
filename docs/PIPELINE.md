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
  → LLVM IR (two passes for the phis) → LLVM -O0..-O3 → executable / JIT
```

Normal configuration: `opt → mem2reg → opt`. `--sccp` and `--gvn` are explicit and optional and require SSA.
When both are active the order is always SCCP and then GVN.

**What the passes do not see yet.** In Fogu, integer arithmetic checks for overflow, and the lowering emits it as calls to
internal helpers (`__fogu_add`, `__fogu_mul`, …), like `float` operations. No Fogu pass looks inside a call: GVN does not number them and SCCP does not
compute them. On programs made of arithmetic, such as `examples/redundant.fg` and `examples/loop_constants.fg`, `--gvn` and `--sccp`
therefore find nothing. They work on comparisons, `bool` values and constants that go through branches. The helpers are marked
`alwaysinline`, so LLVM is the one that optimizes across them.

## 2. Per-phase contracts

| Phase | Precondition | Postcondition |
|---|---|---|
| lowering | program with checked types and ownership | valid CFG, all blocks reachable, variables in slots |
| opt (slots) | valid CFG | same; no `condbr c,X,X`; edges and phis updated atomically |
| mem2reg | slots; every read dominated by a write | no slots/load/store; pruned phis; no trivial or dead phis (`verify_promoted`) |
| opt (SSA) | valid SSA | same; idempotent (a second run changes nothing) |
| SCCP | promoted SSA | same; only removes unreachable edges/blocks, substitutes proven constants, resolves phis; never removes traps or calls |
| GVN | promoted SSA | same; only replaces with an equivalent dominating value; calls, loads and stores are never numbered; `div`/`rem` only by another identical dominating division |
| backend | verified IR | LLVM IR verified by `module.verify()`; phis in two passes |

Global invariants: determinism (same input, same textual IR), idempotence of the optimizer, no pass
invents `undef`, one CFG edge corresponds to exactly one phi entry.

## 3. Flags

| Flag | Effect |
|---|---|
| (none) | `opt → mem2reg → opt` |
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

`bench/bench.py` (compilation/IR/execution tables), `bench/measure.py` (interleaved measurement, CPU pinned with
`taskset`, warm-up, quantiles min/p25/median/p75/p90/max and deviation), `bench/programs_bench.py` (6 larger
programs × 4 configurations × -O0/-O2), `bench/scale.py` + `gen_scale.py` (SCCP cost vs size).
The `bench/results*.md` files are historical: they were measured with the previous syntax, where arithmetic was not checked.
Rules: release build, equal results verified before measuring, median and distribution (never just one value),
comparison only between interleaved measurements in the same session. The VM does not expose hardware counters.
