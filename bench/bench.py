#!/usr/bin/env python3
"""Benchmarks of the Fogu pipeline (use the release binary): python3 bench/bench.py"""
import os, re, statistics, subprocess, sys, tempfile, time

FOGU = os.path.join(os.path.dirname(__file__), "..", "target", "release", "fogu")
EX = os.path.join(os.path.dirname(__file__), "..", "examples")
BN = os.path.dirname(__file__)
CONFIGS = [
    ("raw (--no-opt)", ["--no-opt"]),
    ("opt (--no-ssa)", ["--no-ssa"]),
    ("default (opt+ssa)", []),
    ("+gvn", ["--gvn"]),
    ("+sccp", ["--sccp"]),
    ("+gvn+sccp", ["--gvn", "--sccp"]),
]
STATIC = [("fib", EX), ("factorial64", EX), ("divmod", EX), ("redundant", EX),
          ("nested_branches", EX), ("loop_constants", EX), ("phi_chains", EX)]
HEAVY = [("heavy_redundant", BN), ("heavy_loop_constants", BN)]

def stats(path, flags):
    e = subprocess.run([FOGU, "build", path, *flags, "--stats", "--emit", "fogu-ir", "-o", os.devnull],
                       capture_output=True, text=True).stderr
    line = None
    for key in ("fogu-ir final", "fogu-ir lowered"):
        m = re.search(r"\[stats\] " + key + r"\s*: (.*)", e)
        if m:
            line = m.group(1); break
    kv = dict(re.findall(r"(\w+)=(\d+)", line))
    t = re.search(r"fogu-passes=([\d.-]+)", e)
    g = re.search(r"\[stats\] gvn\s*: GvnStats \{ local: (\d+), global: (\d+), phis_merged: (\d+)", e)
    s = re.search(r"\[stats\] sccp\s*: SccpStats \{ constants: (\d+), phis_resolved: (\d+), branches_folded: (\d+), blocks_removed: (\d+)", e)
    return dict(insts=int(kv["insts"]), phis=int(kv["phis"]), blocks=int(kv["blocks"]),
                fogu_ms=float(t[1]) if t and t[1] != "-" else 0.0,
                gvn=sum(map(int, g.groups())) if g else 0,
                sccp_consts=int(s[1]) if s else 0, sccp_blocks=int(s[4]) if s else 0)

def build(path, flags, opt, out):
    t = time.perf_counter()
    subprocess.run([FOGU, "build", path, *flags, f"-O{opt}", "-o", out], check=True, capture_output=True)
    return (time.perf_counter() - t) * 1000

def runtime(exe, n):
    ts = []
    for _ in range(n):
        t = time.perf_counter(); subprocess.run([exe], capture_output=True); ts.append(time.perf_counter() - t)
    return statistics.median(ts) * 1000

def main():
    tmp = tempfile.mkdtemp()
    print("## Compilation and IR (median of 15 `-O0` builds; `passes` = time of Fogu's passes)\n")
    print("| program | configuration | insts | phis | blocks | GVN | SCCP consts | SCCP blocks | passes (ms) | build total (ms) | exe -O0 (B) |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    for name, d in STATIC:
        p = os.path.join(d, name + ".fg")
        for label, flags in CONFIGS:
            runs = [stats(p, flags) for _ in range(15)]
            st = runs[0]
            fogu_ms = statistics.median(r["fogu_ms"] for r in runs)
            exe = os.path.join(tmp, "a.out")
            tot = statistics.median(build(p, flags, 0, exe) for _ in range(15))
            size = os.path.getsize(exe)
            print(f"| {name} | {label} | {st['insts']} | {st['phis']} | {st['blocks']} | {st['gvn']} | {st['sccp_consts']} | {st['sccp_blocks']} | {fogu_ms:.3f} | {tot:.1f} | {size} |")
    print("\n## Run time (median, ms)\n")
    print("| program | configuration | -O0 | -O2 |")
    print("|---|---|---|---|")
    for name, d in HEAVY:
        p = os.path.join(d, name + ".fg")
        for label, flags in CONFIGS:
            row = []
            for o in (0, 2):
                exe = os.path.join(tmp, f"{name}{o}")
                build(p, flags, o, exe)
                row.append(runtime(exe, 5))
            print(f"| {name} | {label} | {row[0]:.0f} | {row[1]:.0f} |")
main()
