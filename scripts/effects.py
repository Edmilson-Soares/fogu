#!/usr/bin/env python3
"""Is what a program does always in the answer of `fogu check --effects`? On macOS, with no special rights.

Each program runs with scripts/effects_trace.c, which writes the functions of the system that it calls, and
the native function of the standard modules that was running. Two checks:

- the native function has that capability in NATIVE, of src/frontend/effects.rs;
- the answer has it for the function that ran: `main`, or one of a random program, which runs alone.

    scripts/effects.py [--random <programs>] [--seed <n>] [file.fg]...

Without files: the programs of tests/std, tests/any and tests/m1 to m5 that have an expected output. What the
runtime does by itself (its clock, for the tasks, and the numbers of the hash tables of Rust) is not counted,
nor what the system reads to find a name of a machine or the current folder.
"""
import collections, json, os, random, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FOGU = os.environ.get("FOGU", str(ROOT / "target/release/fogu"))
KINDS = ["files", "network", "processes", "environment", "clock", "randomness"]
# they are not in the answer: docs/EFFECTS.md
OWN = re.compile(r"hashmap_random_keys|RandomState| getaddrinfo (?!my_)|_getcwd ")
# the clock of the tasks
TASKS = re.compile(r"7runtime4task|7runtime6worker")

externs = set()
for f in (ROOT / "std").rglob("*.fg"):
    externs |= set(re.findall(r"^extern (?:blocking )?fn (\w+)", f.read_text(), re.M))
source = (ROOT / "src/frontend/effects.rs").read_text()
table = [(n, set(u.lower().split(" | ")) - {"0"}) for n, u in re.findall(r'^    \("(fogu_\w+\*?)", ([A-Z| 0]+)\),$', source, re.M)]


def native(name):
    return next(uses for known, uses in table if known == name or (known.endswith("*") and name.startswith(known[:-1])))


def traced(exe, args, tmp, name):
    """The set of (capability, native function or None, function of the system)."""
    log = tmp / f"{name}.trace"
    log.unlink(missing_ok=True)
    env = dict(os.environ, EFFECTS_TRACE=str(log), DYLD_INSERT_LIBRARIES=str(tmp / "trace.dylib"))
    try:
        o = subprocess.run([str(exe), *args], env=env, cwd=tmp, stdin=subprocess.DEVNULL, capture_output=True, timeout=120)
    except subprocess.TimeoutExpired:
        return None
    found = set()
    for line in log.read_text(errors="replace").splitlines() if log.exists() else []:
        kind, call, *stack = line.split(" ")
        if OWN.search(line):
            continue
        who = next((s for s in stack if s in externs), None)
        # `case <-timeout(ms)`, and not the clock of the tasks
        if who is None and kind == "clock" and "add_timer" in line:
            who = "timeout"
        elif kind == "clock" and TASKS.search(line):
            who = None
        found.add((kind, who, call))
    return found if o.returncode >= 0 else None


def answer(file):
    o = subprocess.run([FOGU, "check", "--effects", "--json", str(file)], capture_output=True, text=True)
    if o.returncode:
        return None
    all = collections.defaultdict(dict)
    for f in json.loads(o.stdout)["functions"]:
        # a function that is checked for several types: what any of them uses
        for u in f["uses"]:
            k = all[f["name"].split("(")[0]]
            k[u["capability"]] = k.get(u["capability"], False) or u["certain"]
        all[f["name"].split("(")[0]]
    return all


