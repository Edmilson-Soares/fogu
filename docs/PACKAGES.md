# Projects and packages

`fogu.json`, `fogu.lock` and the store of packages have the format of Fogu 0.8: both versions work with the same project.

## A project

```
fogu new hello          # fogu.json, main.fg and .gitignore, in a new folder
fogu new --lib greet    # a library: lib.fg, with exports and no main, and lib.test.fg
fogu init [-y] [--lib]  # the same in the current folder; keeps the files that exist
fogu --abi c,rust       # code in other languages, in the project of this folder; also with new and init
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
| `app` | the icon and the name that a Windows executable shows: see `fogu --compile`. Fogu 0.8 does not have it |
| `exclude` | a list of files and folders of a package that Fogu 0.8 leaves out of an executable. Here only the code that the program uses goes in, so it changes nothing |

Any other key is kept when `fogu` writes the file, and ignored. `embed` chooses the files for `embedded.project()`, of `fogu:embedded`. Inside a project, `fogu run`, `fogu build`, `fogu build run`, `fogu check` and `fogu --compile` need no file. A project whose entry is called `lib.fg` is a library: it can be checked, not run.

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

- `wasm32-wasi` (or `wasm`, `wasm32-wasip1`) makes a `.wasm`. It is experimental, has no tasks and no network, and is not in `all`: `docs/WASM.md`.
- `fogu build --target` accepts the same names. `linux-x64-gnu` and `linux-arm64-gnu` use the C library of the system instead of bringing one, and are not in `all`.
- The executable of another system needs a C compiler for it: `zig` is one for all (README). `all` leaves out, with a warning, those that this machine cannot link.
- On Linux the executable has the C library inside, which needs `zig` or `musl-gcc` of that name (`x86_64-linux-musl-gcc`); without them it uses that of the system, and says it.
- On macOS and Windows it uses the libraries that every installation of the system has. A `"system"` library of `link` is the exception: the program needs it where it runs.
- An executable does not read `.env`.

There is no `windows-x86` nor `wasm`, and no `fogu build --lib`, which Fogu 0.8 has.

### Services

With `"service": true` in `fogu.json`, or `--service`, a Linux target also writes `dist/<name>.service`, a systemd unit for the program in `/opt/<name>/`; its first lines say how to install it.

```json
"service": { "name": "hello", "displayName": "Hello", "description": "Serves the API",
             "startType": "manual", "args": ["--port", "8080"], "stopTimeout": 20 }
