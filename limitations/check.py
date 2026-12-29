#!/usr/bin/env python3
"""Checks the cases of this folder, and skips what was already validated with the same bytes.

usage: check.py --fogu /path/to/fogu [--force] [--show] [area | area/case]...
       check.py --fogu /path/to/fogu --limits                  every case, and writes LIMITS.md with what each one gave
       check.py --judge confirmed|rejected|holds area/case     the conclusion was reviewed: it gets an identifier
       check.py --state                                        what was reviewed, and what changed since then
exit code: 0 every property holds (--state: every review is current), 1 not so, 2 a case could not be run

A case is a folder cases/<area>/<name> with case.json, limit.md and its programs. See README.md.
"""
import argparse, fcntl, hashlib, json, math, os, platform, shutil, signal, statistics, subprocess, sys, threading, time
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parent
LEDGER = ROOT / "validated.json"            # what ran, by the hash of what the result depends on
REVIEWS = ROOT / "investigated.json"        # what was concluded, by the hash of what the conclusion depends on
KEYS = {"title", "level", "runs", "properties", "repeat", "timeout", "about"}
LEVELS = {"blocker", "consolidation", "later"}


def sha(*parts):
    h = hashlib.sha256()
    for p in parts:
        p = p if isinstance(p, bytes) else str(p).encode()
        h.update(len(p).to_bytes(8, "big") + p)      # the lengths, so that two divisions of the same bytes differ
    return h.hexdigest()


def version(tool):
    return subprocess.run([tool, "--version"], capture_output=True, text=True).stdout


def bytes_of(folder, without=()):
    files = sorted(f for f in folder.rglob("*") if f.is_file() and f.name not in without and not f.name.startswith("."))
    return [x for f in files for x in (f.relative_to(folder).as_posix(), f.read_bytes())]


def investigation(folder):
    """The case, its text, and the files of Fogu that it is about."""
    about = json.loads((folder / "case.json").read_text()).get("about", [])
    return sha(*bytes_of(folder), *(x for p in sorted(about) for x in (p, (ROOT.parent / p).read_bytes() if (ROOT.parent / p).is_file() else b"none")))


def read(file):
    return json.loads(file.read_text()) if file.exists() else {}


def keep(file, name, value):
    with open(ROOT / ".lock", "w") as lock:          # several may check at the same time
        fcntl.flock(lock, fcntl.LOCK_EX)
        all_ = read(file)
        all_[name] = value(all_) if callable(value) else value
        part = file.with_suffix(".tmp")
        part.write_text(json.dumps(all_, indent=1, sort_keys=True) + "\n")
        part.replace(file)


def execute(command, cwd, env, limit):
    """The exit code (negative: a signal), what was written, the seconds of processor and the peak memory in bytes."""
    start = time.monotonic()
    p = subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                         shell=isinstance(command, str), start_new_session=True)
    kept = {}
    readers = [threading.Thread(target=lambda n=n, f=f: kept.__setitem__(n, f.read()), daemon=True) for n, f in (("out", p.stdout), ("err", p.stderr))]
    for r in readers:
        r.start()
    late = False
    while True:
        pid, status, used = os.wait4(p.pid, os.WNOHANG)
        if pid:
            break
        if time.monotonic() - start > limit and not late:
            late = True
            os.killpg(p.pid, signal.SIGKILL)         # the group that this program started
        time.sleep(0.002)
    p.returncode = os.waitstatus_to_exitcode(status)
    wall = time.monotonic() - start
    for r in readers:
        r.join(5)                                    # something it left running may still hold the pipe
    text = lambda n: kept.get(n, b"").decode("utf-8", "replace")
    return SimpleNamespace(code=p.returncode, out=text("out"), err=text("err"), timeout=late, cpu=used.ru_utime + used.ru_stime,
                           wall=wall, peak=used.ru_maxrss * (1 if sys.platform == "darwin" else 1024))


def build(source, exe, fogu, env):
    command = {".fg": [fogu, "build", source, "-O2", "-o", exe], ".rs": ["rustc", "--edition=2021", "-O", source, "-o", exe],
               ".c": ["cc", "-std=c11", "-O2", "-Wall", source, "-o", exe, "-lpthread", "-lm"]}[source.suffix]
    r = execute([str(c) for c in command], source.parent, env, 300)
    return r


