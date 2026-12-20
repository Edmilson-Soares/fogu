# Fôgu for Visual Studio Code

Support for `.fg` files, built on the compiler: what it shows comes from `fogu check --json --types`, from `fogu modules` (the source of the standard modules) and from the source files themselves. This version works with **Fôgu 0.9.0-beta.1**. A full language server, `fogu lsp`, comes with a later compiler.

## What works with 0.9.0-beta.1

- Highlighting, also in the code blocks of Markdown (` ```fogu `).
- Errors while typing, before saving, from `fogu check`: also in a file that does not compile yet, and in an imported file (the error is shown in that file). An `import` that cannot be resolved is an error on its line.
- Hover: the type of locals, parameters, fields and closures (`double: fn(int): int`); the declaration and doc comment of the functions, methods, structs and constants of this file, of other files, of packages and of every standard module. `extern fn` functions are marked as native (C ABI).
- Completion after a dot: modules (`fs.`, `http.`, `std.io.fs.`); structs of this file, of other files, of packages and of the standard modules; values returned by functions (`http.server()` gives a `Server`, so `app.` lists `get`, `listen`, …); text, lists, maps and errors; chains (`f()?.`, `text.split(",")[0].`).
- Completion without a dot: the locals and parameters of the function, with their types; the names of the file and of its imports; keywords and built-ins.
- Signature help for functions, methods, constructors (`new Task(`) and closures, with the parameter being written.
- Go to definition into other files, packages (found as the compiler finds them: `fogu_modules/`, `fogu.lock`, `libs/`, the global packages) and the standard modules.
- **Run** above `fn main`, in the title of the editor and in the command palette; **Run Test** above each `test_` function of a `*.test.fg` file; also *Run All Tests*, *Build Executable*, *Build Executable and Run*, *New Project*, *Add Package*, *Install Packages* and *Show Output*.
- Outline, and snippets: `main`, `fn`, `fnv` (closure), `fne` (with an error), `struct`, `structm` (with a method), `for`, `fori`, `while`, `if`, `ife`, `err`, `import`, `importstd`, `test`, `testfile`, `select`.
- When an imported file changes, in the editor or on disk, the open files that import it are checked again; when `fogu.json` or `fogu.lock` change, packages are resolved again.
- Icons, all with the fg mark: `.fg`; `*.test.fg`, with a ✓ badge; `fogu.json`; `fogu.lock`, with a padlock badge.

## What compiler 0.9.0-beta.1 does not give, so the extension does not show it

These come with `fogu lsp`:

- Types after the first error: the compiler gives the types of what it checked before it. Until the file compiles again, the extension keeps the types of the last check for the other names, and follows what is written for new locals (`let v: T`, `const v = json.object()`); where it cannot follow, it shows nothing rather than guess.
- After a dot on a value whose type is not known, nothing is suggested.
- One error at a time: the compiler stops at the first.
- Find all references, rename, auto-import, code actions, semantic highlighting.
- Enums, generics and `match`: they are not in the language yet.

The only descriptions written in the extension itself are those of the built-ins that have no Fôgu source: `print`, `len`, the conversions, and the `push`, `pop`, `has`, `get`, `keys`, … of lists and maps.

## It needs fogu 0.9

It uses `fogu` from the setting `fogu.path`, or else from the `PATH`, or else `~/.fogu/bin/fogu`. At start it runs `fogu --version`: the status bar shows the version, and the output channel *Fôgu* the path. A `fogu` older than 0.9 (for example a 0.8 that comes first in the `PATH`) cannot check files while they are typed: the extension says so, with the path it found and what to do, and offers a 0.9 one if it finds one. By hand: set `fogu.path` to the 0.9 executable (`~/.fogu/bin/fogu`; on Windows `%USERPROFILE%\.fogu\bin\fogu.exe`), or put its folder before the other one in the `PATH` and restart VS Code.

`fogu.check` chooses when to look for errors: `type`, `save` or `off`.

`*.test.fg` files open as the language *Fôgu Test* only so that they have their own icon: they have the same grammar, snippets and features as `.fg`. `fogu.json` and `fogu.lock` open as the languages *Fôgu Project* and *Fôgu Lock*, which give them their icons. They are still JSON: the same colours, and VS Code's JSON support checks, formats and folds them; the extension starts that support itself, because VS Code only starts it for a `json` or `jsonc` file. Settings under `[json]` and extensions that only look at the language `json` do not apply to them; `"files.associations": { "fogu.json": "json", "fogu.lock": "json" }` gives back plain JSON, without the icons. The icons show with the default icon theme (Seti); an icon theme that has its own icon for these names, or for `.json` and `.lock` files, shows its own.

## Install

The extension is not in the Marketplace. Download the `.vsix` from the [site](https://fogu.vercel.app/download) or from the [releases](https://github.com/Edmilson-Soares/fogu/releases), then:

```sh
code --install-extension fogu-0.9.0-beta.1.3.vsix
```

Or, in VS Code: **Extensions** → **…** (Views and More Actions) → **Install from VSIX...**, and choose the file. A newer `.vsix` installs over the old one.

## Build

```sh
npm ci
npm run package
code --install-extension fogu-lang.vsix
```

`test/e2e/run.sh`, after `npm run build`, opens VS Code itself (`CODE`, by default the macOS app) with its own settings and extensions, and `FOGU` as `fogu.path`:

- `json`: `fogu.json` and `fogu.lock` get JSON errors, outline and formatting;
- `features`: on `test/e2e/project` (two files, a test file, and a package in `libs/`): hover, completion, signatures, definitions, errors, lenses, `*.test.fg`, snippets, packages, changes on disk, and every export of every standard module (completion, whole signature, doc comment, named import, definition). With `AUDIT=1` it prints the table of what works instead of failing;
- `version`: a `fogu` that says it is 0.8.12 is reported, and not used.

They are not part of `npm test`, which needs no VS Code; there too `FOGU` gives the compiler for the tests that need one.