LEAVES = [
    ("files", 'if fs.exists("/tmp") { return 1 } return 2'),
    ("files", 'const l, e = fs.list("/") if e { return 0 } return len(l)'),
    ("network", 'const s, e = tcp.connect("127.0.0.1:1") if e { return 1 } s.close() return 2'),
    ("processes", 'const r, e = process.run("true", []) if e { return 1 } return r.code'),
    ("environment", 'return len(process.env("HOME") ?? "")'),
    ("clock", "return time.now() % 10"),
    ("clock", "time.sleep(1) return 1"),
    ("randomness", "return math.randomInt(1, 9)"),
    ("randomness", "return len(crypto.uuid())"),
    ("files", 'const p, e = path.safeJoin("/tmp", "a") if e { return 1 } return len(p)'),
    ("nothing", 'return len(json.stringify([1, 2]))'),
    ("nothing", "return 7"),
]
# `C` is a call of another function, and `N` a number that makes names different
WAYS = [
    "return C",
    "const f = () => C return f()",
    "return apply((x) => x + C)",
    "return apply2((x) => x * C)",
    "const l: list<fn(): int> = [() => 1, () => C] let n = 0 for f in l { n += f() } return n",
    "const m: map<str, fn(): int> = {a: () => C} const f = m[\"a\"] if f != nil { return f() } return 0",
    "const h = new Holder(() => C) return h.go()",
    "const h: any = {go: () => C} return int(h.go())",
    "const f: any = () => C return int(f())",
    "const f: any = () => C const g: fn(): int = f return g()",
    "const t = fg task(() => C) return <-t",
    "const c = chan<fn(): int>(1) c <- () => C const f = <-c if f != nil { return f() } return 0",
    "return [1, 2].map((x) => x + C).reduce((a, x) => a + x, 0)",
    "const s = new SN() return s.n + s.more()",
    "let n = 0 { defer note(C) n = 1 } return n",
    "const x = if N % 2 == 0 { C } else { C + 1 } return x",
    "fn inside(): int { return C } return inside()",
    "const g = keep(() => C) return g()",
    "const a: any = new SN() return int(a.more())",
    "let k = () => 1 k = () => C return k()",
    "select { case <-timeout(1): return C }",
    "const f = fN return apply0(f)",
    "return loose(C)",
    "const r, e = failing(() => C) if e { return 0 } return r",
    "return top()",
]
COMMON = """import * as fs from "fogu:fs"
import * as tcp from "fogu:net/tcp"
import * as process from "fogu:process"
import * as time from "fogu:time"
import * as math from "fogu:math"
import * as crypto from "fogu:crypto"
import * as path from "fogu:path"
import * as json from "fogu:json"

fn apply(f: fn(int): int): int { return f(1) }
fn apply2(f: fn(int): int): int { return apply((x) => f(x) + 1) }
fn apply0(f: fn(): int): int { return f() }
fn task(f: fn(): int): int { return f() }
fn keep(f: fn(): int): fn(): int { return () => f() + 1 }
fn note(n: int) { if n < 0 { print(n) } }
fn loose(x) { return x }
fn failing(f: fn(): int): (int, error) { const n = f() if n < -5 { return nil, error("less") } return n, nil }
struct Holder {
    f: fn(): int = () => 0
    new(f: fn(): int) { self.f = f }
    go(): int { return self.f() }
}
"""


def program(r):
    out, names = [COMMON], []
    for i in range(r.randint(6, 12)):
        name = f"f{i}"
        if i < 2 or r.random() < 0.3:
            out.append(f"fn {name}(): int {{ {r.choice(LEAVES)[1]} }}")
            names.append(name)
            continue
        way, call = r.choice(WAYS), r.choice(names)
        if "SN" in way:
            out.append(f"struct S{i} {{ n: int = 0 new() {{ self.n = {r.choice(names)}() }} more(): int {{ return {call}() }} }}")
        if "top()" in way:
            out.append(f"const top{i} = () => {call}()\nfn use{i}(): int {{ return top{i}() }}")
            way = f"return use{i}()"
        if "fN" in way:
            way = way.replace("fN", call)
        body = way.replace("SN", f"S{i}").replace("N", str(i)).replace("C", f"{call}()")
        out.append(f"fn {name}(): int {{ {body} }}")
        names.append(name)
    runs = "\n".join(f'    if which == "{n}" {{ print({n}()) }}' for n in names)
    out.append(f'fn main() {{\n    const which = process.args.join("")\n{runs}\n}}\n')
    return "\n".join(out), names


