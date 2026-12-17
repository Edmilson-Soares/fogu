"""Write THIRD_PARTY_LICENSES: the notices of the crates that are linked into the compiler and into the programs
(prebuilt/std.pack), with the licence files that each crate has, as cargo has them in its registry. No network:
the crates have to be there already (`cargo fetch --locked` puts them there).

usage: python3 scripts/licenses.py           rewrites the file
       python3 scripts/licenses.py --check   fails if the file is not what it would write
"""
import json, os, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD_PARTY_LICENSES"
# the compiler (which has fogu-std inside, for `fogu run`) and the library of the programs
ROOTS = ("fogu", "fogu-std")
NOTICE = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT|UNLICENSE)([-._].*)?$", re.I)
SKIP = {"tests", "test", "examples", "benches", "fuzz", "target", ".git"}

HEAD = """Third-party software in Fogu
============================

The compiler (`fogu`) and the executables that it makes carry code of the components below. The compiler has
all of them; an executable made by `fogu build` has those of fogu-std that it uses. An executable that uses TLS
(fogu:tls, or https in fogu:http) carries rustls, rustls-webpki, ring, untrusted, subtle and the others of the
cryptography. Whoever distributes the compiler or such an executable has to give these notices with it.

Not listed below, as they are not crates:
- LLVM, linked into the compiler: Apache-2.0 WITH LLVM-exception, https://llvm.org/LICENSE.txt
- The standard library of Rust, in the compiler and in the executables: MIT OR Apache-2.0,
  https://github.com/rust-lang/rust/blob/master/COPYRIGHT

This file is made by scripts/licenses.py from Cargo.lock: do not change it by hand.
"""


# those of scripts/std.sh, and so those of the compiler
TARGETS = """x86_64-unknown-linux-musl aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf arm-unknown-linux-musleabihf
x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-apple-darwin aarch64-apple-darwin x86_64-pc-windows-gnu
x86_64-pc-windows-msvc""".split()


def metadata():
    platforms = [a for t in TARGETS for a in ("--filter-platform", t)]
    out = subprocess.run(["cargo", "metadata", "--locked", "--offline", "--format-version", "1", *platforms],
                         cwd=ROOT, check=True, capture_output=True, text=True).stdout
    return json.loads(out)


def linked(meta):
    """The packages that end up in the binaries: normal dependencies, on any target, without build scripts and
    procedural macros, which only run while compiling."""
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    members = set(meta["workspace_members"])
    def is_macro(p):
        return any("proc-macro" in t["kind"] for t in p["targets"])
    start = [i for i in members if packages[i]["name"] in ROOTS]
    seen, todo = set(), list(start)
    while todo:
        one = todo.pop()
        if one in seen or is_macro(packages[one]):
            continue
        seen.add(one)
        for dep in nodes[one]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    found = [packages[i] for i in seen if i not in members]
    return sorted(found, key=lambda p: (p["name"], p["version"]))


def notices(folder):
    """The licence files of a crate: at its root, and in the folders of code that it has from others."""
    found = []
    for at, dirs, files in os.walk(folder):
        here = pathlib.Path(at)
        depth = len(here.relative_to(folder).parts)
        dirs[:] = sorted(d for d in dirs if d not in SKIP and depth < 3)
        for name in sorted(files):
            if NOTICE.match(name) and not name.endswith((".rs", ".c", ".h", ".toml", ".py", ".sh", ".json")):
                found.append(here / name)
    return found


def render(packages):
    out = [HEAD]
    out.append("Crates\n------\n")
    for p in packages:
        out.append(f"{p['name']} {p['version']}: {p.get('license') or p.get('license_file') or 'no licence declared'}")
    missing, given = [], {}
    for p in packages:
        folder = pathlib.Path(p["manifest_path"]).parent
        files = notices(folder)
        out.append("\n" + "=" * 100 + "\n")
        out.append(f"{p['name']} {p['version']}")
        out.append(f"License: {p.get('license') or 'see the files below'}")
        if p.get("repository"):
            out.append(f"Source: {p['repository']}")
        if not files:
            missing.append(p["name"])
            out.append("\n(the package has no licence file: the licence above applies, with the authors in its Cargo.toml: "
                       + ", ".join(p.get("authors") or ["not named"]) + ")")
        for f in files:
            text = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").rstrip()
            name = f"{p['name']} {p['version']}: {f.relative_to(folder).as_posix()}"
            out.append(f"\n---- {f.relative_to(folder).as_posix()} ----\n")
            # the same text, word for word, is only written once
            out.append(f"(the same text as {given[text]})" if text in given else text)
            given.setdefault(text, name)
    return "\n".join(out) + "\n", missing


def main():
    meta = metadata()
    packages = linked(meta)
    for p in packages:
        if not pathlib.Path(p["manifest_path"]).exists():
            sys.exit(f"licenses: {p['name']} {p['version']} is not in the registry of cargo: run `cargo fetch --locked`")
    text, missing = render(packages)
    if missing:
        print("licenses: without a licence file: " + ", ".join(missing), file=sys.stderr)
    if sys.argv[1:] == ["--check"]:
        if not OUT.exists() or OUT.read_text(encoding="utf-8") != text:
            sys.exit("licenses: THIRD_PARTY_LICENSES is not current: run python3 scripts/licenses.py")
        print(f"licenses: THIRD_PARTY_LICENSES is current ({len(packages)} crates)")
    else:
        OUT.write_text(text, encoding="utf-8", newline="\n")
        print(f"licenses: wrote THIRD_PARTY_LICENSES ({len(packages)} crates)")


main()
