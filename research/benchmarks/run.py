#!/usr/bin/env python3
"""The same programs in Fôgu, Rust and C: time, memory, and that they print the same.

usage: python3 research/benchmarks/run.py --fogu bin/fogu [--runs 10] [--save results.json] [execution/nbody]...

Each language is built with the optimization that its users have: `fogu build -O2`, `rustc -C opt-level=3`, `cc -O3`.
The runs go in turns (one of each language, then again), so that what slows the machine down slows all three. The time is
that of the clock, as the median and the median absolute deviation (MAD); the memory is the peak that the system
reports. The time of the processor, on all cores, is beside it: a program that waits takes little of it. Floats are compared to 12 digits. Each program has a fingerprint: the SHA-256 of its sources, the compilers, their
options and the machine. With `--save` every run is kept, and a program whose fingerprint is there is not measured again,
unless `--again`."""
import argparse, glob, hashlib, json, math, os, platform, statistics, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
LANGUAGES = ("fogu", "rust", "c", "nearer")
BUILD = {
    "fogu": "{fogu} build -O2 main.fg -o",
    "rust": "rustc --edition 2021 -C opt-level=3 main.rs -o",
    "c": "cc -O3 main.c -lm -pthread -o",
    "nearer": "rustc --edition 2021 -C opt-level=3 nearer.rs -o",
}


def languages(name):
    """`nearer.rs` is there when Rust and Fôgu choose another algorithm: Rust with the one that is nearer to that of Fôgu."""
    return [l for l in LANGUAGES if l != "nearer" or os.path.exists(os.path.join(HERE, name, "nearer.rs"))]


def build(fogu, name, out):
    for language in languages(name):
        command = BUILD[language]
        command = [part.replace("{fogu}", fogu) for part in command.split()] + [os.path.join(out, f"{name}.{language}")]
        os.makedirs(os.path.dirname(command[-1]), exist_ok=True)
        subprocess.run(command, check=True, capture_output=True, cwd=os.path.join(HERE, name))


def environment(fogu):
    text = lambda *command: subprocess.run(command, capture_output=True, text=True).stdout.strip()
    with open(fogu, "rb") as f:
        compiler = hashlib.sha256(f.read()).hexdigest()
    cpu = text("sysctl", "-n", "machdep.cpu.brand_string") if sys.platform == "darwin" else next(
        (line.split(":")[1].strip() for line in open("/proc/cpuinfo") if line.startswith("model name")), "")
    return {"fogu": f"{text(fogu, '--version')} ({compiler})", "rust": text("rustc", "--version"), "c": text("cc", "--version").split("\n")[0],
            "build": BUILD, "system": f"{platform.system()} {platform.release()} {platform.machine()}", "cpu": cpu, "cores": os.cpu_count()}


def fingerprint(name, where):
    h = hashlib.sha256(json.dumps(where, sort_keys=True).encode())
    for source in ["main.fg", "main.rs", "main.c", *(["nearer.rs"] if "nearer" in languages(name) else [])]:
        with open(os.path.join(HERE, name, source), "rb") as f:
            h.update(hashlib.sha256(f.read()).digest())
    return h.hexdigest()


def mad(times):
    middle = statistics.median(times)
    return statistics.median(abs(t - middle) for t in times)


def run(exe):
    read, write = os.pipe()
    start = time.perf_counter()
    p = subprocess.Popen([exe], stdout=write)
    os.close(write)
    with os.fdopen(read) as f:
        text = f.read()
    _, status, usage = os.wait4(p.pid, 0)
    took = time.perf_counter() - start
    p.returncode = status
    if status:
        sys.exit(f"{exe} ended with {status}")
    return text, took, usage.ru_utime + usage.ru_stime, usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)


def same(a, b):
    def equal(x, y):
        return x == y or "." in x and "." in y and math.isclose(float(x), float(y), rel_tol=1e-12)
    return len(a.split()) == len(b.split()) and all(map(equal, a.split(), b.split()))


def measure(fogu, name, out, runs, mark):
    build(fogu, name, out)
    all = languages(name)
    times, cpu, peaks, texts = ({l: [] for l in all} for _ in range(4))
    load = os.getloadavg()[0]
    for _ in range(runs):
        for l in all:
            text, took, used, peak = run(os.path.join(out, f"{name}.{l}"))
            times[l].append(took), cpu[l].append(used), peaks[l].append(peak), texts[l].append(text)
    if not all_same(texts):
        sys.exit(f"{name}: the outputs are not the same")
    return {"fingerprint": mark, "load": [load, os.getloadavg()[0]], "seconds": times, "cpu_seconds": cpu, "peak_bytes": peaks}


def all_same(texts):
    return all(same(texts["rust"][0], t) for every in texts.values() for t in every)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--fogu", required=True)
    a.add_argument("--runs", type=int, default=10)
    a.add_argument("--save")
    a.add_argument("--again", action="store_true")
    a.add_argument("programs", nargs="*")
    a = a.parse_args()
    a.fogu = os.path.abspath(a.fogu)
    where, saved = environment(a.fogu), {}
    if a.save and os.path.exists(a.save) and not a.again:
        with open(a.save) as f:
            before = json.load(f)
        saved = {n: p for n, p in before["programs"].items() if p["fingerprint"] == fingerprint(n, where)}
    names = a.programs or sorted(os.path.relpath(os.path.dirname(p), HERE) for p in glob.glob(os.path.join(HERE, "*", "*", "main.fg")))
    ratios = {"rust": [], "c": []}
    print("| program | Fôgu | Rust | C | Rust / Fôgu | the same, in processor time | nearer Rust / Fôgu | C / Fôgu | peak MB: Fôgu, Rust, C |\n" + "|---" * 9 + "|")
    with tempfile.TemporaryDirectory() as out:
        for name in names:
            if name not in saved:
                saved[name] = measure(a.fogu, name, out, a.runs, fingerprint(name, where))
            times, peaks = saved[name]["seconds"], saved[name]["peak_bytes"]
            mid = {l: statistics.median(times[l]) for l in times}
            cpu = {l: statistics.median(t) for l, t in saved[name]["cpu_seconds"].items()}
            nearer = f"{mid['nearer'] / mid['fogu']:.2f}" if "nearer" in mid else ""
            for l in ratios:
                ratios[l].append(mid[l] / mid["fogu"])
            shown = " | ".join(f"{mid[l]:.3f} s ± {mad(times[l]):.3f}" for l in ("fogu", "rust", "c"))
            memory = ", ".join(f"{statistics.median(peaks[l]) / 1e6:.1f}" for l in ("fogu", "rust", "c"))
            print(f"| {name} | {shown} | {ratios['rust'][-1]:.2f} | {cpu['rust'] / cpu['fogu']:.2f} | {nearer} | {ratios['c'][-1]:.2f} | {memory} |", flush=True)
            if a.save:
                with open(a.save, "w") as f:
                    json.dump({"environment": where, "programs": saved}, f, indent=1)
    middle = {l: statistics.geometric_mean(r) for l, r in ratios.items()}
    print(f"\n{sum(r > 1 for r in ratios['rust'])} of {len(names)} took less time than Rust, {sum(r >= 1.5 for r in ratios['rust'])} of them 1.5 times less.")
    print(f"Geometric mean: Rust / Fôgu {middle['rust']:.2f}, C / Fôgu {middle['c']:.2f}. Above 1, Fôgu took less time.")


if __name__ == "__main__":
    main()
