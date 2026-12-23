#!/usr/bin/env python3
"""Random programs about ownership: text, lists, maps, structs, optionals, closures, errors, channels and tasks.

Each program is made from its seed. The generator does not know the rules of ownership, so the checker refuses
some programs; the ones that it accepts have to run the same in every configuration, leave nothing allocated,
and, with --guard (macOS: Guard Malloc, Linux: valgrind), never touch freed memory.

usage: scripts/fuzz.py [--seed 1] [--count 100] [--guard] [--show] [--keep folder] [--fogu bin/fogu]
Exits with 1 if a program fails; repeat it with its seed and --count 1.
"""
import argparse, os, random, shutil, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PRELUDE = '''struct P {
    n: String = ""
    l: list<String> = []
    o: String? = nil
    next: P? = nil
    f: (fn(int): String)? = nil
    size(): int { return len(self.n) + len(self.l) }
    rename(s: str) { self.n = self.n + s }
}
let gs: String = "g" + "0"
let gl: list<String> = []
let gi = 0
fn touch(): int { gs = "g" + str(gi)  gi += 1  gl.push(gs + "t")  return gi }
fn shrink(): int { if len(gl) > 0 { gl.pop() }  gs = "s" + str(gi)  return len(gl) }
fn make(i: int): P { let p = new P()  p.n = "p" + str(i)  p.l.push("e" + str(i))  return p }
fn maybe(i: int): P? { if i % 2 == 0 { return nil }  return make(i) }
fn word(i: int): String? { if i % 3 == 0 { return nil }  return "w" + str(i) }
fn risky(i: int): (String, error) { if i % 4 == 0 { return nil, error("bad" + str(i)) }  return "r" + str(i), nil }
fn eat(p: P): int { return p.size() }
fn swallow(s: String): int { return len(s) }
fn view(s: str): int { return len(s) }
fn swap(s: &mut String) { *s = "m" + str(len(*s)) }
fn grow(l: &mut list<String>) { l.push("g" + str(len(l))) }
fn hold(p: P): fn(int): String { return fn(i: int): String { return p.n + str(i + len(p.l)) } }
fn feed(c: chan<String>, s: String, n: int) { for i in 0..n { c <- s + str(i) }  close(c) }
'''


