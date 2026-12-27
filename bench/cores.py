#!/usr/bin/env python3
"""The programs of bench/cores with 1, 2, 4 and 8 cores: the best and the median of some runs, the speed against one
core, the peak memory and the load of the machine in each moment.

usage: bench/cores.py [--runs 7] [--fogu bin/fogu]
"""
import argparse, os, platform, re, statistics, subprocess, sys, tempfile, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
a = argparse.ArgumentParser()
a.add_argument("--runs", type=int, default=7)
a.add_argument("--fogu", default=os.path.join(ROOT, "bin", "fogu"))
a = a.parse_args()
folder = tempfile.mkdtemp()
version = subprocess.run([a.fogu, "--version"], capture_output=True, text=True).stdout.strip()
print(f"{version}, {platform.platform()}, {platform.machine()}, {os.cpu_count()} threads of the processor, build -O2, {a.runs} runs")
print("| program | cores | best, ms | median, ms | against 1 core | CPU, ms | peak RSS, MB | output | load |\n|---|---|---|---|---|---|---|---|---|")
for name in ("hello", "split", "waiting", "many", "sleepers"):
    exe = os.path.join(folder, name)
    subprocess.run([a.fogu, "build", "-O2", os.path.join(ROOT, "bench", "cores", name + ".fg"), "-o", exe], check=True, capture_output=True)
    subprocess.run([exe], capture_output=True)  # the first run of a new file is slower: the system checks it
    one = None
    for cores in (1, 2, 4, 8):
        times, cpu, peak, said = [], [], 0, set()
        for _ in range(a.runs):
            start = time.perf_counter()
            p = subprocess.run(["/usr/bin/time", "-l" if sys.platform == "darwin" else "-v", exe], env={**os.environ, "FOGU_CORES": str(cores)}, capture_output=True, text=True)
            times.append((time.perf_counter() - start) * 1000)
            said.add(f"exit {p.returncode}: {p.stdout.split()[0] if p.stdout else ''}")
            mac = re.search(r"([\d.,]+) user\s+([\d.,]+) sys", p.stderr)
            linux = re.findall(r"(?:User|System) time \(seconds\): ([\d.]+)", p.stderr)
            cpu.append(sum(float(x.replace(",", ".")) for x in (mac.groups() if mac else linux)) * 1000)
            size = re.search(r"(\d+)\s+maximum resident|Maximum resident set size \(kbytes\): (\d+)", p.stderr)
            peak = max(peak, int(size[1]) / 2**20 if size[1] else int(size[2]) / 1024)
        one = one or min(times)
        print(f"| {name} | {cores} | {min(times):.0f} | {statistics.median(times):.0f} | {one / min(times):.1f} | {statistics.median(cpu):.0f} | {peak:.0f} | {', '.join(sorted(said))} | {os.getloadavg()[0]:.0f} |", flush=True)
