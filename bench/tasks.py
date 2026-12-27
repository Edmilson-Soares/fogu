#!/usr/bin/env python3
"""CPU time of many tasks that wait, by number of tasks: the cost of each one should not grow with it.

usage: python3 bench/tasks.py [-n 1000,10000,100000] [-r 3] [-l 20] name=path/to/fogu ...

Each program is compiled with each compiler and run -r times, one compiler after the other. The table has the
median of the CPU time (user + system), in ms. After a run over -l seconds of CPU, larger sizes are not tried.
"""
import argparse, os, resource, signal, statistics, subprocess, sys, tempfile

WAITER = "fn w(go: chan<bool>, out: chan<int>) { const x = <-go\n out <- 1 }\n"
TIMED = "fn w(go: chan<bool>, out: chan<int>) { select { case x = <-go: {}\n case <-timeout(60s): {} }\n out <- 1 }\n"
SUM = " let s = 0\n for i in 0..N { s += <-out ?? 0 }\n print(s)\n"
CASES = {
    "one channel, closed": WAITER + "fn main() {\n const go = chan<bool>()\n const out = chan<int>()\n for i in 0..N { fg w(go, out) }\n close(go)\n" + SUM + "}\n",
    "many senders": "fn w(out: chan<int>) { out <- 1 }\nfn main() {\n const out = chan<int>()\n for i in 0..N { fg w(out) }\n" + SUM + "}\n",
    "timeouts, only added": "fn w() { select { case <-timeout(60s): {} } }\nfn main() {\n for i in 0..N { fg w() }\n print(N)\n}\n",
    "timeouts, cancelled together": TIMED + "fn main() {\n const go = chan<bool>()\n const out = chan<int>(N)\n for i in 0..N { fg w(go, out) }\n close(go)\n" + SUM + "}\n",
    "timeouts, cancelled one by one": TIMED + "fn main() {\n const go = chan<bool>()\n const out = chan<int>()\n for i in 0..N { fg w(go, out) }\n let s = 0\n for i in 0..N { go <- true\n s += <-out ?? 0 }\n print(s)\n}\n",
    "timeouts that end": "fn w(ms: int, out: chan<int>) { select { case <-timeout(ms): {} }\n out <- 1 }\nfn main() {\n const out = chan<int>(N)\n for i in 0..N { fg w(500 + (i * 7919) % 500, out) }\n" + SUM + "}\n",
}


def cpu(program, limit, n):
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    # of CPU and not of the clock: the machine may be busy, or sleep
    r = subprocess.run([program], capture_output=True, text=True,
                       preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_CPU, (limit, limit + 1)))
    if r.returncode in (-signal.SIGXCPU, -signal.SIGKILL):
        return None
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    if r.returncode != 0 or r.stdout != f"{n}\n":
        sys.exit(f"wrong result: {r.returncode} {r.stdout[-200:]!r} {r.stderr[-500:]}")
    return (after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime) * 1000


def main():
    p = argparse.ArgumentParser()
    p.add_argument("-n", default="1000,10000,100000")
    p.add_argument("-r", type=int, default=3)
    p.add_argument("-l", type=int, default=20)
    p.add_argument("compilers", nargs="+")
    a = p.parse_args()
    compilers = [c.split("=", 1) for c in a.compilers]
    print("| case | tasks | " + " | ".join(n for n, _ in compilers) + " |")
    print("|---|---|" + "---|" * len(compilers))
    with tempfile.TemporaryDirectory() as tmp:
        for case, source in CASES.items():
            slow = set()
            for n in map(int, a.n.split(",")):
                programs = {}
                with open(os.path.join(tmp, "p.fg"), "w") as f:
                    f.write(source.replace("N", str(n)))
                for i, (name, fogu) in enumerate(compilers):
                    programs[name] = os.path.join(tmp, f"p{i}")
                    subprocess.run([fogu, "build", f.name, "-o", programs[name]], check=True, capture_output=True)
                times = {name: [] for name in programs}
                for _ in range(a.r):
                    for name, program in programs.items():
                        if name not in slow:
                            t = cpu(program, a.l, n)
                            slow |= {name} if t is None else set()
                            times[name].append(t)
                cells = [f"over {a.l} s" if None in t else f"{statistics.median(t):.0f}" if t else "-" for t in times.values()]
                print(f"| {case} | {n} | " + " | ".join(cells) + " |", flush=True)


main()