```

`--service-name`, `--display-name`, `--description` and `--start-type` change it. The executables do not have the commands of Fogu 0.8 (`app install`, `app start`), and for macOS and Windows the settings only give a warning.

### The icon and the name (`app`)

```json
"app": { "name": "My App", "icon": "assets/icon.png" }
```

| `app` key | |
|---|---|
| `icon` | a `.png` or `.ico` file, relative to `fogu.json` and inside the project: an absolute path, or one that leaves the project (with `..` or through a link), is an error. Without it (or with `true`) the executable gets the icon of Fôgu; `false`: no icon |
| `name` | the name that people see, which may have spaces and accents. Windows shows it in the Task Manager and in the properties of the file, with `version`. Without it the executable has no version information. With it, each number of `version` (`1.2.3` of `1.2.3-beta.1`) is at most 65535, as in Windows |

The `name` at the top stays what it was: the name of the files (`dist/<name>.exe`), made of letters, digits, `-`, `_` and `.`. `app.name` is the one for people, as `desktop.title` in the desktop apps of Fogu 0.8.

- A PNG is 256 x 256 pixels, RGBA (or RGB) with 8 bits per channel; it goes in as it is, and Windows makes the smaller sizes from it. An `.ico` brings its own sizes (16, 32, 48 and 256 is the usual set): each image square, the largest one at least 32 x 32. Either file has at most 1 MiB. The PNG is not decoded, but its chunks are checked (`IHDR` first, at least one `IDAT`, `IEND` at the end), and so is the list of an `.ico`: each image where it says, of the size it says, and no two sharing bytes.
- `fogu build`, `fogu build run` and `fogu --compile` read and check the icon before compiling, for any system: a file that is missing, is not a PNG nor an ICO, is not square or is too small is an error, with the place in `fogu.json`. An icon is never needed to compile.
- The icon of Fôgu is inside `fogu`: nothing more is installed for it. It adds about 20 kB to a Windows executable: the sizes 16, 24, 32, 48 and 256 of `assets/branding/fogu/application/fogu-app.ico`.

Only a Windows executable has a place for an icon:

| System | |
|---|---|
| Windows | in the executable, as resources (`RT_GROUP_ICON`, `RT_ICON` and, with `app.name`, `RT_VERSION`): the Explorer, the task bar and the properties of the file show them. Every executable that `fogu` makes for Windows has one, also from a single file without a project. `fogu` writes them itself, for MinGW-w64, zig and Microsoft's linker: `windres` and `rc` are not needed |
| macOS | none: a Mach-O executable cannot show an icon; only an `.app` bundle, which `fogu` does not make, can |
| Linux | none: ELF has no standard icon. A desktop launcher (a `.desktop` file with `Icon=`) is what gives a program one |

For macOS and Linux the executable is the same, byte for byte, with or without `app`; if the project chose an icon or a name, `fogu build` and `fogu --compile` say once that it was left out. The `fogu.exe` of the downloads has the icon of the toolchain.

## Commands

| Command | |
|---|---|
| `fogu add <source>...`, `fogu get`, `fogu a` | adds to `fogu.json` and installs; asking again for a package gets its latest version |
| `fogu remove <name>...`, `fogu rm`, `fogu uninstall` | the files stay in the store |
| `fogu install [--frozen]`, `fogu i` | installs what `fogu.json` says, in the versions of `fogu.lock`, and compares the files with its checksums; `--frozen` (or `--ci`) fails if the lock would change |
| `fogu update [name]...`, `fogu up`, `fogu upgrade` | moves to the latest versions that `fogu.json` allows |
| `fogu list`, `fogu ls` | |
| `fogu audit [--json]` | says of each package of `fogu.lock` what a compilation would say (the same files as the lock, nothing that a package cannot have, a checksum in the lock) and shows the licenses; the exit code is 1 if one would be refused |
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

`fogu --abi <languages>` prepares a project for them: `c`, `rust`, `go` and `zig`, one or several with a comma between them. It also works when the project is created (`fogu new app --abi rust`, `fogu init --abi c`), and `fogu init --abi c` in a folder that is already a project does the same as `fogu --abi c`. For each language it writes:

- `native/<language>/`, with a function that adds two numbers;
- `native/<language>.fg`, the only file that needs `unsafe`, whose function the program calls: `import * as rust from "./native/rust"` and `rust.add(2, 3)`;
- its line of `link` in `fogu.json`.

A new project already calls them in its `main.fg`. In one that exists, the command says the lines to write, and changes no file but `fogu.json`: a language that `link` already has stays as it is, and if `native/<language>` exists without that line it is an error and nothing is written. The command says each file that it creates or changes. If the tool of the language is missing in this machine, a warning says where it is.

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

- The library can call the program too, by a function that it receives or by the name of an `extern fn` with a body: `docs/M2.md`, and the project `examples/callbacks`.
- It works in `fogu run`, `fogu build`, `fogu build run` and `fogu test`. `fogu check` compiles no library.
- Rust needs `cargo`, and nothing in `Cargo.toml` besides the package: the kind of library is chosen by `fogu`. C needs the compiler that already links the programs, and is compiled with `-O2` and the folder as the place of its headers.
- What is compiled stays in `build/.native/`, and is compiled again when a file of the folder changes. For a package of the store, it is kept by the checksum of the package: see [`fogu.lock` and the store](#fogulock-and-the-store).
- Zig needs `zig`, and Go needs `go`. A program has at most one Go library: each one brings a complete Go runtime, with its threads and garbage collector. On Windows, Go needs MinGW-w64.
- While one of these functions runs, the other tasks of its core wait, unless it is declared with `extern blocking fn` (`docs/M2.md`).
- A `system` library is searched with `pkg-config`, if it knows the name, and else with `-l<name>`.
- With `fogu build --target`, each library must exist for that system: C is compiled for it; Rust needs `rustup target add <target>`; Zig and Go do it by themselves. For `wasm32-wasi` only C, and a `.a` or `.o` for it, can be linked. A Go library does not run in the static programs of Linux (`-musl`): use the `-gnu` target.
- The native code of a package from git or an archive is not built until the project allows it, because to compile Rust runs programs of its author. A package in the store, also one copied with `file:`, cannot use files outside it.

## `fogu.lock` and the store

`fogu.lock` has, for each package, also of those that other packages ask for, the source, the commit and the SHA-256 of its files. Keep it in git. The files are in `~/.fogu/fogu_modules/<name>@<commit>` (`FOGU_HOME` replaces `~/.fogu`), shared by all projects and with Fogu 0.8.

An import by name looks in this order:

1. `fogu.lock`: the files are in the store, or in `fogu_modules/<name>` of the project if somebody put a copy there. Either way they are verified: see below;
2. `fogu_modules/<name>` in the project, for a name that neither `fogu.lock` nor `dependencies` has: files of the project, as the rest of its code;
3. `libs/<name>`, with a `fogu.json`: in the folders of `FOGU_LIBS`, in the closest `libs` going up, in `~/.fogu/libs`;
4. the packages of the user (`-g`), with the lock of `~/.fogu`.

- A name that is in `dependencies` only comes from the lock. Without `fogu.lock`, or without the package in it with the source that `fogu.json` has, the answer is `run 'fogu install'`, also when there is a copy in the project or in `libs/`.
- A name that `fogu.lock` has is the package of the lock, also after it was taken out of `dependencies` by hand: `fogu install` writes the lock again without it.
- Nothing of a package is executed when it is installed, and its native code is only compiled if the project allows it (`link`).
- `fogu run`, `build` and `check` never use the network: a missing package says `run 'fogu install'`.
- Private repositories use the credentials that git already has; nothing is asked, and a URL with a password is refused.
- Each name has one version in a project. What the project asks for wins, then the first package that asks; a different one gives a warning.
- A package from git or an archive cannot depend on a local folder. A local one can, with paths from its own folder.

It needs `git`, and for archives `curl` and `tar`.

### What a package is

A package has folders and regular files, whose names are text (UTF-8) without `\`. Nothing else: no symbolic links, also those that stay inside the package, and no devices, pipes or sockets.

- `fogu add`, `fogu install` and `fogu update` refuse a git repository or an archive that has one of these, with the name of the file, and nothing of it enters the store or the lock. A folder (`file:`) is copied without its links, as it is without `.git`, `fogu_modules`, `node_modules` and `target`.
- `fogu audit` and every compilation refuse a package where one of these appeared after it was installed.
- The three ask the same function, so that what `fogu add` accepts is what compiles.

A link would decide which file is compiled without being part of the checksum; that is why there is none. A repository that needs one (the same file in two places) has to have two files.

### The checksum

The SHA-256 in `fogu.lock` (`integrity`) is the one of Fogu 0.8. It covers, for each file of the package in the order of the paths compared part by part: the name from the folder of the package with `/`, a zero byte, the length of the content in 8 bytes, and the content. So it changes with one byte of a file, a file more, a file less, or a file with another name.

It does not cover the folders that have no files, the dates and the permissions of the files; none of them changes what is compiled.

### What is compiled is what the lock says

`fogu run`, `build`, `check`, `test`, `--compile` and every other command that compiles a package imported by name read its files once, compute this checksum and compare it with `fogu.lock`. If it is different, nothing is compiled and nothing runs:

```
error: package 'greet' is not what fogu.lock says: its files changed after it was installed
  fogu.lock: sha256-3f0c...
  /home/ana/.fogu/fogu_modules/greet@1a2b3c4d5e6f: sha256-9b71...
  to repair: delete /home/ana/.fogu/fogu_modules/greet@1a2b3c4d5e6f and run 'fogu install', which gets the package again and compares it with fogu.lock
  (if it is fogu.lock that changed, restore it)
