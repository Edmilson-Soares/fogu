#!/usr/bin/env python3
"""Cost of SCCP as a function of size (release build). python3 bench/scale.py"""
import os, re, statistics, subprocess, sys, tempfile
HERE = os.path.dirname(os.path.abspath(__file__))
FOGU = os.path.join(HERE, "..", "target", "release", "fogu")
tmp = tempfile.mkdtemp()
print("| family | K | blocks | insts | rounds | evaluations | passes without SCCP (ms) | passes with SCCP (ms) | SCCP (ms) |")
print("|---|---|---|---|---|---|---|---|---|")
def passes(path, flags):
    e = subprocess.run([FOGU, "build", path, *flags, "--stats", "--emit", "fogu-ir", "-o", os.devnull], capture_output=True, text=True).stderr
    t = float(re.search(r"fogu-passes=([\d.]+)", e)[1])
    return t, e
for kind, ks in (("wide", (50, 200, 800, 3200)), ("rotate", (25, 50, 100, 200, 400)), ("ripple", (25, 50, 100, 200, 400, 800)), ("chain", (50, 200, 800))):
    for k in ks:
        p = os.path.join(tmp, f"{kind}{k}.fg")
        open(p, "w").write(subprocess.run([sys.executable, os.path.join(HERE, "gen_scale.py"), kind, str(k)], capture_output=True, text=True).stdout)
        base = statistics.median(passes(p, [])[0] for _ in range(7))
        runs = [passes(p, ["--sccp"]) for _ in range(7)]
        with_ = statistics.median(r[0] for r in runs)
        e = runs[0][1]
        m = re.search(r"\[stats\] fogu-ir lowered\s*: .*?blocks=(\d+) insts=(\d+)", e)
        r = re.search(r"rounds: (\d+), evals: (\d+)", e)
        print(f"| {kind} | {k} | {m[1]} | {m[2]} | {r[1]} | {r[2]} | {base:.2f} | {with_:.2f} | {with_ - base:.2f} |")