def programs(folder, case, fogu, work):
    """The executables of the case, always at the same path, which is inside them."""
    built = {}
    for run in case["runs"].values():
        if "source" in run and run["source"] not in built:
            exe = work / f"{run['source']}.exe"
            built[run["source"]] = (exe, build(folder / run["source"], exe, fogu, os.environ | {"FOGU": str(fogu)}))
    return built


def needs_compiler(run):
    """Is the result that of the compiler, and not only that of an executable that it made?"""
    return run.get("compile") or "source" not in run or "FOGU" in run.get("shell", "")


def check(folder, case, fogu, built, work):
    names = {}
    for name, run in case["runs"].items():
        env = os.environ | {"FOGU": str(fogu), "CASE": str(folder), "WORK": str(work)} | run.get("env", {})
        command = run.get("shell")
        if "source" in run:
            exe, r = built[run["source"]]
            if run.get("compile"):                   # the result is that of the compiler
                names[name] = r
                continue
            if r.code != 0:
                raise ValueError(f"{run['source']} does not compile:\n{r.err}{r.out}")
            command = command or [str(exe), *run.get("args", [])]
            env["EXE"] = str(exe)
        all_ = [execute(command, work, env, case.get("timeout", 60)) for _ in range(case.get("repeat", 1))]
        last = all_[-1]
        last.steady = len({(r.code, r.out) for r in all_}) == 1
        last.cpu = statistics.median(r.cpu for r in all_)
        last.peak = max(r.peak for r in all_)
        names[name] = last
    safe = {"__builtins__": {}, "abs": abs, "all": all, "any": any, "float": float, "int": int, "len": len, "max": max, "min": min,
            "range": range, "set": set, "sorted": sorted, "sum": sum, "zip": zip, "log2": math.log2, "MB": 1 << 20}
    names = safe | names
    return [(p, bool(eval(p, names))) for p in case["properties"]], names


def judge(name, verdict):
    folder = ROOT / "cases" / name

    def value(all_):
        number = all_[name]["id"] if name in all_ else f"L{1 + max((int(v['id'][1:]) for v in all_.values()), default=0):03}"
        return {"id": number, "verdict": verdict, "date": time.strftime("%Y-%m-%d"), "hash": investigation(folder)}

    keep(REVIEWS, name, value)
    print(read(REVIEWS)[name]["id"], verdict, name)


def state():
    reviews, bad = read(REVIEWS), 0
    for file in sorted(ROOT.glob("cases/*/*/case.json")):
        name = file.parent.relative_to(ROOT / "cases").as_posix()
        r = reviews.pop(name, None)
        now = "NOT REVIEWED" if r is None else "CURRENT" if r["hash"] == investigation(file.parent) else "CHANGED SINCE"
        bad += now != "CURRENT"
        print(f"{r['id'] if r else '----'} {now:13} {r['verdict'] if r else '':9} {name}")
    for name, r in reviews.items():
        print(f"{r['id']} GONE          {r['verdict']:9} {name}")
    return 1 if bad else 0


