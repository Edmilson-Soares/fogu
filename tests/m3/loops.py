#!/usr/bin/env python3
"""Loops made at random: with `-O2`, whose checks may be made before the loop (`src/ir/once.rs`), a program prints the
same, and ends with the same error at the same line, as with `-O0`, where each check is made where it is written.

usage: python3 tests/m3/loops.py --fogu bin/fogu [--count 300] [--seed 1]"""
import argparse, os, random, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor


class Program:
    def __init__(self, seed):
        self.r = random.Random(seed)
        self.names = 0
        self.lines = []

    def name(self, start):
        self.names += 1
        return f"{start}{self.names}"

    def index(self, counters, depth=2):
        """An index, or any other number: most are inside the lists, and some are not."""
        r = self.r
        kind = r.random()
        if depth == 0 or kind < 0.45:
            return r.choice(counters) if counters and r.random() < 0.85 else r.choice(["0", "1", "2", "n - 1", "m", "-1", "w"])
        a, b = self.index(counters, depth - 1), self.index(counters, depth - 1)
        if kind < 0.62:
            return f"({a} + {r.choice(['1', '2', b])})"
        if kind < 0.75:
            return f"({a} - {r.choice(['1', b])})"
        if kind < 0.85:
            return f"({a} * {r.choice(['2', 'w', b])})"
        if kind < 0.93:
            return f"({a} % {r.choice(['3', '7', 'n'])})"
        return f"({a} / 2)"

    def value(self, counters):
        r = self.r
        return r.choice([
            lambda: f"a[{self.index(counters)}]",
            lambda: f"b[{self.index(counters)}]",
            lambda: f"g[{self.index(counters, 1)}][{self.index(counters, 1)}]",
            lambda: f"at(a, {self.index(counters, 1)})",
            lambda: f"mix({self.index(counters, 1)}, {self.index(counters, 1)})",
            lambda: f"int(p[{self.index(counters, 1)}].x)",
            lambda: f"t[{self.index(counters, 1)}]",
            lambda: f"z[{self.index(counters, 1)}]",
            lambda: self.index(counters),
        ])()

    def body(self, counters, deep, pad):
        r, out = self.r, []
        for _ in range(r.randint(1, 3)):
            kind = r.random()
            if kind < 0.3:
                out.append(f"sum = (sum * 3 + {self.value(counters)}) % 1000003")
            elif kind < 0.45:
                out.append(f"a[{self.index(counters)}] = {self.value(counters)} % 1000")
            elif kind < 0.55:
                out.append(f"g[{self.index(counters, 1)}][{self.index(counters, 1)}] = {self.index(counters)} % 1000")
            elif kind < 0.62:
                out.append(f"p[{self.index(counters, 1)}].x += float({self.index(counters, 1)} % 100)")
            elif kind < 0.7:
                out.append(f"if {self.index(counters)} < {self.index(counters)} {{ sum += {self.value(counters)} % 1000 }}")
            elif kind < 0.74:
                out.append(f"if {self.index(counters)} == {self.index(counters)} {{ {r.choice(['break', 'continue'])} }}")
            elif kind < 0.78:
                out.append(f"z[{self.index(counters)}] = {self.index(counters, 1)} % {r.choice(['200', '256', '300'])}" if r.random() < 0.6 else r.choice(["b.push(sum)", "last = sum", "print(sum)", "g[0].push(1)"]))
            elif deep:
                out.extend(self.loop(counters, deep - 1, ""))
            else:
                out.append(f"last = {self.value(counters)}")
        return [pad + line for line in out]

    def loop(self, counters, deep, pad):
        r, i = self.r, self.name("i")
        start = r.choice(["0", "0", "0", "1", "m"] + [f"{c} + 1" for c in counters])
        end = r.choice(["n", "n", "n", "7", "a.len()", "g.len()", "b.len()", "n - 1", "n + 1", "m", "w", "h"])
        inside = self.body(counters + [i], deep, "    ")
        if r.random() < 0.75:
            return [pad + f"for {i} in {start}..{end} {{", *(pad + line for line in inside), pad + "}"]
        # a `continue` would skip the step
        inside = [line.replace("continue", "break") for line in inside]
        step = r.choice(["1", "1", "2", "m", "w", *counters])
        kind = r.random()
        if kind < 0.25:
            # down
            until = r.choice([f"> {start}", f">= {start}", "!= 0", "> 0", ">= 0"])
            return [pad + line for line in (f"let {i} = {end}", f"while {i} {until} {{", *inside, f"    {i} -= {r.choice(['1', '1', step])}", "}")]
        if kind < 0.4:
            # from both ends
            j = self.name("j")
            inside = [line.replace("continue", "break") for line in self.body(counters + [i, j], deep, "    ")]
            steps = [f"    {i} += {r.choice(['1', step])}", f"    {j} -= 1"]
            r.shuffle(steps)
            head = [f"let {i} = {start}", f"let {j} = {end}", f"while {r.choice([f'{i} < {j}', f'{j} > {i}', f'{i} <= {j}', f'{i} != {j}'])} {{"]
            return [pad + line for line in (*head, *inside, *steps, "}")]
        less = r.choice(["<", "<", "<="])
        after = [f"last = {i}"] if r.random() < 0.5 else []
        return [pad + line for line in (f"let {i} = {start}", f"while {i} {less} {end} {{", *inside, f"    {i} += {step}", "}", *after)]

    def text(self):
        r = self.r
        n = r.choice([0, 1, 5, 12, 40])
        loops = [line for _ in range(r.randint(1, 3)) for line in self.loop([], r.randint(0, 2), "    ")]
        huge = r.choice(["3", "n", "1073741824", "4611686018427387904", "-5"])
        return "\n".join([
            "struct P {", "    x: float", "}",
            "fn at(l: &list<int>, i: int): int { return l[i] }",
            "fn mix(i: int, j: int): int { return (i + j) * (i + j + 1) / 2 + i }",
            "fn run(a: &mut list<int>, b: &mut list<int>, g: &mut list<list<int>>, p: &mut list<P>, t: &bytes, z: &mut bytes, n: int, m: int, w: int, h: int): int {",
            "    let sum = 1", "    let last = 0", *loops, "    return sum * 7 + last % 1000", "}",
            "fn main() {", f"    const n = {n}",
            "    let a: list<int> = []", "    let b: list<int> = []", "    let g: list<list<int>> = []", "    let p: list<P> = []",
            "    for i in 0..n {", "        a.push(i * 3)", f"        b.push(i {r.choice(['+ 1', '% 4', '* i'])})", "        p.push({ x: float(i) })",
            f"        g.push([i, i + 1{', 7' * r.choice([0, 3, 40])}])", "    }",
            f"    const t = bytes(\"{'abcdefg' * r.choice([0, 1, 6])}\")",
            f"    let z = bytes({r.choice(['n', 'n * n', '3'])})",
            f"    print(run(&mut a, &mut b, &mut g, &mut p, &t, &mut z, n, {r.choice([0, 1, 3, -2])}, {r.choice(['n', '2', '-1'])}, {huge}))",
            "    let all = 0", "    for x in a { all = (all * 31 + x) % 1000003 }", "    for x in b { all = (all * 31 + x) % 1000003 }",
            "    for l in g { for x in l { all = (all * 31 + x) % 1000003 } }", "    for x in p { all += int(x.x) }", "    for x in z { all = (all * 31 + x) % 1000003 }", "    print(all)", "}", ""])