```

- **What is summed is what is compiled.** The code of the package (`.fg`) and its `fogu.json` stay in memory as they were read for the checksum, and the compiler reads them from there, never again from the folder: somebody who writes in the store during a compilation changes nothing of it. Up to 64 MB of code are kept for each package; a file beyond that, or with another extension, is read when it is imported, together with the whole package again, and is refused if the checksum is not the same.
- **Every time.** The files are read in each process that compiles, once for each package, however many files import it. The dates and the sizes of the files are not looked at, and nothing in the disk remembers that a folder was verified: whoever can write in the store could write that too. It costs the reading of the whole folder of each package that is used, imported files or not; the memory does not grow with the size of the files. See [what it costs](#what-it-costs).
- **Native code** (`link`) of a package is built from a copy of its files in `build/.native/` of the project, written from the same bytes that were summed, and summed again before each use. What is built is kept in a folder with the checksum in its name, so that an object made from other files, or from another version, is never linked. It is verified also when no file imports the package: a program that has `extern fn` verifies every package of `fogu.lock`, because any of them may have native code. A package with native code is read twice in each run (the store and the copy), and each project has its own copy. If the copy cannot be written, the error is `cannot write <path>`, and says nothing of the store.
- **A copy in `fogu_modules/` of the project** of a package of the lock has to be exactly the package: the same files, byte by byte, with nothing more (no `.git`, no `.DS_Store`). If it is not, every compilation refuses it, `fogu audit` says it, and `fogu install` ends with the same refusal. To go back to the package, delete the copy. To keep a copy that you changed, run `fogu add <name>@link:./fogu_modules/<name>`: it becomes a folder of the project, which is not verified, and what it depends on stays installed. (`fogu remove <name>` is not the way: it also takes out of the lock what the package depends on.)
- **Files that the system writes.** `.DS_Store`, `._*`, `Thumbs.db` and `desktop.ini` in the folder of a package are files more, and the package is refused as with any other. The message, and `fogu audit`, name them and say to delete them.
- **Exact names.** Inside a verified package, a file is found by the name that the checksum has, the same in every system: `import "./Extra"` does not find `extra.fg`, also where the system does not tell capitals apart, and a name with accents has to be written in the same way as the file (the letter with its accent as one character, or as two: NFC and NFD are two names). The same for the `entry` of its `fogu.json`. The error names the file that the package has.
- **By name only.** A file of the store is reached by the name of its package. An import by path that ends in the store (`"../../.fogu/fogu_modules/..."`) is refused.
- `link:` packages and `libs/` are folders of the user that change in place: they have no checksum and are not verified.
- `fogu audit` says of each package what a compilation would say, and its exit code is 1 if any would be refused.

### What `fogu install` believes

The store is never believed by itself.

- With a checksum in `fogu.lock`, the files have to have it: those that are in the store, or those that come again from the source if the folder is not there. A checksum of the lock is never replaced by another one for the same commit, not by `fogu install`, `fogu add` or `fogu update`; it changes with the commit, when the package moves to another version.
- Without a checksum to compare with (a package that is added, or an entry of the lock that has none), the package always comes from its source again, and a folder that is already in the store for the same commit has to have the same files, or the command stops and names it.
- An entry of the lock without a checksum is the only case where what the source gives now is believed without a comparison, as when the package was added. `fogu install` says it: `warning: fogu.lock had no checksum for 'greet': it now has that of what <source> gave`.

- **One reading.** `fogu install`, `add`, `update` and `remove` read each package once: the checksum, and what the package depends on, come from the same bytes. What is written in the store after that changes nothing of the lock.
- **The lock is read strictly.** A key twice, or two entries for one name, is an error. A checksum is `sha256-` and 64 digits with the letters in lower case; anything else is said to be no checksum. And if the lock records what a package depends on, and the files with the same commit and checksum say something else, the lock was changed by hand: it is an error and nothing is written (a lock that records nothing gets it from the files).
- `fogu install --frozen` writes nothing, so an entry without a checksum is an error there: run `fogu install` once without it.
- A package of the user (`-g`) is repaired with `fogu install -g`; the messages say so.
- A git submodule is not fetched: the package is what its own repository has. Only `.tar.gz` and `.tgz` archives are opened.

So the repair of a package that changed in the store, `delete the folder and run 'fogu install'`, never accepts what was there.

### What it costs

Every run reads the whole folder of each package it uses. Measured on a MacBook Pro (Intel Core i7-1068NG7, 8 threads, 32 GB, macOS), with the files already in the memory of the system; "busy" is with other builds running on the same machine.

| | quiet | busy |
|---|---|---|
| `fogu check`, a package of 63 MB in 4000 files | 0.17 to 0.28 s | about 1.4 s |
| `fogu test`, 10 test files that import it | 0.76 to 0.92 s | 5.6 s |
| `fogu run`, a package with one file of 300 MB | 0.27 s | not measured |
| `fogu check` with a package of two small files | 0.03 s | not measured |

Before the files were verified, the first two took 0.06 s and 0.3 s. Known costs that are not removed yet:

- `fogu test` runs each test in a process of its own, and each one verifies the packages again (`fogu test` itself reads them once for all the test files). Giving the verified files to those processes is not done.
- A package with native code is read twice (the store, then its copy in `build/`), and the copy is made once for each project and target.

### What this protects, and what it does not

`fogu.lock` and the program `fogu` are what is trusted; the store is not.

- Protected: a package that changed in the store after it was installed, between two runs or during one (for its code; for its native code, from the moment its copy is made); a store that somebody filled before the package was installed; an object left by another version.
- Not protected: somebody who can also write `fogu.lock`, the project or its `build/` folder, or replace `fogu` itself. A lock that says the checksum of other files is obeyed. The copy from which native code is built is in `build/`: it is summed, and then the compilers of C, Rust, Zig and Go read it; who writes there between the two is who can write in the project.
- Not verified at all: a file of the store that is run by its path (`fogu ~/.fogu/fogu_modules/<folder>/x.fg`); `fogu <package>/<file.fg>` is.
- The first time a package is added, the source is believed: the checksum says that the files are the same later, not that they are good.
- An archive is opened by the `tar` of the system before its files are looked at, and nothing lists it first. `tar` is told not to keep the owner and the permissions of the archive. The tests have archives whose members try to leave the folder (a name with `..`, an absolute name, a link and then a file with its name, a folder that is a link, a hard link to a file outside) and require that nothing outside the store is written, whatever `tar` does; here they ran with bsdtar 3.5, which refuses them. With GNU tar they run in CI only (Linux), and with the `tar` of Windows they do not run.
- `fogu --watch` starts a new `fogu` for each run, and `fogu test` one for each test after it compiled the test files: each of them verifies the packages again. `fogu test` itself reads each package once for all the test files.

## Publishing a library

A git repository with `fogu.json`, the entry file and a tag for each version:

```
fogu new --lib greet && cd greet
git init && git add . && git commit -m "greet 0.1.0" && git tag v0.1.0
git push --tags origin main
```

## Differences from Fogu 0.8

Before a program moves to 0.9, keep a copy of the files that it encrypts: 0.9 reads those of 0.8, but 0.8 cannot read what 0.9 writes (`docs/STDLIB.md`, `fogu:crypto`).

Programs that use `fogu:jwt` may have to change in two things, because what 0.8 does is not safe:

- `jwt.verify(token, secret)` is an error: with a secret, a `Verifier` with `algorithm = "HS256"`. With a key in PEM it goes on as it was.
- A token with `aud` is an error if the program does not say its `audience`. `ignoreAudience = true` accepts it, as 0.8 does.

| Fogu 0.8 | Fogu 0.9 |
|---|---|
| a package that is neither in the lock nor global is the newest one in the store | an error: the store of one machine is not that of another |
| `fogu install` follows each package to the end before the next one | what the project asks for comes first, so it decides the version |
| a token in a URL is accepted | it is refused: `fogu.json` goes to git |
| `pm` | does not exist |
