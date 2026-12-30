#!/usr/bin/env python3
"""Random programs with `weak`, against a model that counts references here.

Each program has a few variables with objects, links them with strong and weak references, drops them, and asks what
each weak one gives. The strong links only go from a newer object to an older one, so a count says exactly what is
alive. With --cycles they go anywhere, and then only what a variable reaches is certain: it has to be alive. In both,
nothing may be left at the end.
usage: scripts/weak.py [fogu] [--programs 60] [--seed 1] [--cycles]"""
import argparse, os, random, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

p = argparse.ArgumentParser()
p.add_argument("fogu", nargs="?", default=os.environ.get("FOGU", "target/release/fogu"))
p.add_argument("--programs", type=int, default=60)
p.add_argument("--seed", type=int, default=1)
p.add_argument("--cycles", action="store_true")
a = p.parse_args()
VARS = 5


def program(r):
    out, want = ["fn main() {", "    let list: any = []"], []
    var = [None] * VARS  # the object that each variable has
    strong, weak, made = {}, {}, 0  # object -> {key: object}
    for v in range(VARS):
        out.append(f"    let v{v}: any = nil")

    def alive():
        found, todo = set(), [o for o in var if o is not None]
        while todo:
            o = todo.pop()
            if o not in found:
                found.add(o)
                todo += strong[o].values()
        return found

    for _ in range(r.randint(20, 60)):
        v, w = r.randrange(VARS), r.randrange(VARS)
        kind = r.random()
        if kind < .25 or var[v] is None:
            shape = r.choice(["{ id: %d }", "{ id: %d, l: [1, \"a\"] }"])
            out.append(f"    v{v} = " + shape % made)
            var[v], strong[made], weak[made] = made, {}, {}
            made += 1
        elif kind < .4:
            out.append(f"    v{v} = nil")
            var[v] = None
        elif var[w] is None:
            continue
        elif kind < .6:
            k = f"s{r.randrange(3)}"
            if not a.cycles and var[v] <= var[w]:
                continue
            out.append(f"    v{v}.{k} = v{w}")
            strong[var[v]][k] = var[w]
        elif kind < .8:
            k = f"w{r.randrange(3)}"
            out.append(f"    v{v}.{k} = weak(v{w})")
            weak[var[v]][k] = var[w]
        elif kind < .87:
            out.append(f"    v{v} = v{w}")
            var[v] = var[w]
        elif weak[var[v]]:
            k = r.choice(sorted(weak[var[v]]))
            o = weak[var[v]][k]
            live = o in alive()
            if a.cycles and not live:
                # garbage that was not collected yet may still be given: only that it is the right one
                out.append(f"    {{ let g = v{v}.{k}.get()\n      print(g == nil || g.id == {o}) }}")
                want.append("true")
            else:
                out.append(f"    {{ let g = v{v}.{k}.get()\n      print(g == nil ? -1 : g.id) }}")
                want.append(str(o if live else -1))
    out.append("}")
    return "\n".join(out) + "\n", "".join(x + "\n" for x in want)


def one(n):
    text, want = program(random.Random(f"{a.seed}/{n}/{a.cycles}"))
    with tempfile.TemporaryDirectory() as d:
        f = os.path.join(d, "a.fg")
        open(f, "w").write(text)
        for how in (["jit", "-O0"], ["build", "run", "-O2"]):
            r = subprocess.run([a.fogu, *how, f], capture_output=True, text=True, cwd=d, env={**os.environ, "FOGU_MEMCHECK": "1"}, timeout=120)
            if r.returncode or r.stdout != want or "fogu: 0 strings live" not in r.stderr:
                return f"FAIL {n} {how}: exit {r.returncode}\n{text}\nexpected:\n{want}\ngot:\n{r.stdout}\n{r.stderr[:600]}"
    return None


with ThreadPoolExecutor(4) as pool:
    bad = [b for b in pool.map(one, range(a.programs)) if b]
if bad:
    print(bad[0])
print(f"weak: seed {a.seed}{' with cycles' if a.cycles else ''}: {a.programs} programs, failures={len(bad)}")
sys.exit(bool(bad))
