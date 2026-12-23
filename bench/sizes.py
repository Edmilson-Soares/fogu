#!/usr/bin/env python3
"""What is inside an executable: its sections, the symbols with more bytes (grouped by crate too) and the libraries of
the system that it needs. macOS and Linux (`nm`, and `size`, `otool` or `readelf`).

usage: bench/sizes.py program [program]...
"""
import collections, os, re, subprocess, sys

MAC = sys.platform == "darwin"


def out(*cmd):
    return subprocess.run(cmd, capture_output=True, text=True).stdout


def symbols(path):
    """(name, bytes) of the code: up to the next symbol."""
    lines = [l.split(None, 2) for l in out("nm", "-n", path).splitlines() if re.match(r"[0-9a-f]{8,} ", l)]
    at = [(int(a, 16), kind, name) for a, kind, name in lines]
    return [(name, after[0] - start) for (start, kind, name), after in zip(at, at[1:]) if kind in "tT"]


def group(name):
    legacy = re.match(r"_*ZN(\d+)(.*)", name)
    if legacy:
        rest = legacy[2]
        # `<T as Trait>::f` begins with a mangled type: what follows the first `_$LT$` says whose it is
        inner = re.search(r"_\$LT\$[^A-Za-z]*(?:RF)?([a-z_]+)\.\.", rest) if rest.startswith("_$LT$") else None
        return "rust: " + (inner[1] if inner else rest[:int(legacy[1])])
    v0 = re.search(r"C(?:s[0-9A-Za-z]*_)?(\d+)_?([a-z_]+)", name)
    if name.lstrip("_").startswith("R") and v0:
        return "rust: " + v0[2][:int(v0[1])]
    if re.match(r"_*fogu_", name):
        return "fogu: runtime and program"
    return "other"


for path in sys.argv[1:]:
    print(f"## {os.path.basename(path)}: {os.path.getsize(path)} bytes")
    if MAC:
        sections = re.findall(r"Section (\S+): (\d+)(?! \(zerofill)", out("size", "-m", path))
        needs = [l.split()[0] for l in out("otool", "-L", path).splitlines()[1:]]
    else:
        sections = re.findall(r"^(\.\S+)\s+(\d+)", out("size", "-A", path), re.M)
        needs = re.findall(r"NEEDED.*\[(.*)\]", out("readelf", "-d", path))
    print("sections:", ", ".join(f"{n} {b}" for n, b in sorted(sections, key=lambda x: -int(x[1]))[:8]))
    print("needs:", ", ".join(needs) or "nothing")
    found = symbols(path)
    if not found:
        print("no symbols\n")
        continue
    groups = collections.Counter()
    for name, size in found:
        groups[group(name)] += size
    print("code by origin:", ", ".join(f"{n} {b}" for n, b in groups.most_common(10)))
    for name, size in sorted(found, key=lambda x: -x[1])[:15]:
        print(f"{size:8}  {name[:110]}")
    print()
