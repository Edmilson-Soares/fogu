# Changelog

## 0.9.3

- The extension is the one of 0.9.2, with the version of the Fôgu it is published with. With Fôgu 0.9.3, `fogu check` in the terminal shows the first error of each function; the editor still shows the first one of the file.

## 0.9.2

- *Format Document* gives a file the layout of `fogu fmt`. A file with an error stays as it is.
- The new forms of Fôgu 0.9.2 are coloured and completed: `match`, `defer`, `interface`, `embed`, `any`, durations and the operators of bits. A parameter with an interface shows only what the interface has, and a struct with `embed` shows also what it receives.
- A file that is a program without `main` runs alone, as one with `main`.
- Snippets: `match`, `defer`, `interface`.

## 0.9.1

- The extension has the same version as the Fôgu it is published with. There are no versions of the extension alone: a correction of it comes in the next version of Fôgu. It works with every `fogu` from 0.9 on.
- The `.vsix` of a release is in its `SHA256SUMS`, and is installed in a VS Code and tried before it is published.

## 0.9.0-beta.1.3

For Fôgu 0.9.0-beta.1. A full language server, `fogu lsp`, comes with a later compiler.

- The `fogu` that is used is checked at start (`fogu --version`): its version is in the status bar, its path in the output channel *Fôgu*. A `fogu` older than 0.9, such as a 0.8 first in the `PATH` (0.8 prints only its version number, `0.8.9`), is reported with its path and what to do (the setting `fogu.path`, or the order of the `PATH`), and a 0.9 one found elsewhere is offered. Before, such a `fogu` made the extension show nothing: no errors, types, completion or signatures.
- A check without errors was read as an error report (the line `{"types": …}`), and the check failed after storing the types.
- A check that stops at an error gives the types of what it checked before the error; only those are used, and no type of an earlier check. After an edit, with `fogu.check` `type`, the lines from the first change on have no types of the compiler until the next check returns, the lines above keep theirs (for that one check, one that depends on a declaration below that was edited can be wrong), and completion is marked incomplete meanwhile, except when no check will come (no fogu that can check, an untitled file, `save` or `off`); with `save`, those of the last check are kept for the lines that did not change, and a hover says *(from the last check)*. For the other names, the type of what is written, followed in the sources as they are now (also a parameter with its written type, `&` and `&mut` kept, a closure `fn(n: int): int`, and the variable of `for t in list`; not yet that of a range, a map, its keys, a channel, nor `for i, t in`), or none.
- Ready for a later compiler (beta.1 prints none): a warning (`"severity": "warning"`) is shown as a warning; it is not taken as the error of a check, and does not make a package unresolved.
- Checks: a new check stops the one running for the same file, and the extension stops its checks when VS Code closes it.
- Locals written after the last check get the type of what is written (`let v: T`, `const v = json.object()`, `const a, err = f()`, `new T()`), followed in the sources; nothing is guessed.
- Completion without a dot has the locals and parameters of the function, closest first, with the types of the compiler; the type of a local the compiler has not seen is worked out only for the items that are shown. It reads only the function being written, and stays fast in a file of 10,000 lines. Word-based suggestions are off for Fôgu files (`editor.wordBasedSuggestions`), so after a dot there are only members.
- A local is not typed by a local of the same name in another function, nor a name of the top level by such a local.
- Members of lists include `clone()` and `sort(f)`; arrays (`[T; n]`) have no `push` or `pop`; maps have `clone()`.
- Signature help for constructors (`new Task(`) and closures.
- Packages: imports by name are resolved by asking `fogu`, so hover, completion, signatures and definitions work across packages of `fogu_modules/`, `fogu.lock` and `libs/`; relative imports follow the compiler's rule. A package with an error in it is still found. A package that was not found, also one with a syntax error, is asked for again when `fogu.json`, `fogu.lock`, a file under `libs/` or `fogu_modules/` (edited, saved or changed on disk), a file of a watched package, or the settings change, not on every keystroke; a change of a file of a package, also outside the workspace, resolves it again and checks the open files.
- Imported files changed on disk check the open files again; changes of `fogu.json` and `fogu.lock` resolve the packages again.
- The paths of the compiler (real paths, `C:\` on Windows) are matched to those of VS Code (`c:\`, links).
- `extern fn` functions are marked as native (C ABI) in their hover.
- After a dot on a value whose type is not known nothing is suggested, instead of every member of every struct of the file and a written list of methods.
- `*.test.fg` files have their own icon, the fg with a ✓ badge, through the language *Fôgu Test*, which has the same grammar, snippets and features.
- Identity v1.3: the icons of `.fg`, `fogu.json` and `fogu.lock` are the fg mark; `fogu.lock` has a round badge with a closed padlock and `fogu.json` a square badge with `{}`; the badges are drawn for 16 px.
- An untrusted workspace shows *Fôgu: restricted* in the status bar. *Use 0.9.x* writes `fogu.path` where it was set (workspace or user settings).
- Snippets `structm`, `fori`, `while`, `ife`, `importstd`, `testfile`; `fnv` has a return type.
- Command *Fôgu: Show Output*.

## 0.9.0-beta.1.2

- New icon, from the Fôgu identity v1.2: the fg monogram, a cream f whose lower part is a flame, and a cream g, on a night square.
- The icon of `.fg` files is the head of the new bird.
- Icons for `fogu.json` (the fg symbol) and `fogu.lock` (the head of the bird with a padlock), through the languages *Fôgu Project* and *Fôgu Lock*. Both stay JSON: highlighting, errors, formatting and folding come from VS Code's JSON support, which the extension starts when one of them is opened first.

## 0.9.0-beta.1.1

- The extension of Fôgu 0.9.0-beta.1.
