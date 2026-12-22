# Projects and packages

`fogu.json`, `fogu.lock` and the store of packages have the format of Fogu 0.8: both versions work with the same project.

## A project

```
fogu new hello          # fogu.json, main.fg and .gitignore, in a new folder
fogu new --lib greet    # a library: lib.fg, with exports and no main, and lib.test.fg
fogu init [-y] [--lib]  # the same in the current folder; keeps the files that exist
```

In a terminal, `fogu init` asks for the name and the entry file; with `-y` it does not.

```json
{
  "name": "hello",
  "version": "0.1.0",
  "entry": "main.fg",
  "scripts": {
    "start": "fogu run main.fg",
    "dev": "fogu --watch main.fg",
    "compile": "fogu --compile main.fg",
    "build:run": "fogu build run main.fg"
  },
  "dependencies": {
    "greet": "github:user/greet#semver:^1.2.0"
  }
}
```

| Key | |
|---|---|
| `name` | the name of the executables; without it, that of the folder |
| `version`, `license` | what `fogu list` and `fogu audit` show |
| `entry` | where the program starts, or what a library exports. Without it (or `main`): the first that exists of `main.fg`, `index.fg`, `src/main.fg` and `<name>.fg` |
| `scripts` | commands: see below |
| `dependencies` | the packages: name in the imports, and source |
| `link` | code in other languages: see below. Fogu 0.8 does not have it |
| `service` | the program as a service: see `fogu --compile` |
| `exclude` | a list of files and folders of a package that Fogu 0.8 leaves out of an executable. Here only the code that the program uses goes in, so it changes nothing |

Any other key is kept when `fogu` writes the file, and ignored; only `embed` is an error in `fogu --compile`, which does not put files inside the executable yet. Inside a project, `fogu run`, `fogu build`, `fogu build run`, `fogu check` and `fogu --compile` need no file. A project whose entry is called `lib.fg` is a library: it can be checked, not run.

The project files of before, `fogu.toml` and `be.toml`, are not read: `fogu` says so when it finds one.

## Scripts

`fogu dev` runs the script `dev` with the shell (`sh`, or `cmd` on Windows), in the folder of the project. It writes the command before, in stderr. What follows the name goes to the end of the command, each argument between quotes.

- `fogu` inside a script is the one that runs it, and `FOGU_PROJECT` is the folder of the project.
- `fogu .` and `fogu <folder>` run the script `start` of that project, or else its entry.
- A script with the name of a command, such as `test`, runs with `fogu run test`.
- The scripts of packages never run.

## `fogu --compile`

```
fogu --compile                                # dist/hello
fogu --compile tools/copy.fg -o out           # a file, or the folder of a project; another folder for the result
fogu --compile --target linux-arm64,windows-x64   # dist/hello-linux-arm64, dist/hello-windows-x64.exe
fogu --compile --target all                   # every system
fogu build --targets                          # the systems, and those that this machine can compile for
```

It makes the executable to distribute, optimised (`-O2`; `-O0` to `-O3` choose), with everything inside: there is nothing to install where it runs, neither Fogu nor libraries. `fogu build --compile` is the same. As in Fogu 0.8, `dist/` is in the current folder and the name is that of `fogu.json`, or of the file without a project.

| System | Other names |
|---|---|
| `linux-x64` | `linux`, `linux-x86_64`, `x86_64-unknown-linux-musl` |
| `linux-arm64` | `raspberry`, `rpi`, `raspberry-arm64`, `aarch64-unknown-linux-musl` |
| `linux-armv7` | `raspberry-armv7`, `rpi-armv7`, `armv7-unknown-linux-musleabihf` |
| `linux-armv6` | `arm-unknown-linux-musleabihf` |
| `macos-x64` | `mac-x64`, `darwin-x64`, `macos-x86_64`, `x86_64-apple-darwin` |
| `macos-arm64` | `mac`, `macos`, `darwin-arm64`, `aarch64-apple-darwin` |
| `windows-x64` | `windows`, `win`, `windows-x86_64`, `x86_64-pc-windows-gnu` |