class Gen:
    def __init__(self, seed):
        self.r = random.Random(seed)
        self.n = 0
        self.lines = []

    def new(self, scope, ty):
        self.n += 1
        name = f"v{self.n}"
        scope.append((name, ty))
        return name

    def var(self, scope, ty):
        names = [n for n, t in scope if t == ty]
        return self.r.choice(names) if names else None

    def int(self, s, d=0):
        c = self.r.randrange(13)
        v = self.var(s, "str")
        l = self.var(s, "list")
        p = self.var(s, "P")
        i = self.var(s, "int")
        if c < 3 and i: return i
        if c == 3 and v: return f"len({v})"
        if c == 4 and l: return f"len({l})"
        if c == 5 and p: return f"{p}.size()"
        if c == 6: return "touch()"
        if c == 7: return "shrink()"
        if c == 8 and d < 2: return f"view({self.text(s, d + 1)})"
        if c == 9 and p: return f"eat({p})" if self.r.random() < .1 else f"eat({p}.clone())"
        if c == 10 and d < 2: return f"swallow({self.owned(s, d + 1)})"
        return str(self.r.randrange(9))

    def text(self, s, d=0):
        """Text that may belong to someone."""
        c = self.r.randrange(12)
        v, l, p = self.var(s, "str"), self.var(s, "list"), self.var(s, "P")
        w, o, m = self.var(s, "view"), self.var(s, "opt"), self.var(s, "map")
        if c < 3 and v: return v
        if c == 3 and w: return w
        if c == 4 and l: return f"{l}[{self.r.choice(['0', '-1', self.int(s, 2)])}]"
        if c == 5 and p: return self.r.choice([f"{p}.n", f"{p}.l[0]"])
        if c == 6 and o: return self.r.choice([o, f'({o} ?? "none")'])
        if c == 7 and m: return f'{m}["k"]'
        if c == 8: return "gs"
        if c == 9 and d < 2: return f"({self.int(s, 2)} > 3 ? {self.text(s, d + 1)} : {self.text(s, d + 1)})"
        return self.owned(s, d)

    def place(self, s):
        """What a view can look into; sometimes a temporary, which has to be refused."""
        v, l, p, o = self.var(s, "str"), self.var(s, "list"), self.var(s, "P"), self.var(s, "view")
        some = [x for x in (v, l and f"{l}[0]", p and f"{p}.n", p and f"{p}.l[0]", o, v and f'(gi > 3 ? {v} : "lit")', '"lit"') if x]
        return self.r.choice(some) if self.r.random() < .97 else self.text(s)

    def owned(self, s, d=0):
        c = self.r.randrange(9)
        v, l, f = self.var(s, "str"), self.var(s, "list"), self.var(s, "fn")
        if c < 2 and v: return v if self.r.random() < .2 else f"String({v})"
        if c == 2 and l: return f"{l}.pop()"
        if c == 3 and f: return f"{f}({self.int(s, 2)})"
        if c == 4 and d < 2: return f"({self.text(s, d + 1)} + {self.text(s, d + 1)})"
        if c == 5 and d < 2: return f"String({self.text(s, d + 1)})"
        if c == 6 and l: return f'{l}.join("-")'
        if c == 7 and d < 2: return f"{self.text(s, d + 1)}.upper()"
        return f'("t" + str({self.int(s, 2)}))'

    def struct(self, s):
        p = self.var(s, "P")
        c = self.r.randrange(5)
        if c == 0 and p: return p if self.r.random() < .3 else f"{p}.clone()"
        if c == 1 and p: return f"{p}.clone()"
        q = self.var(s, "opt_p")
        if c == 2 and q: return f"({q} ?? make({self.int(s, 2)}))"
        return f"make({self.int(s)})"

    def list(self, s):
        l, p = self.var(s, "list"), self.var(s, "P")
        c = self.r.randrange(6)
        if c == 0 and l: return l if self.r.random() < .3 else f"{l}.clone()"
        if c == 1 and l: return f'{l}.map((x) => x + "!")'
        if c == 2 and l: return f"{l}.filter((x) => len(x) > 2)"
        if c == 3 and p: return f"{p}.l.clone()"
        if c == 4: return f'{self.text(s)}.split("1")'
        return "[" + ", ".join(self.owned(s, 1) for _ in range(self.r.randrange(1, 4))) + "]"

    def block(self, scope, depth, loop, fallible):
        mine = list(scope)
        out = []
        for _ in range(self.r.randrange(2, 6)):
            out += self.stmt(mine, depth, loop, fallible)
        return ["    " + x for x in out]

    def stmt(self, s, depth, loop, fallible):
        r = self.r
        c = r.randrange(30)
        show = lambda n: [f"print({n})"] if r.random() < .4 else []
        if c == 0: e = self.int(s); n = self.new(s, "int"); return [f"let {n}: int = {e}"]
        if c in (1, 2): e = self.owned(s); n = self.new(s, "str"); return [f"let {n}: String = {e}"] + show(n)
        if c in (3, 4): e = self.place(s); n = self.new(s, "view"); return [f"let {n}: str = {e}"]
        if c == 5: e = self.list(s); n = self.new(s, "list"); return [f"let {n}: list<String> = {e}"] + show(n)
        if c == 6: e = self.struct(s); n = self.new(s, "P"); return [f"let {n}: P = {e}"]
        if c == 7: e = r.choice(["nil", self.owned(s), f"word({self.int(s)})"]); n = self.new(s, "opt"); return [f"let {n}: String? = {e}"]
        if c == 8: e = f"maybe({self.int(s)})"; n = self.new(s, "opt_p"); return [f"let {n}: P? = {e}"]
        if c == 9: e = self.owned(s); n = self.new(s, "map"); return [f'let {n}: map<str, String> = {{k: {e}, "j": {self.owned(s)}}}'] + show(n)
        if c == 10: e = f"hold({self.struct(s)})"; n = self.new(s, "fn"); return [f"const {n} = {e}"]
        if c == 11:
            v = self.var(s, "str")
            if v: return [f"{v} = {self.owned(s)}"]
        if c == 12:
            v = self.var(s, "opt")
            if v: return [f"{v} = {r.choice(['nil', self.owned(s)])}"]
        if c == 13:
            v = self.var(s, "list")
            if v: return [r.choice([f"{v}[0] = {self.owned(s)}", f"{v}.push({self.owned(s)})", f"grow(&mut {v})", f"{v} = {self.list(s)}"])]
        if c == 14:
            v = self.var(s, "P")
            if v: return [r.choice([f"{v}.n = {self.owned(s)}", f"{v}.o = {r.choice(['nil', self.owned(s)])}", f"{v}.l.push({self.owned(s)})",
                                    f"{v}.next = {self.struct(s)}", f"{v}.next = nil", f"{v}.rename({self.text(s)})", f"{v}.f = hold({self.struct(s)})", f"{v} = {self.struct(s)}"])]
        if c == 15:
            v = self.var(s, "map")
            if v: return [r.choice([f'{v}["k"] = {self.owned(s)}', f'{v}.remove("j")', f'{v}[{self.text(s)}] = {self.owned(s)}'])]
        if c == 16:
            v = self.var(s, "str")
            if v: return [f"swap(&mut {v})"]
        if c in (17, 18) and depth < 3:
            out = [f"if {self.int(s)} > {r.randrange(6)} {{"] + self.block(s, depth + 1, loop, fallible)
            if r.random() < .5: out += ["} else {"] + self.block(s, depth + 1, loop, fallible)
            return out + ["}"]
        if c == 19 and depth < 3:
            v = self.var(s, r.choice(["opt", "opt_p"]))
            if v:
                t = dict(s)[v]
                inner = s + [(v, "str" if t == "opt" else "P")]
                return [f"if {v} != nil {{"] + self.block([x for x in inner if x != (v, t)], depth + 1, loop, fallible) + ["}"]
        if c == 20 and depth < 3:
            i = self.new([], "int")
            return [f"for {i} in 0..{r.randrange(1, 4)} {{"] + self.block(s + [(i, "int")], depth + 1, True, fallible) + ["}"]
        if c == 21 and depth < 3:
            l = self.var(s, "list") or "gl"
            x = self.new([], "view")
            return [f"for {x} in {l} {{", "    if gi > 60 { break }"] + self.block(s + [(x, "view")], depth + 1, True, fallible) + ["}"]
        if c == 22 and loop: return [f"if {self.int(s)} > {r.randrange(7)} {{ {r.choice(['break', 'continue'])} }}"]
        if c == 23:
            return [f"if {self.int(s)} > {r.randrange(4, 8)} {{ return {self.int(s)}{', nil' if fallible else ''} }}"]
        if c == 24:
            if fallible:
                e = f"risky({self.int(s)})?"
                e = r.choice([e, f"{self.text(s)} + {e}"])
                n = self.new(s, "str")
                return [f"let {n}: String = {e}"]
            n = self.new([], "str"); e = self.new([], "err")
            return [f"const {n}, {e} = risky({self.int(s)})", f"if {e} {{ print({e}.message) }} else {{ print({n}) }}"]
        if c == 25:
            n = self.new([], "chan"); x = self.new(s, "opt")
            body = [f"const {n} = chan<String>({r.randrange(3)})", f"fg feed({n}, {self.owned(s)}, {r.randrange(4)})", f"let {x}: String? = <-{n}"]
            if r.random() < .5: body += [f"select {{ case m = <-{n}: {{ print(m) }}  case {n} <- {self.owned(s)}: {{ print(1) }}  default: {{ print(0) }} }}"] if r.random() < .3 else [f"for m in {n} {{ print(m) }}"]
            return body
        if c == 26:
            p = self.var(s, "P")
            if p:
                n = self.new([], "ref")
                return [f"const {n} = &{p}", self.stmt_text(s), f"print({n}.n, {n}.size())"]
        return [self.stmt_text(s)]

    def stmt_text(self, s):
        return f"print({', '.join(self.r.choice([self.text, self.int])(s) for _ in range(self.r.randrange(1, 3)))})"

    def program(self):
        out = [PRELUDE]
        for k in range(3):
            fallible = k == 1
            scope = [("a", "str"), ("b", "P"), ("c", "list")]
            body = self.block(scope, 0, False, fallible)
            out.append(f"fn f{k}(a: String, b: P, c: list<String>): {'(int, error)' if fallible else 'int'} {{\n" + "\n".join(body)
                       + f"\n    return {'0, nil' if fallible else '0'}\n}}")
        out.append("fn main() {")
        for i in range(3):
            args = f'"x" + str({i}), make({i}), ["q" + str({i}), "z"]'
            out.append(f"    print(f0({args}))\n    const r{i}, e{i} = f1({args})\n    print(r{i}, e{i})\n    print(f2({args}))")
        out.append("    while len(gl) > 0 { gl.pop() }\n}")
        return "\n".join(out) + "\n"


