#!/usr/bin/env python3
"""Interleaved measurement of executables (CPU pinned with taskset where there is one, as on Linux; warm-up, distribution).
usage: measure.py [--reps N] [--cpu K] name=path ..."""
import argparse, shutil, statistics, subprocess, time

PIN = shutil.which("taskset")

def pct(xs, p):
    xs = sorted(xs); k = (len(xs) - 1) * p / 100
    lo, hi = int(k), min(int(k) + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)

def run_once(path, cpu):
    t = time.perf_counter()
    subprocess.run([*(["taskset", "-c", str(cpu)] if PIN else []), path], capture_output=True, check=True)
    return (time.perf_counter() - t) * 1000

def measure(exes, reps=30, cpu=1, warm=3):
    names = list(exes)
    for _ in range(warm):
        for n in names:
            run_once(exes[n], cpu)
    samples = {n: [] for n in names}
    for _ in range(reps):          # interleaved: A B C A B C ...
        for n in names:
            samples[n].append(run_once(exes[n], cpu))
    return samples

def summary(samples):
    base = None
    rows = []
    for n, xs in samples.items():
        med = statistics.median(xs)
        base = base or med
        rows.append((n, min(xs), pct(xs, 25), med, pct(xs, 75), pct(xs, 90), max(xs), statistics.pstdev(xs), med / base))
    return rows

def table(rows):
    out = ["| variant | min | p25 | median | p75 | p90 | max | std dev | vs 1st |", "|---|---|---|---|---|---|---|---|---|"]
    for n, a, b, c, d, e, f, g, r in rows:
        out.append(f"| {n} | {a:.0f} | {b:.0f} | {c:.0f} | {d:.0f} | {e:.0f} | {f:.0f} | {g:.1f} | {r:.2f}x |")
    return "\n".join(out)

if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--reps", type=int, default=30)
    ap.add_argument("--cpu", type=int, default=1)
    ap.add_argument("items", nargs="+")
    a = ap.parse_args()
    exes = dict(i.split("=", 1) for i in a.items)
    print(table(summary(measure(exes, a.reps, a.cpu))))
