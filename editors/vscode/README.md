# Fogu for Visual Studio Code

Support for `.fg` files:

- highlighting, also in the code blocks of Markdown (` ```fogu `);
- errors while typing, from `fogu check`;
- **Run** above `fn main`, in the title of the editor and in the command palette; **Run Test** above each test of a `*.test.fg` file; also *Run All Tests*, *Build Executable*, *Build Executable and Run*, *New Project*, *Add Package* and *Install Packages*;
- types: what can come after a dot, also in `std.io.fs.`, `f()?.` and `text.split(",")[0].`; the type of a variable, the declaration and the comment of a function, and its arguments while they are written;
- go to definition, also inside the standard modules; outline and snippets.

It needs `fogu`: from the `PATH`, from `~/.fogu/bin/fogu`, or from the setting `fogu.path`. `fogu.check` chooses when to look for errors: `type`, `save` or `off`. The compiler stops at the first error, so each file shows one at a time.

## Build and install

```sh
npm ci
npm run package
code --install-extension fogu-lang.vsix
```

The types come from `fogu check --types` and `fogu modules`, so they are those of the installed version: with a `fogu` older than 0.5.0-beta.3 there is only what is in the text of the files.
