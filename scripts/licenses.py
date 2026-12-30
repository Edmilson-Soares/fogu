"""Write THIRD_PARTY_LICENSES: the notices of the crates that are linked into the compiler and into the programs
(prebuilt/std.pack), with the licence files that each crate has, as cargo has them in its registry. No network:
the crates have to be there already (`cargo fetch --locked` puts them there).

The texts of what is linked and is not a crate (LLVM, the standard library of Rust and the crates that it uses,
and the C libraries that zig links into the executables) are copied word for word in third_party/licenses, with
their source and sha256 in its SOURCES.

usage: python3 scripts/licenses.py           rewrites the file
       python3 scripts/licenses.py --check   fails if the file is not what it would write, or if a component that
                                             is linked has no notices (another Rust, zig or LLVM; the executables
                                             of release.yml without the file)
       python3 scripts/licenses.py --rust    copies the notices of the standard library of the Rust that is
                                             installed (its rust-src) into third_party/licenses
"""
import hashlib, json, os, pathlib, re, subprocess, sys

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

First come the components that are not crates of Cargo.lock:
- LLVM, linked into the compiler;
- the standard library of Rust, in the compiler and in the executables, and the crates that it uses itself
  (gimli, addr2line, object, rustc-demangle, memchr, hashbrown and the others below);
- what zig links into the executables that `fogu build` makes for the targets that have no C library of the
  system: musl for Linux (*-linux-musl*), the C runtime of mingw-w64, winpthreads and libunwind for Windows
  (x86_64-pc-windows-gnu), and compiler_rt of zig;
- wasi-libc, the C library in the programs for WebAssembly (wasm32-wasip1).
On Windows, a compiler built with gcc carries winpthreads and libgcc (GCC Runtime Library Exception, which asks
for no notice). For *-linux-gnu, glibc is a library of the system, not in the executable; with MSVC, the C
runtime of Microsoft is under the licence of Visual Studio.
Then the crates.