- `fogu build --target` accepts the same names. `linux-x64-gnu` and `linux-arm64-gnu` use the C library of the system instead of bringing one, and are not in `all`.
- The executable of another system needs a C compiler for it: `zig` is one for all (README). `all` leaves out, with a warning, those that this machine cannot link.
- On Linux the executable has the C library inside, which needs `zig` or `musl-gcc` of that name (`x86_64-linux-musl-gcc`); without them it uses that of the system, and says it.
- On macOS and Windows it uses the libraries that every installation of the system has. A `"system"` library of `link` is the exception: the program needs it where it runs.
- An executable does not read `.env`.

There is no `windows-x86` nor `wasm`, no `--embed` and no `fogu build --lib`, which Fogu 0.8 has.

### Services

With `"service": true` in `fogu.json`, or `--service`, a Linux target also writes `dist/<name>.service`, a systemd unit for the program in `/opt/<name>/`; its first lines say how to install it.

```json
"service": { "name": "hello", "displayName": "Hello", "description": "Serves the API",
             "startType": "manual", "args": ["--port", "8080"], "stopTimeout": 20 }
```

`--service-name`, `--display-name`, `--description` and `--start-type` change it. The executables do not have the commands of Fogu 0.8 (`app install`, `app start`), and for macOS and Windows the settings only give a warning.

## Commands

| Command | |
|---|---|
| `fogu add <source>...`, `fogu get`, `fogu a` | adds to `fogu.json` and installs; asking again for a package gets its latest version |
| `fogu remove <name>...`, `fogu rm`, `fogu uninstall` | the files stay in the store |
| `fogu install [--frozen]`, `fogu i` | installs what `fogu.json` says, in the versions of `fogu.lock`; `--frozen` (or `--ci`) fails if the lock would change |
| `fogu update [name]...`, `fogu up`, `fogu upgrade` | moves to the latest versions that `fogu.json` allows |
| `fogu list`, `fogu ls` | |
| `fogu audit [--json]` | compares the installed files with `fogu.lock` and shows the licenses; the exit code is 1 if something is different. Every compilation does the same comparison for the packages it uses: see below |
| `fogu <package>/<file.fg>` | runs a file of an installed package |

With `-g` the first six are for the packages of the user, `~/.fogu/fogu.json`, which any file finds if its project does not have them.

## Sources

| `fogu add` | In `fogu.json` | |
|---|---|---|
| `mcu`, `mcu@0.1.0` | `https://<server>/libs/mcu/0.1.0.tar.gz` | a library of the Fogu server, in its latest version or in that one |
| `user/repo` | `github:user/repo` | the latest commit of the default branch |
| `user/repo@^1.2.0` | `github:user/repo#semver:^1.2.0` | the highest tag `v1.2.3` in the range |
| `user/repo#main`, `user/repo@v1.2.0` | `github:user/repo#main` | a branch, a tag or a commit |
| `gitlab:group/repo`, `bitbucket:`, `codeberg:`, `sourcehut:` | the same | |
| `https://host/repo.git`, `ssh://...`, `git@host:user/repo.git`, `git+file:///path` | the same | any git repository; a version goes after `#` or `@` |
| `https://host/package.tar.gz` | the same | an archive |
| `./folder`, `../folder`, `./package.tar.gz` | `file:./folder` | copied to the store: after a change, `fogu update <name>` |
| `link:./folder` | the same | used in place: a change is seen without installing |
| `name@<source>` | `"name": "..."` | another name for the imports |

Local paths are relative to the project. Ranges: `1.2.3`, `^1.2.0`, `~1.2.3`, `1.x`, `>=1.0.0 <2.0.0`, `*`. A pre-release is only chosen by a range that mentions one.

The server is `FOGU_SERVER`, or the address in `~/.fogu/server`, or `https://fogulang.microaitec.com`. `fogu` only asks it about a name alone.

## In the code

```
import { greet } from "greet"            // the entry file of the package
import * as extra from "greet/src/extra" // another file of the package
```

Names with `-` are fine in an import (`from "my-lib"`). A file of a package cannot import by path anything outside it.

## Code in C, Rust, Zig, Go and other languages

`extern fn` declares a function with the C calling convention, and `link` in `fogu.json` says which library has it:

```json
"link": { "engine": "./engine", "shapes": "./c", "sqlite3": "system" }
```

