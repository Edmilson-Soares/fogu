#!/usr/bin/env python3
"""Random programs that check, change, lend and read one `T?` through branches and loops. The read has no check beside it:
the compiler refuses it, or the value is there every time. A program that reads a `nil` is a defect.

usage: scripts/flow.py [--fogu bin/fogu] [--seed 1] [--count 200] [--jobs 4] [--show]   (--show prints one program)
"""
import argparse, concurrent.futures, os, random, subprocess, sys, tempfile
from collections import Counter

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TYPES = [("String", '"' + "v" * 24 + '" + str(1)', "len(x)", "25"), ("P", "new P()", "x.n", "24"), ("int", "24", "x + 1", "25")]
CONDITIONS = ["r(2) == 0", "r(3) == 0", "x != nil", "x == nil", "x != nil && r(2) == 0", "x == nil || r(2) == 0", "!(x == nil)",
              "r(2) == 0 || x == nil", "lend(&mut x)", "!lend(&mut x)", "x != nil || lend(&mut x)"]


def program(seed):
    """The source and the number that each read prints."""
    r = random.Random(seed)
    ty, value, use, shown = r.choice(TYPES)
    names = iter(range(1000000))

    def block(depth, loop, count=None):
        return [line for _ in range(count or r.randint(1, 3)) for line in statement(depth, loop)]

    def statement(depth, loop):
        c, i, cond = r.random(), f"i{next(names)}", r.choice(CONDITIONS)
        inside = lambda count=None: block(depth + 1, loop, count)
        body = lambda: block(depth + 1, True)
        if depth > 3 or c < 0.22:
            return [r.choice([f"x = {value}", f"x = {value}", "x = nil", "lend(&mut x)", f"const {i} = r(2) == 0 ? lend(&mut x) : true"])]
        if c < 0.45:
            return [f"if {cond} {{", *inside(), *(["} else {", *inside()] if r.random() < 0.5 else []), "}"]
        if c < 0.6:
            return [f"for {i} in 0..r(3) {{", *body(), "}"]
        if c < 0.66:
            return [f"for {i} in [1, 2] {{", *body(), "}"]
        if c < 0.73:
            more = f" && ({cond})" if r.random() < 0.5 else ""
            return [f"let {i} = 0", f"while {i} < 3{more} {{", f"{i} += 1", *body(), "}"]
        if c < 0.79:
            return [f"let {i} = 0", "loop {", f"{i} += 1", f"if {i} > 3 {{ break }}", *body(), "}"]
        if c < 0.9 and loop:
            return [f"if {cond} {{", *(inside(1) if r.random() < 0.5 else []), r.choice(["break", "continue"]), "}"]
        if c < 0.95:
            return [f"if {cond} {{", *(inside(1) if r.random() < 0.3 else []), "return", "}"]
        return ["select {", "case c <- 1:", *inside(), "<-c", "default:", *inside(), "}"]

    lines = block(0, False, r.randint(2, 4))
    lines.insert(r.randrange(len(lines) + 1) if r.random() < 0.5 else len(lines), f"print({use})")
    body = "\n    ".join(lines)
    return f"""// seed {seed}
struct P {{ n: int = 24 }}
let seed = {seed}
fn r(n: int): int {{
    seed = (seed * 1103515245 + 12345) % 2147483648
    return seed / 65536 % n
}}
fn lend(o: &mut {ty}?): bool {{
    if r(2) == 0 {{ *o = nil }}
    return r(2) == 0
}}
fn run(start: bool) {{
    const c = chan<int>(1)
    let x: {ty}? = nil
    if start {{ x = {value} }}
    {body}
}}
fn main() {{
    for i in 0..40 {{ run(i % 2 == 0) }}
    print("end")
}}
""", shown


def check(fogu, folder, seed):
    source, shown = program(seed)
    path = os.path.join(folder, f"{seed}.fg")
    with open(path, "w") as f:
        f.write(source)
    try:
        p = subprocess.run([fogu, "run", path], capture_output=True, text=True, timeout=60)
    except subprocess.TimeoutExpired:
        return seed, "time", ""
    out, err = p.stdout.split(), (p.stderr.splitlines() or [""])[0]
    if p.returncode == 0 and out[-1:] == ["end"] and set(out[:-1]) <= {shown}:
        return seed, "right" if len(out) > 1 else "right, no read", ""
    if p.returncode == 1 and err.startswith("error: ") and "internal" not in err and not out:
        return seed, "refused" if "nil" in err else "refused, other reason", ""
    return seed, "BAD", f"exit {p.returncode}: {err or p.stdout[-80:]!r}"


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--fogu", default=os.path.join(ROOT, "bin", "fogu"))
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--count", type=int, default=200)
    a.add_argument("--jobs", type=int, default=4)
    a.add_argument("--show", action="store_true")
    a = a.parse_args()
    if a.show:
        print(program(a.seed)[0])
        return 0
    found = Counter()
    with tempfile.TemporaryDirectory() as folder, concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        for seed, what, why in pool.map(lambda s: check(os.path.abspath(a.fogu), folder, s), range(a.seed, a.seed + a.count)):
            found[what] += 1
            if what in ("BAD", "time"):
                print(f"{what} seed {seed} {why}", flush=True)
    print(f"flow: seeds {a.seed}-{a.seed + a.count - 1}:", ", ".join(f"{n} {k}" for k, n in sorted(found.items())))
    # a program that did not finish is not a wrong one: it has its own exit code
    return 1 if found["BAD"] else 2 if found["time"] or not found["right"] else 0


sys.exit(main())
