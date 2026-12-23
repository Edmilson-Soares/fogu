#!/usr/bin/env python3
"""Integer arithmetic at the edges of each type, done in three ways: by the compiler (constants), with constants that have
a name, and by the program with values that the compiler does not see. All have to give what Python gives, or the error.

usage: scripts/arith.py [--fogu bin/fogu] [--seed 1] [--count 60]
"""
import argparse, os, random, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BITS = {"int": (True, 64), "i8": (True, 8), "i16": (True, 16), "i32": (True, 32), "u8": (False, 8), "u16": (False, 16), "u32": (False, 32), "u64": (False, 64)}
COMPARE = {"<": int.__lt__, "<=": int.__le__, ">": int.__gt__, ">=": int.__ge__, "==": int.__eq__, "!=": int.__ne__}


def edges(ty):
    signed, bits = BITS[ty]
    return (-(1 << bits - 1), (1 << bits - 1) - 1) if signed else (0, (1 << bits) - 1)


def expected(op, a, b, low, high):
    if op in COMPARE:
        return str(COMPARE[op](a, b)).lower()
    if op in "/%" and b == 0:
        return "error: division by zero"
    # the division goes towards zero, and the rest has the sign of the first one
    quotient = abs(a) // abs(b) * (1 if (a < 0) == (b < 0) else -1) if b else 0
    r = {"+": a + b, "-": a - b, "*": a * b, "/": quotient, "%": a - quotient * b}[op]
    return str(r) if low <= r <= high else "error: integer overflow"


def literal(ty, v):
    """None for what cannot be written as one number."""
    if ty == "int":
        return str(v) if v > -(1 << 63) else None
    return f"{ty}({v})" if 0 <= v < 1 << 63 else None


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--fogu", default=os.path.join(ROOT, "bin", "fogu"))
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=60)
    a = p.parse_args()
    r, checked, bad = random.Random(a.seed), 0, 0
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, "program.fg")
        while checked < a.count:
            ty = r.choice(list(BITS))
            low, high = edges(ty)
            values = [low, low + 1, high - 1, high, 0, 1, 2, 3, 7, r.randint(low, high)] + ([-1, -2, -7] if low else [])
            x, y, op = r.choice(values), r.choice(values), r.choice(["+", "-", "*", "/", "%", *COMPARE])
            lx, ly = literal(ty, x), literal(ty, y)
            if lx is None or ly is None:
                continue
            checked += 1
            want = expected(op, x, y, low, high)
            for body in (f"print({lx} {op} {ly})", f"const x = {lx}\n    const y = {ly}\n    print(x {op} y)",
                         f"const l = [{lx}, {ly}]\n    print(at(&l, 0) {op} at(&l, 1))"):
                with open(path, "w") as f:
                    f.write(f"fn at(l: &list<{ty}>, i: int): {ty} {{ return l[i] }}\nfn main() {{\n    {body}\n}}\n")
                for level in ("-O0", "-O2"):
                    o = subprocess.run([a.fogu, "run", level, path], capture_output=True, text=True, timeout=120)
                    got = ((o.stdout + o.stderr).strip().splitlines() or [f"exit {o.returncode}"])[0]
                    if got != want:
                        bad += 1
                        print(f"BAD {x} {op} {y} ({ty}) {level}: {got!r}, not {want!r}\n    {body}", flush=True)
    print(f"arith: seed {a.seed}: {checked} operations, bad={bad}")
    return 1 if bad else 0


sys.exit(main())