def main():
    args = sys.argv[1:]
    count, seed, files = 0, 1, []
    while args:
        a = args.pop(0)
        if a == "--random":
            count = int(args.pop(0))
        elif a == "--seed":
            seed = int(args.pop(0))
        else:
            files.append(Path(a).resolve())
    if not files and not count:
        for folder in ["std", "any", "m1", "m2", "m3", "m4"]:
            files += [f for f in sorted((ROOT / "tests" / folder).glob("*.fg")) if f.with_suffix(".out").exists() and "err_" not in f.name]
        files += [f for f in sorted((ROOT / "tests/m5").glob("*/main.fg")) if (f.parent / "main.out").exists() and "err_" not in f.parent.name]
    bad, tally, seen_natives, skipped = [], collections.Counter(), set(), []

    with tempfile.TemporaryDirectory(prefix="fogu_effects_") as t:
        tmp = Path(t)
        subprocess.run(["cc", "-dynamiclib", "-O1", "-fno-omit-frame-pointer", "-o", str(tmp / "trace.dylib"), str(ROOT / "scripts/effects_trace.c")], check=True)

        def judge(label, found, says, base=frozenset()):
            for kind, who, call in found - base:
                if who is None:
                    tally[f"by the runtime: {kind}"] += 1
                    # a thread of the runtime that works for the program, such as the one that looks for names
                    if kind not in ("clock", "environment") and kind not in says:
                        bad.append(f"{label}: {kind} ({call}, in a thread) is not in the answer")
                    continue
                seen_natives.add(who)
                tally["seen"] += 1
                if who != "timeout" and kind not in native(who):
                    bad.append(f"{who}: uses {kind} ({call}), and NATIVE does not say it ({label})")
                if kind not in says:
                    bad.append(f"{label}: {kind} ({who}) is not in the answer")

        def build(file, name):
            exe = tmp / name
            o = subprocess.run([FOGU, "build", str(file), "-o", str(exe)], capture_output=True, text=True)
            return exe if o.returncode == 0 else o.stderr

        def one(job):
            n, file = job
            says, exe = answer(file), build(file, f"p{n}")
            found = traced(exe, [], tmp, f"p{n}") if isinstance(exe, Path) and says else None
            if isinstance(exe, Path):
                exe.unlink()
            return file, says, found

        def many(n):
            src, names = program(random.Random(seed * 100003 + n))
            file = tmp / f"r{n}.fg"
            file.write_text(src)
            says, exe = answer(file), build(file, f"r{n}")
            if not says or not isinstance(exe, Path):
                return n, src, None, exe
            runs = {f: traced(exe, [f], tmp, f"r{n}") for f in ["none", *names]}
            exe.unlink()
            return n, src, says, runs

        with ThreadPoolExecutor(3) as pool:
            for file, says, found in pool.map(one, enumerate(files)):
                name = str(file.relative_to(ROOT)) if file.is_relative_to(ROOT) else str(file)
                if found is None:
                    skipped.append(name)
                else:
                    tally["programs"] += 1
                    judge(name, found, says["main"])
            for n, src, says, runs in pool.map(many, range(count)):
                if says is None:
                    bad.append(f"random program {n} does not compile: {runs}\n{src}")
                    continue
                tally["random programs"] += 1
                base = runs["none"] or set()
                for f, found in runs.items():
                    if f == "none":
                        continue
                    if found is None:
                        bad.append(f"random program {n}: {f} did not end")
                        continue
                    tally["functions that ran alone"] += 1
                    before = len(bad)
                    judge(f"random program {n}, {f}", found, says[f], frozenset(base))
                    if len(bad) > before:
                        bad.append(src)
                    did = {k for k, who, _ in found - base if who}
                    for k in KINDS:
                        if k in says[f]:
                            tally[f"{'certain' if says[f][k] else 'possible'}, and {'it did' if k in did else 'it did not'}"] += 1
    for k, v in sorted(tally.items()):
        print(f"{k}: {v}")
    print(f"native functions seen at work: {len(seen_natives)} of {len(externs)}")
    if skipped:
        print("not measured (they do not end, or do not build here):", " ".join(skipped))
    for b in dict.fromkeys(bad):
        print("WRONG", b)
    print("wrong:", len(set(bad)))
    return bool(bad)


sys.exit(main())
