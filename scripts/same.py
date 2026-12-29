#!/usr/bin/env python3
"""The same programs in memory (`fogu run`) and as executables (`fogu build`, -O0 and -O2): what they print, what they
write to stderr, how they exit and the files that they leave in an empty folder have to be the same.

The seal of `http.problem` is made with a key that is new in each run. In the two programs whose errors show it, only
its 64 digits are left out of the comparison, and what they have to be is checked apart (`seals`). In one more, the
number of the process that is in the name of its folder is left out.

A stack overflow in `main` itself is left out: the compiler reports its own, an executable ends with a signal.

usage: scripts/same.py [--fogu bin/fogu] [program.fg]...    (without any: tests/, examples/ and signals)
"""
import argparse, glob, os, re, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# what they print depends on the moment, the process or the port
VARY = {"tests/std/time.fg", "tests/std/process.fg", "tests/std/net.fg", "tests/std/http.fg", "tests/std/signal.fg", "tests/std/io.fg",
        "examples/http_api.fg",
        "tests/m3/err_missing_c.fg",  # there is no executable: the linker ends the build
        "tests/m4/err_stack_print.fg"}  # how deep it gets: the frames of -O0 and -O2 are not the same size
# their stderr has the seal of `http.problem`, as `fogu:http` writes it: \\u{1}http:<64 digits>\\u{1}
SEALED = {"tests/std/http_problem.fg", "tests/std/http_forge.fg"}
SEAL = re.compile(rb"(?<=\\u\{1\}http:)[0-9a-f]{64}(?=\\u\{1\})|(?<=\\u\{1\}HTTP:)[0-9A-F]{64}(?=\\u\{1\})")
# their stderr has the name of the folder that they make, with the number of the process
NAMED = {"tests/std/fs_find.fg": re.compile(rb"(?<=/fogu-find-)\d+(?=/)")}
MORE = {
    "exit": 'import * as process from "fogu:process"\nfn main() { print("a") process.exit(7) }',
    "stderr": 'import * as process from "fogu:process"\nfn main() { print("out") process.stderr.writeLine("err") print("more") }',
    "main_error": 'fn f(): (int, error) { return nil, error("no") }\nfn main() { print("a") print(f()?) }',
    "task_error": 'fn f(c: chan<int>, l: list<int>) { c <- l[3] }\nfn main() { const c = chan<int>(0) print("a") fg f(c, [1]) print(<-c) }',
    "files": 'import * as fs from "fogu:fs"\nfn main() { fs.mkdir("d")? fs.writeText("d/a.txt", "x")? fs.append("d/a.txt", "y")? '
             'fs.copy("d/a.txt", "b.txt")? fs.writeText("c.txt", "")? const _, e = fs.readText("none") print(e) const l = [1] print(l[4]) }',
    "kill": 'import * as process from "fogu:process"\nfn main() { print("a") const _, e = process.shell("kill -KILL " + str(process.pid)) print("b", e) }',
    "deep": 'fn f(n: int): int { const l = [n] return f(n + 1) + l[0] }\nfn t(c: chan<int>) { c <- f(0) }\n'
            'fn main() { print("a") const c = chan<int>(0) fg t(c) print(<-c) }',
}


def tree(folder):
    found = {}
    for base, _, files in os.walk(folder):
        for f in files:
            path = os.path.join(base, f)
            with open(path, "rb") as h:
                found[os.path.relpath(path, folder)] = h.read()
    return found


def run(cmd):
    with tempfile.TemporaryDirectory() as folder:
        try:
            p = subprocess.run(cmd, cwd=folder, stdin=subprocess.DEVNULL, capture_output=True, timeout=120)
        except subprocess.TimeoutExpired:
            return "time", b"", b"", {}
        return p.returncode, p.stdout, p.stderr, tree(folder)


def seals(text):
    """The text with each seal as its number, in the order in which they appear, and the seals: the same seal has the
    same number, so where one is repeated is still compared. A seal of another form stays, and is a difference."""
    found = []

    def number(m):
        seal = m[0].lower()
        if seal not in found:
            found.append(seal)
        return b"<seal %d>" % found.index(seal)

    return SEAL.sub(number, text), set(found)


def differences(name, first, other):
    """What is not the same in two runs: (what, one, the other)."""
    first, other = list(first), list(other)
    if name in SEALED:
        (first[2], a), (other[2], b) = seals(first[2]), seals(other[2])
        if not a or not b:
            yield "no seal in stderr", a, b
        if a & b:
            yield "a seal of one run is in another: the key is not new", a, b
    if name in NAMED:
        first[2], other[2] = (NAMED[name].sub(b"<pid>", text) for text in (first[2], other[2]))
    for what, x, y in zip(("exit", "stdout", "stderr", "files"), first, other):
        if x != y:
            yield what, x, y


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--fogu", default=os.path.join(ROOT, "bin", "fogu"))
    a.add_argument("programs", nargs="*")
    a = a.parse_args()
    fogu = os.path.abspath(a.fogu)
    work = tempfile.mkdtemp()
    programs = [(p, os.path.abspath(p)) for p in a.programs]
    if not programs:
        for pattern in ("tests/m*/*.fg", "tests/m5/*/main.fg", "tests/any/*.fg", "tests/std/*.fg", "examples/*.fg"):
            programs += [(os.path.relpath(p, ROOT), p) for p in sorted(glob.glob(os.path.join(ROOT, pattern)))]
        programs = [p for p in programs if "cerr_" not in p[0] and p[0] not in VARY]
        for name, source in MORE.items():
            path = os.path.join(work, name + ".fg")
            with open(path, "w") as f:
                f.write(source)
            programs.append((name, path))
    failed = ran = 0
    for name, path in programs:
        if subprocess.run([fogu, "check", path], capture_output=True).returncode != 0:
            continue  # a test of an error of the compiler
        ran += 1
        first = run([fogu, "run", path])
        for level in ("-O0", "-O2"):
            exe = os.path.join(work, "program")
            b = subprocess.run([fogu, "build", level, path, "-o", exe], capture_output=True, text=True)
            other = run([exe]) if b.returncode == 0 else ("build", b"", b.stderr.encode(), {})
            for what, x, y in differences(name, first, other):
                failed += 1
                print(f"DIFFERENT {name} {level}: {what}\n  run:   {str(x)[:300]}\n  build: {str(y)[:300]}", flush=True)
    print(f"same: {ran} programs, differences={failed}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
