# Fôgu for Visual Studio Code

Support for `.fg` files, built on the compiler: what it shows comes from `fogu check --json --types`, from `fogu modules` (the source of the standard modules) and from the source files themselves. This version works with **Fôgu 0.9.0-beta.1**. A full language server, `fogu lsp`, comes with a later compiler.

## What works

- Highlighting, also in the code blocks of Markdown (` ```fogu `).
- Errors while typing, before saving, from `fogu check`: also in a file that does not compile yet, and in an imported file (the error is shown in that file). An `import` that cannot be resolved is an error on its line.
- Hover: the type of locals, parameters, fields and closures (`double: fn(int): int`); the declaration and doc comment of the functions, methods, structs and constants of this file, of other files, of packages and of every standard module. `extern fn` functions are marked as native (C ABI).
- Completion after a dot: modules (`fs.`, `http.`, `std.io.fs.`); structs of this file, of other files, of packages and of the standard modules; values returned by functions (`http.server()` gives a `Server`, so `app.` lists `get`, `listen`, …); text, lists, maps and errors; chains (`f()?.`, `text.split(",")[0].`).
- Completion without a dot: the locals and parameters of the function, closest first, with their types; the names of the file and of its imports; keywords and built-ins. Word-based suggestions are off for Fôgu files (`editor.wordBasedSuggestions`), so a list has only names that the extension knows.
- Signature help for functions, methods, constructors (`new Task(`) and closures, with the parameter being written.
- Go to definition into other files, packages (found as the compiler finds them: `fogu_modules/`, `fogu.lock`, `libs/`, the global packages) and the standard modules.
- **Run** above `fn main`, in the title of the editor and in the command palette; **Run Test** above each `test_` function of a `*.test.fg` file; also *Run All Tests*, *Build Executable*, *Build Executable and Run*, *New Project*, *Add Package*, *Install Packages* and *Show Output*.
- *Format Document*, with `fogu fmt` (Fôgu 0.9.2 or later).
- Outline, and snippets: `main`, `fn`, `fnv` (closure), `fne` (with an error), `struct`, `structm` (with a method), `for`, `fori`, `while`, `if`, `ife`, `err`, `import`, `importstd`, `test`, `testfile`, `select`.
- When an imported file changes, in the editor or on disk, the open files that import it are checked again; when `fogu.json` or `fogu.lock` change, packages are resolved again.
- Icons, all with the fg mark: `.fg`; `*.test.fg`, with a ✓ badge; `fogu.json`, with a square `{}` badge; `fogu.lock`, with a padlock badge.

## What compiler 0.9.1 does not give, so the extension does not show it

These come with `fogu lsp`:

- Types after the first error: the compiler gives the types of what it checked before it, and the extension uses only those: it keeps no type of an earlier check, as what that type came from may have changed. After an edit, with `fogu.check` set to `type`, the lines from the first changed one on have no types of the compiler until the next check comes back (some 300 ms), as a type of before the edit may be wrong there; the lines above keep theirs, and a completion is marked incomplete, so VS Code asks again as you type. A type of a line above can still be wrong for that one check when it depends on a declaration below that was edited (`let x = f()` above `fn f(): int` changed to `str`, a constant or a function declared further down); the next check corrects it; with `save`, the types of the last check are kept for the lines that did not change, moved with them, and a hover on such a type says *(from the last check)*: it may be wrong until the file is saved. For the rest it follows what is written (`let v: T`, `let n = 1`, `const v = json.object()`, `new T()`), with the sources as they are now; where it cannot follow, it shows nothing.
- After a dot on a value whose type is not known, nothing is suggested.
- One error at a time: the compiler stops at the first.
- Find all references, rename, auto-import, code actions, semantic highlighting.
- Enums, generics and `match`: they are not in the language yet.

Ready for a later compiler: 0.9.1 prints no warnings, but a check line with `"severity": "warning"` is shown as a warning, not as the error of the check, and does not make a package unresolved.

What the extension writes itself, because no Fôgu source or compiler output has it:

- the descriptions of the built-ins: `print`, `len`, `typeof`, `error`, `close`, `timeout`, `int`, `float`, `str`, `String`, `char`, `fg`;
- the methods that the compiler implements itself, with these signatures and docs: of lists, `push(x)` "Adds at the end.", `pop()` "Removes the last element and gives it.", `len(): int`, `contains(x): bool`, `clone()` "A copy." (arrays have no `push` or `pop`); of maps, `has(key): bool`, `get(key, default)` "The value, or `default` if the key is not there.", `remove(key): bool` "Was it there?", `keys()` and `values()` "A list, in insertion order.", `len(): int`, `clone()` "A copy."; of text, `len(): int` "The number of characters."; of errors, the field `message: str`;
- the list of keywords, and of the names of the built-in types: `bool`, `list`, `map`, `i8` … `i64`, `int8` … `int64`, `u8` … `u64`, `uint8` … `uint64`, `byte`, `usize`, `isize`, `float64`, `float32`, `bytes` (with `int`, `float`, `str`, `String`, `char` and `error`, which are built-in functions too);
- the sentence that marks an `extern fn` as native: "Native function (C ABI): declared in Fôgu, defined in a linked library.";
- forms derived from the sources: the methods of text and lists come from the functions of the prelude (`text_upper(s: str): String` is shown as `upper(): String`, `list_slice_to` as `slice(from, to)`, `list_sort_by` as `sort(f)`); a constructor is shown as `new Name(…)`, from the `new` method of the struct; an imported module as `module "path"`, with the first comment of its file;
- the types of literals, for a local the compiler has not seen yet: `int`, `float`, `str`, `bool`.

## It needs fogu 0.9

It uses `fogu` from the setting `fogu.path`, or else from the `PATH`, or else `~/.fogu/bin/fogu`. At start it runs `fogu --version`: the status bar shows the version, and the output channel *Fôgu* the path. A `fogu` older than 0.9 (for example a 0.8 that comes first in the `PATH`) cannot check files while they are typed: the extension says so, with the path it found and what to do, and offers a 0.9 one if it finds one. By hand: set `fogu.path` to the 0.9 executable (`~/.fogu/bin/fogu`; on Windows `%USERPROFILE%\.fogu\bin\fogu.exe`), or put its folder before the other one in the `PATH` and restart VS Code.

`fogu.check` chooses when to look for errors: `type`, `save` or `off`.

Completion without a dot reads the locals up from the cursor within 50 ms, and then gives the names it has without their types. The budget covers that reading only: the passes over the whole file (comments and strings, declarations) are not in it, and are done once for each version of a file.

`*.test.fg` files open as the language *Fôgu Test* only so that they have their own icon: they have the same grammar, snippets and features as `.fg`. `fogu.json` and `fogu.lock` open as the languages *Fôgu Project* and *Fôgu Lock*, which give them their icons. They are still JSON: the same colours, and VS Code's JSON support checks, formats and folds them; the extension starts that support itself, because VS Code only starts it for a `json` or `jsonc` file. Settings under `[json]` and extensions that only look at the language `json` do not apply to them; `"files.associations": { "fogu.json": "json", "fogu.lock": "json" }` gives back plain JSON, without the icons. The icons show with the default icon theme (Seti); an icon theme that has its own icon for these names, or for `.json` and `.lock` files, shows its own.

## Install

The extension is not in the Marketplace. Download the `.vsix` from the [site](https://fogu.vercel.app/download) or from the [releases](https://github.com/Edmilson-Soares/fogu/releases), then:

```sh
code --install-extension fogu-lang.vsix
```

Or, in VS Code: **Extensions** → **…** (Views and More Actions) → **Install from VSIX...**, and choose the file. A newer `.vsix` installs over the old one.

Its version is that of the Fôgu it is published with. It works with every `fogu` from 0.9 on: that minimum only goes up when the extension uses something that an older compiler does not have.

## Build

```sh
npm ci
npm run package
code --install-extension fogu-lang.vsix
```

`test/e2e/run.sh`, after `npm run build`, opens VS Code itself (`CODE`, by default the macOS app) with its own settings and extensions, and `FOGU` as `fogu.path`:

- `json`: `fogu.json` and `fogu.lock` get JSON errors, outline and formatting;
- `features`: on `test/e2e/project` (two files, a test file, and a package in `libs/`): hover, completion, signatures, definitions, errors, lenses, `*.test.fg`, snippets, packages, changes on disk, and every export of every standard module (completion, whole signature, doc comment, named import, definition). With `AUDIT=1` it prints the table of what works instead of failing;
- `version`: a `fogu` that says it is 0.8.12 is reported, and not used;
- `installed`: with `VSIX`, a packaged `.vsix` is installed as a person would, and that one is tried, not the folder of the sources;
- `warning`: a `fogu` 0.9 whose checks also print a warning: it is shown as a warning, and a package is still found.

Each test writes its result to a file; VS Code is stopped by its pid if it has not quit 20 seconds later (`QUIT`), or after 900 seconds (`LIMIT`), and `run.sh` goes on to the next test. The e2e settings turn off updates, telemetry and the welcome page.

They are not part of `npm test`, which needs no VS Code; there too `FOGU` gives the compiler for the tests that need one.