def run(cmd, env=None):
    try:
        p = subprocess.run(cmd, env={**os.environ, **(env or {})}, stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
        return p.returncode, p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace")
    except subprocess.TimeoutExpired:
        return "time", "", ""


def check(fogu, folder, source, guard):
    """`None` if the checker refuses it, or the list of what is wrong."""
    path = os.path.join(folder, "p.fg")
    with open(path, "w") as f:
        f.write(source)
    code, _, err = run([fogu, "check", path])
    if code == 1 and "panicked" not in err:
        return None, err
    if code != 0:
        return [f"check: exit {code} {err[:300]}"], ""
    wrong, results = [], []
    memory = {"FOGU_MEMCHECK": "1"}
    for flags in (["-O0"], ["-O0", "--no-opt"], ["-O2", "--gvn", "--sccp"]):
        results.append(("jit " + " ".join(flags), run([fogu, "run", *flags, path], memory)))
    for flags in (["-O0", "--no-opt"], ["-O3"]):
        exe = os.path.join(folder, "p" + flags[0])
        code, _, err = run([fogu, "build", *flags, path, "-o", exe])
        if code != 0:
            wrong.append(f"build {flags}: exit {code} {err[:300]}")
            continue
        results.append(("native " + " ".join(flags), run([exe], memory)))
    if guard and results[-1][0].startswith("native"):
        exe = os.path.join(folder, "p-O0")
        if sys.platform == "darwin":
            guarded = run([exe], {"DYLD_INSERT_LIBRARIES": "/usr/lib/libgmalloc.dylib"})
        else:
            guarded = run(["valgrind", "-q", "--error-exitcode=97", exe])
        if guarded[:2] != results[0][1][:2]:
            wrong.append(f"guarded memory: exit {guarded[0]}, without it {results[0][1][0]}")
    first = results[0][1]
    for name, result in results:
        if result != first:
            wrong.append(f"{name}: exit {result[0]}, not like {results[0][0]}: exit {first[0]}\n{result[2][:300]}")
    if first[0] == 0 and not first[2].endswith("fogu: 0 strings live\n"):
        wrong.append("leak: " + first[2].strip())
    if first[0] not in (0, 1):
        wrong.append(f"exit {first[0]} {first[2][:300]}")
    return wrong, first[2] if first[0] == 1 else ""


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--count", type=int, default=100)
    a.add_argument("--guard", action="store_true")
    a.add_argument("--show", action="store_true", help="print the programs")
    a.add_argument("--keep", help="where to leave the programs that fail")
    a.add_argument("--fogu", default=os.path.join(ROOT, "bin", "fogu"))
    a = a.parse_args()
    refused = stopped = failed = 0
    why = {}
    for seed in range(a.seed, a.seed + a.count):
        source = Gen(seed).program()
        if a.show:
            print(source)
        folder = tempfile.mkdtemp()
        wrong, message = check(a.fogu, folder, source, a.guard)
        shutil.rmtree(folder)
        if wrong is None:
            refused += 1
            key = message.splitlines()[0].split("'")[0] if message else "?"
            why[key] = why.get(key, 0) + 1
        elif wrong:
            failed += 1
            print(f"FAIL seed {seed}\n  " + "\n  ".join(wrong), flush=True)
            if a.keep:
                os.makedirs(a.keep, exist_ok=True)
                with open(os.path.join(a.keep, f"seed_{seed}.fg"), "w") as f:
                    f.write(source)
        elif message:
            stopped += 1
    ran = a.count - refused
    print(f"fuzz: seeds {a.seed} to {a.seed + a.count - 1}: {ran} ran ({stopped} ended with an error of the program), {refused} refused, failures={failed}")
    if a.show:
        print(sorted(why.items(), key=lambda x: -x[1]))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