def run(fogu, path, opt):
    try:
        p = subprocess.run([fogu, "run", opt, path], capture_output=True, text=True, timeout=3)
        return p.returncode, p.stdout[-20000:], p.stderr
    except subprocess.TimeoutExpired:
        return None


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--fogu", required=True)
    a.add_argument("--count", type=int, default=300)
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--jobs", type=int, default=os.cpu_count() or 4)
    a = a.parse_args()
    fogu = os.path.abspath(a.fogu)
    kinds = {"ends well": 0, "same error": 0, "does not compile": 0, "too long": 0}

    with tempfile.TemporaryDirectory() as folder:
        def one(seed):
            path = os.path.join(folder, f"p{seed}.fg")
            with open(path, "w") as f:
                f.write(Program(seed).text())
            return seed, path, run(fogu, path, "-O0"), run(fogu, path, "-O2")

        with ThreadPoolExecutor(a.jobs) as pool:
            for seed, path, plain, fast in pool.map(one, range(a.seed, a.seed + a.count)):
                if plain is None or fast is None:
                    kinds["too long"] += 1
                elif plain != fast:
                    print(open(path).read())
                    sys.exit(f"seed {seed}: -O0 gives\n{plain}\nand -O2 gives\n{fast}")
                elif plain[0] == 0:
                    kinds["ends well"] += 1
                else:
                    kinds["same error" if "\n  at " in plain[2] else "does not compile"] += 1
    print(", ".join(f"{kind}: {n}" for kind, n in kinds.items()))
    if kinds["does not compile"] + kinds["too long"] > a.count / 2:
        sys.exit("too few programs run: this shows nothing")


if __name__ == "__main__":
    main()