This file is made by scripts/licenses.py from Cargo.lock and third_party/licenses: do not change it by hand.
"""


# those of scripts/std.sh, and so those of the compiler
TARGETS = """x86_64-unknown-linux-musl aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf arm-unknown-linux-musleabihf
x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-apple-darwin aarch64-apple-darwin x86_64-pc-windows-gnu
x86_64-pc-windows-msvc wasm32-wasip1""".split()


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


OTHERS = ROOT / "third_party" / "licenses"
# the crates that the standard library of Rust uses itself, on the targets above (library/Cargo.lock of rust-src),
# and the folders of library/ that have their own notices (wasip1 has no licence file: it is by hand in SOURCES)
STD_CRATES = ("addr2line", "adler2", "cfg-if", "foldhash", "gimli", "hashbrown", "libc", "memchr", "miniz_oxide",
              "object", "rustc-demangle")
STD_FOLDERS = ("compiler-builtins", "compiler-builtins/libm", "stdarch", "backtrace", "portable-simd")


def rust():
    """(version, library folder of rust-src or None) of the rustc that is installed, or None without rustc."""
    try:
        out = subprocess.run(["rustc", "--version"], check=True, capture_output=True, text=True).stdout
        sysroot = subprocess.run(["rustc", "--print", "sysroot"], check=True, capture_output=True, text=True).stdout
    except (OSError, subprocess.CalledProcessError):
        return None
    library = pathlib.Path(sysroot.strip()) / "lib" / "rustlib" / "src" / "rust" / "library"
    return out.split()[1], (library if (library / "Cargo.lock").exists() else None)


def std_versions(library):
    """{crate: version} of STD_CRATES in library/Cargo.lock (the crates of crates.io, not those of the build)."""
    found = {}
    for block in (library / "Cargo.lock").read_text(encoding="utf-8").split("[[package]]"):
        name = re.search(r'^name = "([^"]+)"', block, re.M)
        version = re.search(r'^version = "([^"]+)"', block, re.M)
        if name and version and name.group(1) in STD_CRATES and "registry+" in block:
            found[name.group(1)] = version.group(1)
    return found


def copy_rust():
    """--rust: the notices of the standard library of the installed Rust into third_party/licenses."""
    found = rust()
    if not found or not found[1]:
        sys.exit("licenses: --rust needs rustc with its sources: rustup component add rust-src")
    version, library = found
    lines = []
    def copy(source, folder, what, origin):
        names = sorted(f.name for f in source.iterdir() if f.is_file() and NOTICE.match(f.name))
        if not names:
            sys.exit(f"licenses: {source} has no licence file")
        (OTHERS / folder).mkdir(parents=True, exist_ok=True)
        sums = []
        for name in names:
            data = (source / name).read_bytes()
            (OTHERS / folder / name).write_bytes(data)
            sums += [name, hashlib.sha256(data).hexdigest()]
        lines.append(f"{folder} | {what} | {origin} | {' '.join(sums)}")
    commit = subprocess.run(["rustc", "-vV"], check=True, capture_output=True, text=True).stdout
    commit = re.search(r"^commit-hash: (\S+)", commit, re.M).group(1)
    for name, v in sorted(std_versions(library).items()):
        copy(library / "vendor" / f"{name}-{v}", f"rust-std-{version}/{name}-{v}",
             f"{name} {v}, used by the standard library of Rust {version}", f"https://crates.io/crates/{name}/{v}")
    for folder in STD_FOLDERS:
        copy(library / folder, f"rust-std-{version}/{folder}", f"library/{folder} of Rust {version}",
             f"https://github.com/rust-lang/rust/tree/{commit}/library/{folder}")
    old = [l for l in (OTHERS / "SOURCES").read_text(encoding="utf-8").splitlines() if not l.startswith("rust-std-")]
    (OTHERS / "SOURCES").write_text("\n".join(old + lines) + "\n", encoding="utf-8")
    print(f"licenses: copied the notices of the standard library of Rust {version}")


def others():
    """(folder, what, source, files) of third_party/licenses/SOURCES, with the files checked against their sha256."""
    found = []
    for line in (OTHERS / "SOURCES").read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        folder, what, source, sums = (part.strip() for part in line.split("|"))
        sums = sums.split()
        files = []
        for name, expected in zip(sums[::2], sums[1::2]):
            data = (OTHERS / folder / name).read_bytes()
            if hashlib.sha256(data).hexdigest() != expected:
                sys.exit(f"licenses: third_party/licenses/{folder}/{name} is not the file of {source}")
            files.append((name, data.decode("utf-8")))
        found.append((folder, what, source, files))
    # the LLVM of scripts/setup_llvm.sh has to be the one whose licence is there
    llvm = re.search(r"^VERSION=(\S+)", (ROOT / "scripts" / "setup_llvm.sh").read_text(), re.M).group(1)
    folders = {f for f, *_ in found}
    def need(folder, why):
        if folder not in folders:
            sys.exit(f"licenses: third_party/licenses has no {folder} in SOURCES: {why}")
    need(f"llvm-{llvm}", f"the LLVM of scripts/setup_llvm.sh is {llvm}")
    # the zig of CI is the one whose musl, mingw-w64 and libunwind go into the executables
    for workflow in sorted((ROOT / ".github" / "workflows").glob("*.yml")):
        for zig in sorted(set(re.findall(r"ziglang==([0-9][\w.]*)", workflow.read_text(encoding="utf-8")))):
            for part in ("", "/musl", "/mingw", "/libunwind"):
                need(f"zig-{zig}{part}", f"{workflow.name} installs zig {zig}")
    # the Rust of CI (RUSTUP_TOOLCHAIN of the workflows) and of Bazel (MODULE.bazel) is the one whose notices are there
    pinned = {}
    for workflow in sorted((ROOT / ".github" / "workflows").glob("*.yml")):
        for version in re.findall(r'^\s*RUSTUP_TOOLCHAIN:\s*"?([0-9][\w.]*)"?', workflow.read_text(encoding="utf-8"), re.M):
            pinned.setdefault(version, workflow.name)
    bazel = re.search(r'rust\.toolchain\([^)]*versions\s*=\s*\["([^"]+)"', (ROOT / "MODULE.bazel").read_text(encoding="utf-8"))
    if bazel:
        pinned.setdefault(bazel.group(1), "MODULE.bazel")
    for version, where in pinned.items():
        need(f"rust-{version}", f"{where} uses Rust {version}")
        if not any(f.startswith(f"rust-std-{version}/") for f in folders):
            sys.exit(f"licenses: {where} uses Rust {version}, whose standard library has no notices in third_party/licenses")
    if len(pinned) > 1:
        sys.exit("licenses: the workflows and MODULE.bazel use different versions of Rust: " + ", ".join(f"{v} ({w})" for v, w in pinned.items()))
    if "wasm32-wasip1" in TARGETS and not any(f.startswith("wasi-libc-") for f in folders):
        need("wasi-libc-<version>", "it is in the programs for WebAssembly")
    if not any(f.startswith("mingw-w64-") for f in folders):
        need("mingw-w64-<version>", "the C runtime of mingw-w64 is in the executables for Windows")
    # the Rust that is installed is the one whose standard library is in the compiler and in std.pack
    installed = rust()
    if installed:
        version, library = installed
        need(f"rust-{version}", f"rustc is {version}")
        crates = {f.split("/", 1)[1] for f in folders if f.startswith(f"rust-std-{version}/")}
        wanted = ({f"{n}-{v}" for n, v in std_versions(library).items()} | set(STD_FOLDERS)) if library else None
        if not crates or (wanted is not None and crates != wanted):
            sys.exit(f"licenses: the notices of the standard library of Rust {version} are not in third_party/licenses"
                     + (f" ({', '.join(sorted(wanted ^ crates))})" if wanted is not None and crates else "")
                     + ": run python3 scripts/licenses.py --rust")
    return found


def released():
    """release.yml publishes executables alone: the notices have to be published with them."""
    release = ROOT / ".github" / "workflows" / "release.yml"
    text = release.read_text(encoding="utf-8") if release.exists() else ""
    if "alone/" in text and not re.search(r'for notice in LICENSE THIRD_PARTY_LICENSES; do\n.*> "alone/fogu-\$notice\.txt"', text):
        sys.exit("licenses: release.yml publishes the executables alone without LICENSE and THIRD_PARTY_LICENSES")


def render(packages):
    out = [HEAD]
    given = {}
    for folder, what, source, files in others():
        out.append("\n" + "=" * 100 + "\n")
        out.append(what)
        out.append(f"Source: {source}")
        for name, text in files:
            text = text.replace("\r\n", "\n").rstrip()
            out.append(f"\n---- {name} ----\n")
            out.append(f"(the same text as {given[text]})" if text in given else text)
            given.setdefault(text, f"{folder}: {name}")
    out.append("\n" + "=" * 100 + "\n")
    out.append("Crates\n------\n")
    for p in packages:
        out.append(f"{p['name']} {p['version']}: {p.get('license') or p.get('license_file') or 'no licence declared'}")
    missing = []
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
    if sys.argv[1:] == ["--rust"]:
        return copy_rust()
    released()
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