| Source | |
|---|---|
| `"./engine"` | a folder with `Cargo.toml`: Rust |
| `"./count.zig"` | Zig |
| `"./calc"` | a folder with `go.mod`: Go |
| `"./c"`, `"./c/shapes.c"` | a folder with `.c` files, or only one |
| `"./libs/libold.a"` | a static library, of any language |
| `"system"` | a library of the machine, by its name |
| `"package"` | allows the native code of the downloaded package with that name |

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
- The native code of a package from git or an archive is not built until the project allows it, because to compile Rust runs programs of its author. A package in the store, also one copied with `file:`, cannot use files outside it.

## `fogu.lock` and the store

`fogu.lock` has, for each package, also of those that other packages ask for, the source, the commit and the SHA-256 of its files. Keep it in git. The files are in `~/.fogu/fogu_modules/<name>@<commit>` (`FOGU_HOME` replaces `~/.fogu`), shared by all projects and with Fogu 0.8. `fogu install` verifies them against the lock.

An import by name looks in this order:

1. `fogu.lock`: the files are in the store, or in `fogu_modules/<name>` of the project if somebody put a copy there;
2. `fogu_modules/<name>` in the project, for a name that is not in `dependencies`: files of the project, as the rest of its code;
3. `libs/<name>`, with a `fogu.json`: in the folders of `FOGU_LIBS`, in the closest `libs` going up, in `~/.fogu/libs`;
4. the packages of the user (`-g`), with the lock of `~/.fogu`.

A name that is in `dependencies` only comes from the lock: without `fogu.lock`, or without the package in it with the source that `fogu.json` has, the answer is `run 'fogu install'`, also when there is a copy in the project or in `libs/`.

### What is compiled is what the lock says

`fogu run`, `build`, `check`, `test`, `--compile` and every other command that compiles the code of a package compute the SHA-256 of its files first, the same that `fogu audit` shows, and compare it with `fogu.lock`. If one byte, one file more or one file less is different, nothing is compiled and nothing runs:

```
error: package 'greet' is not what fogu.lock says: its files changed after it was installed
  fogu.lock: sha256-3f0c...
  /home/ana/.fogu/fogu_modules/greet@1a2b3c4d5e6f: sha256-9b71...
  to repair: delete /home/ana/.fogu/fogu_modules/greet@1a2b3c4d5e6f and run 'fogu install'
  (if it is fogu.lock that changed, restore it)
```

- The files are read each time. Their dates and sizes are not looked at, and nothing remembers that a folder was already verified: whoever can write in the store could write that too. It costs the reading of the packages that the program imports, a few milliseconds for each megabyte.
- The native code of a package (`link`) is verified in the same way before it is built, also when no file imports the package.
- A link inside a package to something outside it is refused: the checksum does not follow links.
- An entry of the lock without a checksum is refused; `fogu install` writes it.
- `link:` packages and `libs/` are folders of the user that change in place: they have no checksum and are not verified.
- With `fogu install --frozen` before, an automatic build fails if `fogu.json` and `fogu.lock` do not agree, and then every compilation fails if the store and the lock do not.

- Nothing of a package is executed when it is installed, and its native code is only compiled if the project allows it (`link`).
- `fogu run`, `build` and `check` never use the network: a missing package says `run 'fogu install'`.
- Private repositories use the credentials that git already has; nothing is asked, and a URL with a password is refused.
- Each name has one version in a project. What the project asks for wins, then the first package that asks; a different one gives a warning.
- A package from git or an archive cannot depend on a local folder. A local one can, with paths from its own folder.

It needs `git`, and for archives `curl` and `tar`.

## Publishing a library

A git repository with `fogu.json`, the entry file and a tag for each version:

```
fogu new --lib greet && cd greet
git init && git add . && git commit -m "greet 0.1.0" && git tag v0.1.0
git push --tags origin main
```

## Differences from Fogu 0.8

| Fogu 0.8 | Fogu 0.9 |
|---|---|
| a package that is neither in the lock nor global is the newest one in the store | an error: the store of one machine is not that of another |
| `fogu install` follows each package to the end before the next one | what the project asks for comes first, so it decides the version |
| a token in a URL is accepted | it is refused: `fogu.json` goes to git |
| `pm` | does not exist |
