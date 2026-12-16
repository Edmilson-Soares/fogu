#!/usr/bin/env python3
"""M6.1: compiles bench/programs/*.fg (large N) in 4 configurations and measures them interleaved.
usage: programs_bench.py [--reps N] [--olevel 0|2]   (writes the table to stdout)"""
import argparse, os, subprocess, sys, tempfile
sys.path.insert(0, os.path.dirname(__file__))
from measure import measure, summary

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FOGU = os.path.join(ROOT, "target/release/fogu")
PROGS = {"collatz": 300000, "primes": 1500000, "gcd_sum": 3000, "state_machine": 60000000,
         "redundancy": 30000000, "nested_sum": 600}
CONFIGS = {"no-passes": ["--no-opt"], "normal": [], "sccp": ["--sccp"], "sccp+gvn": ["--sccp", "--gvn"]}

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--reps", type=int, default=15); ap.add_argument("--olevel", default="0")
    a = ap.parse_args()
    tmp = tempfile.mkdtemp()
    for name, n in PROGS.items():
        src = open(f"{ROOT}/bench/programs/{name}.fg").read().replace("@N@", str(n))
        sp = f"{tmp}/{name}.fg"; open(sp, "w").write(src)
        exes, results = {}, set()
        for cfg, fl in CONFIGS.items():
            exe = f"{tmp}/{name}.{cfg}"
            subprocess.run([FOGU, "build", sp, f"-O{a.olevel}", *fl, "-o", exe], check=True, capture_output=True)
            results.add(subprocess.run([exe], check=True, capture_output=True, text=True).stdout.strip()); exes[cfg] = exe
        assert len(results) == 1, f"{name}: different results {results}"
        print(f"\n### {name} (N={n}, result={results.pop()}, -O{a.olevel})\n")
        rows = summary(measure(exes, reps=a.reps))
        print("| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |\n|---|---|---|---|---|---|---|---|---|")
        for r in rows: print("| %s | %.0f | %.0f | %.0f | %.0f | %.0f | %.0f | %.1f | %.2fx |" % r)
main()
