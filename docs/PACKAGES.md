# Projects and packages

## A project

```
fogu new hello          # fogu.toml, src/main.fg and .gitignore, in a new folder
fogu new --lib greet    # a library: src/lib.fg, with exports and no main, and tests/lib.test.fg
fogu init [--lib]       # the same in the current folder; keeps the files that exist
```

```
# fogu.toml
name = "hello"
version = "0.1.0"
entry = "src/main.fg"

[dependencies]
greet = "github:user/greet#semver:^1.2.0"
```

`fogu.toml` is a subset of TOML: one `key = "value"` per line and comments. Inside a project, `fogu run`, `fogu build`, `fogu build run` and `fogu check` need no file. A project whose entry is called `lib.fg` is a library: it can be checked, not run.

## Commands

| Command | |
|---|---|
| `fogu add <source>...`, `fogu get` | adds to `fogu.toml` and installs; asking again for a package gets its latest version |
| `fogu remove <name>...`, `fogu rm` | |
| `fogu install [--frozen]`, `fogu i` | installs what `fogu.toml` says, in the versions of `fogu.lock`; `--frozen` fails if the lock would change |
| `fogu update [name]...`, `fogu up` | moves to the latest versions that `fogu.toml` allows |
| `fogu list`, `fogu ls` | |

## Sources

| `fogu add` | In `fogu.toml` | |
|---|---|---|
| `user/repo` | `github:user/repo` | the latest commit of the default branch |
| `user/repo@^1.2.0` | `github:user/repo#semver:^1.2.0` | the highest tag `v1.2.3` in the range |
| `user/repo#main`, `user/repo@v1.2.0` | `github:user/repo#main` | a branch, a tag or a commit |
| `gitlab:group/repo`, `bitbucket:`, `codeberg:` | the same | |
| `https://host/repo.git`, `ssh://...`, `git@host:user/repo.git`, `git+file:///path` | the same | any git repository; a version goes after `#` |
| `https://host/package.tar.gz` | the same | an archive |
| `./folder`, `../folder` | relative to the project | used in place: a change is seen without installing |
| `name@<source>` | `name = "..."` | another name for the imports |

Ranges: `1.2.3`, `^1.2.0`, `~1.2.3`, `1.x`, `>=1.0.0 <2.0.0`, `*`. A pre-release is only chosen by a range that mentions one. There is no registry: a name alone is not a source.

## In the code

```
import { greet } from "greet"            // the entry file of the package
import * as extra from "greet/src/extra" // another file of the package
```

Names with `-` are fine in an import (`from "my-lib"`). A file of a package cannot import by path anything outside it.

## Code in C, Rust, Zig, Go and other languages

`extern fn` declares a function with the C calling convention, and `[link]` says which library has it:

```
# fogu.toml
[link]
engine = "./engine"        # a folder with Cargo.toml: Rust
count = "./count.zig"      # Zig
calc = "./calc"            # a folder with go.mod: Go
shapes = "./c"             # a folder with .c files; "./c/shapes.c" is only one
old = "./libs/libold.a"    # a static library, of any language
sqlite3 = "system"         # a library of the machine, by its name
greet = "package"          # allows the native code of a downloaded package
```

```
// engine/src/lib.rs
#[no_mangle]
pub extern "C" fn engine_add(a: i64, b: i64) -> i64 { a + b }
```

```
// src/main.fg
extern fn engine_add(a: int, b: int): int

fn main() {
    unsafe { print(engine_add(2, 3)) }
}
```

| | What the library writes |
|---|---|
| Rust | `#[no_mangle] pub extern "C" fn add(a: i64, b: i64) -> i64` |
| Zig | `export fn add(a: i64, b: i64) i64` |
| Go | `//export add` before `func add(a int64, b int64) int64`, with `import "C"` and an empty `func main()` |
| C++ | `extern "C" long long add(long long a, long long b)`, in a static library |

There is no `extern "rust"` nor `extern "go"`: languages have no fixed way to call their own functions, and all of them use the C convention to talk to the others. The types on each side must match (`int` is `i64`, `float` is `f64`, `str` is a `const char *`, text from C is `*u8`); nobody checks it. `docs/M2.md` has the rules, and `examples/native` a complete project with Rust and C.

- It works in `fogu run`, `fogu build`, `fogu build run` and `fogu test`. `fogu check` compiles no library.
- Rust needs `cargo`, and nothing in `Cargo.toml` besides the package: the kind of library is chosen by `fogu`. C needs the compiler that already links the programs, and is compiled with `-O2` and the folder as the place of its headers.
- What is compiled stays in `build/.native/`, and is compiled again when a file of the folder changes.
- Zig needs `zig`, and Go needs `go`. A program has at most one Go library: each one brings a complete Go runtime, with its threads and garbage collector. On Windows, Go needs MinGW-w64.
- While one of these functions runs, the other tasks of Fogu wait.
- A `system` library is searched with `pkg-config`, if it knows the name, and else with `-l<name>`.
- With `fogu build --target`, each library must exist for that system: C is compiled for it; Rust needs `rustup target add <target>`; Zig and Go do it by themselves. A Go library does not run in the static programs of Linux (`-musl`): use the `-gnu` target.
- The native code of a package from git or an archive is not built until the project allows it, because to compile Rust runs programs of its author. A package cannot use files outside it.

## `fogu.lock` and the store

`fogu.lock` has the source, the commit and the SHA-256 of the files of each package, also of those that other packages ask for. Keep it in git. The files are in `~/.fogu/packages/<name>@<commit>` (`FOGU_HOME` replaces `~/.fogu`), shared by all projects. `fogu install` verifies them against the lock. Local folders are not verified.

- Nothing of a package is executed when it is installed, and its native code is only compiled if the project allows it (`[link]`).
- `fogu run`, `build` and `check` never use the network: a missing package says `run 'fogu install'`.
- Private repositories use the credentials that git already has; nothing is asked, and a URL with a password is refused.
- Each name has one version in a project. What the project asks for wins, then the first package that asks; a different version gives a warning. Two different repositories with the same name are an error, until the project chooses one.
- A package from git or an archive cannot depend on a local folder.

It needs `git`, and for archives `curl` and `tar`.

## Publishing a library

A git repository with `fogu.toml`, the entry file and a tag for each version:

```
fogu new --lib greet && cd greet
git init && git add . && git commit -m "greet 0.1.0" && git tag v0.1.0
git push --tags origin main
```

## Differences from Fogu 0.8

| Fogu 0.8 | Fogu 0.9 |
|---|---|
| a bare name comes from the Fogu 0.8 server | there is no server: always a source |
| `file:` copies a folder, `link:` uses it in place | `./folder` is always used in place |
| a missing lock entry falls back to the newest version in the store | an error: the lock decides |
| `-g`, `audit`, `pm` | do not exist |
