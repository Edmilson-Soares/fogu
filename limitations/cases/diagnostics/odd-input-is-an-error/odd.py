# Files that are cut, nested, long or binary. Each one has to end with the code 1, an error and less than 10 seconds.
import random, subprocess, sys
fogu, work = sys.argv[1:]
rng = random.Random(1)
whole = 'struct P { x: int = 1\n fn f(): int { return self.x } }\nfn g(l: list<int>): (int, error) {\n for i, x in l { if x > 1 { return i, nil } }\n return 0, error(`n ${l.len()}`)\n}\nfn main() { const p = new P() print(p.f(), g([1, 2])?, {a: [1, "b"]}) }\n'
odd = {f"cut {n}": whole[:n].encode() for n in range(1, len(whole) - 3, 9)}
for name, before, middle, after in (("parentheses", "(", "1", ")"), ("lists", "[", "1", "]"), ("maps", "{a: ", "1", "}"), ("ifs", "if true { 1 } else { ", "2", " }"),
                                    ("functions", "() => ", "1", ""), ("templates", "`${", "1", "}`"), ("not", "!", "true", ""), ("sum", "1 + ", "1", "")):
    odd[name] = f"fn main() {{ const v: any = {before * 50000}{middle}{after * 50000} print(v) }}".encode()
odd["type"] = b"fn f(x: " + b"list<" * 50000 + b"int" + b">" * 50000 + b") { }\nfn main() { }"
odd["binary"] = bytes(rng.randrange(256) for _ in range(100000))
odd["zeros"] = b"\0" * 1000000
odd["open"] = b"{" * 1000000
odd["word"] = b"a" * 5000000
odd["empty"] = b""
bad = 0
for name, text in odd.items():
    with open(f"{work}/odd.fg", "wb") as f:
        f.write(text)
    try:
        r = subprocess.run([fogu, "check", f"{work}/odd.fg"], capture_output=True, timeout=10)
        ok = r.returncode == 1 and r.stderr.strip() and b"internal" not in r.stderr and b"panicked" not in r.stderr
        why = f"{r.returncode} {r.stderr[:80]!r}"
    except subprocess.TimeoutExpired:
        ok, why = False, "more than 10 s"
    if not ok:
        bad += 1
        print(name, why)
if bad:
    sys.exit(1)
print("checked", len(odd))