def limits(now, compiler):
    """LIMITS.md: every case by what it gave now, and by what the review said."""
    reviews = read(REVIEWS)
    rows = {"open": [], "solved": [], "kept": [], "unknown": []}
    for name, holds in now.items():
        case = json.loads((ROOT / "cases" / name / "case.json").read_text())
        r = reviews.get(name, {})
        where = "unknown" if holds is None or not r else "open" if not holds else "solved" if r["verdict"] == "confirmed" else "kept"
        rows[where].append((sorted(LEVELS).index(case["level"]), f"| {r.get('id', '-')} | {case['level']} | [{name}](cases/{name}/limit.md) | {case['title']} |"))
    parts = [("open", "Open", "What is right is not so yet. `blocker` is what keeps a version from being published."),
             ("solved", "Solved", "They were true of 0.9.2, and the case shows that they are not any more."),
             ("kept", "Promises that hold", "Nothing was wrong: the case is there so that it stays so."),
             ("unknown", "Without a conclusion", "They were not reviewed, or could not be run here.")]
    out = f"# Limits\n\nWritten by `check.py --limits` on {time.strftime('%Y-%m-%d')}, {platform.system()} {platform.machine()}, with a compiler that says `{compiler}`; it is not edited by hand. Each title says what is **right**.\n"
    for key, title, about in parts:
        if rows[key]:
            out += f"\n## {title} ({len(rows[key])})\n\n{about}\n\n| | level | case | what is right |\n|---|---|---|---|\n" + "\n".join(row for _, row in sorted(rows[key])) + "\n"
    return out


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--fogu", type=Path)
    a.add_argument("--force", action="store_true", help="also what was validated")
    a.add_argument("--show", action="store_true", help="what each run gave")
    a.add_argument("--judge", choices=["confirmed", "rejected", "holds"])
    a.add_argument("--state", action="store_true")
    a.add_argument("--limits", action="store_true", help="writes LIMITS.md; with every case")
    a.add_argument("only", nargs="*")
    a = a.parse_args()
    if a.state:
        return state()
    if a.judge:
        for name in a.only:
            judge(name.strip("/"), a.judge)
        return 0
    if a.limits and a.only:
        sys.exit("--limits is about every case")
    now = {}                                         # does it hold? None if it could not be run
    fogu = a.fogu.resolve()
    compiler = sha(fogu.read_bytes())
    outside = sha(version("rustc"), version("cc"), platform.platform(), Path(__file__).read_bytes())
    count = dict(holds=0, skipped=0, fails=0, broken=0)
    for file in sorted(ROOT.glob("cases/*/*/case.json")):
        folder = file.parent
        name = folder.relative_to(ROOT / "cases").as_posix()
        if a.only and not any(name == o.strip("/") or name.startswith(o.strip("/") + "/") for o in a.only):
            continue
        files = sha(outside, *bytes_of(folder, ["limit.md"]))
        quick = sha("compiler", files, compiler)
        ledger = read(LEDGER)
        now[name] = True
        if quick in ledger and not a.force:
            count["skipped"] += 1
            print(f"SKIPPED {name}: validated on {ledger[quick]['date']}, the same compiler")
            continue
        work = ROOT / ".work" / name.replace("/", "-")
        try:
            case = json.loads(file.read_text())
            if set(case) - KEYS or case["level"] not in LEVELS:
                raise ValueError(f"case.json: unknown keys {set(case) - KEYS} or level {case.get('level')}")
            work.mkdir(parents=True)                 # an error if someone else is checking it
            try:
                built = programs(folder, case, fogu, work)
                # another compiler that makes the same executables has the same results
                alone = not any(needs_compiler(r) for r in case["runs"].values()) and all(r.code == 0 for _, r in built.values())
                exact = sha("executables", files, *(e.read_bytes() for e, _ in built.values())) if alone else None
                if exact in ledger and not a.force:
                    keep(LEDGER, quick, ledger[exact])
                    count["skipped"] += 1
                    print(f"SKIPPED {name}: validated on {ledger[exact]['date']}, another compiler makes the same executables")
                    continue
                results, names = check(folder, case, fogu, built, work)
            finally:
                shutil.rmtree(work, ignore_errors=True)
        except Exception as why:
            now[name] = None
            count["broken"] += 1
            print(f"BROKEN  {name}: {type(why).__name__}: {why}")
            continue
        bad = [p for p, holds in results if not holds]
        now[name] = not bad
        print(f"{'FAILS  ' if bad else 'HOLDS  '} {name} [{case['level']}]: {case['title']}")
        for p in bad:
            print(f"          not true: {p}")
        if a.show:
            for n in case["runs"]:
                r = names[n]
                print(f"          {n}: code {r.code} cpu {r.cpu:.3f} s peak {r.peak / (1 << 20):.1f} MB timeout {r.timeout}\n            out {r.out[:300]!r}\n            err {r.err[:300]!r}")
        count["fails" if bad else "holds"] += 1
        if not bad:                                  # what fails always runs again
            entry = {"case": name, "date": time.strftime("%Y-%m-%d"), "fogu": version(str(fogu)).strip()}
            for k in filter(None, (quick, exact)):
                keep(LEDGER, k, entry)
    if a.limits:
        (ROOT / "LIMITS.md").write_text(limits(now, version(str(fogu)).strip()))
    print(", ".join(f"{k} {v}" for k, v in count.items()))
    return 2 if count["broken"] else 1 if count["fails"] else 0


sys.exit(main())
