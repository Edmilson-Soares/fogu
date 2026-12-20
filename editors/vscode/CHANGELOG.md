# Changelog

## 0.9.0-beta.1.3

For Fôgu 0.9.0-beta.1. A full language server, `fogu lsp`, comes with a later compiler.

- The `fogu` that is used is checked at start (`fogu --version`): its version is in the status bar, its path in the output channel *Fôgu*. A `fogu` older than 0.9, such as a 0.8 first in the `PATH`, is reported with its path and what to do (the setting `fogu.path`, or the order of the `PATH`), and a 0.9 one found elsewhere is offered. Before, such a `fogu` made the extension show nothing: no errors, types, completion or signatures.
- A check without errors was read as an error report (the line `{"types": …}`), and the check failed after storing the types.
- A check that stops at an error keeps the types of the last check for the names it did not reach.
- Locals written after the last check get the type of what is written (`let v: T`, `const v = json.object()`, `const a, err = f()`, `new T()`), followed in the sources; nothing is guessed.
- Completion without a dot has the locals and parameters of the function, with their types.
- Signature help for constructors (`new Task(`) and closures.
- Packages: imports by name are resolved by asking `fogu`, so hover, completion, signatures and definitions work across packages of `fogu_modules/`, `fogu.lock` and `libs/`; relative imports follow the compiler's rule. An import that cannot be resolved is an error on its line.
- Imported files changed on disk check the open files again; changes of `fogu.json` and `fogu.lock` resolve the packages again.
- The paths of the compiler (real paths, `C:\` on Windows) are matched to those of VS Code (`c:\`, links).
- `extern fn` functions are marked as native (C ABI) in their hover.
- After a dot on a value whose type is not known nothing is suggested, instead of every member of every struct of the file and a written list of methods.
- `*.test.fg` files have their own icon, the fg with a ✓ badge, through the language *Fôgu Test*, which has the same grammar, snippets and features.
- Identity v1.3: the icons of `.fg` and `fogu.lock` are the fg mark; `fogu.lock` has a padlock badge.
- Snippets `structm`, `fori`, `while`, `ife`, `importstd`, `testfile`; `fnv` has a return type.
- The keywords `mutable`, `mult` and `unmult` of the next compiler are highlighted and completed.
- Command *Fôgu: Show Output*.

## 0.9.0-beta.1.2

- New icon, from the Fôgu identity v1.2: the fg monogram, a cream f whose lower part is a flame, and a cream g, on a night square.
- The icon of `.fg` files is the head of the new bird.
- Icons for `fogu.json` (the fg symbol) and `fogu.lock` (the head of the bird with a padlock), through the languages *Fôgu Project* and *Fôgu Lock*. Both stay JSON: highlighting, errors, formatting and folding come from VS Code's JSON support, which the extension starts when one of them is opened first.

## 0.9.0-beta.1.1

- The extension of Fôgu 0.9.0-beta.1.
