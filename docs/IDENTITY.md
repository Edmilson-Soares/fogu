# Fogu: identity

Visual identity v1.2.

| | |
|---|---|
| Name | Fogu, from "Fôgu": fire, in Forro, the creole of São Tomé and Príncipe. Written Fôgu where it is a name (site, docs, editor); `fogu` in commands and files |
| Category | Programming Language & Compiler |
| Tagline | One language. Compiled to native code. |
| Extension | `.fg` |
| CLI | `fogu` |
| Components | Fogu Compiler, Fogu Runtime, Fogu CLI, Fogu Docs |
| Colors | See [Palette](#palette) |
| Typography | Space Grotesk (headings), Inter (interface), JetBrains Mono (code) |
| Symbol | The conóbia, the São Tomé malachite kingfisher (Corythornis cristatus thomensis), geometric |
| Monogram | fg: an f of fire and a cream g, for the tools |
| Narrative | "Born in São Tomé. Built for the World." |

Everything in the project is written in English. What is published only says what is implemented.

## The principle

The conóbia represents the language; fg identifies the tools. Programs built by Fôgu use the conóbia by default and may set their own icon.

## Elements

| Element | What it is | Where | File |
|---|---|---|---|
| Logo | The conóbia and the word "Fôgu" side by side | site, docs, presentations | `logo/fogu-logo.svg` (dark backgrounds), `logo/fogu-logo-light.svg` (light backgrounds), and their PNGs |
| Extension icon | fg on a dark blue rounded square, no outline, no text | the VS Code extension | `extension/fogu-extension.svg`, `.png` (256 px; `editors/vscode/images/icon.png` is a copy) |
| Toolchain icon | fg on a dark blue rounded square with an orange rim | the `fogu` executable, installers, official distributions | `toolchain/fogu-toolchain.svg`, `.png`, `.ico`, `.icns` |
| Application icon | The conóbia, simplified (two crest bars, no feet), on a dark blue rounded square, no text | programs built by Fôgu whose project sets no icon | `application/fogu-app.svg`, `.png`, `.ico`, `.icns` |
| File icon of `.fg` | The conóbia, no background | `.fg` files in VS Code | `editors/vscode/images/file.svg` |
| File icon of `fogu.json` | fg on its dark blue tile | `fogu.json` in VS Code | `file-icons/fogu-json.svg` |
| File icon of `fogu.lock` | The conóbia with an orange padlock, never fg | `fogu.lock` in VS Code | `file-icons/fogu-lock.svg` |

The files are in `assets/branding/fogu/`, except the `.fg` icon, which lives only in the extension.

The extension icon and the toolchain icon are the same monogram: the orange rim is what tells the tools that build and run programs from the editor extension. The `fogu.json` icon is the monogram too, because the manifest is what the tools read; `fogu.lock` keeps the conóbia, with a padlock, so the two files are told apart at a glance in a file list.

The application and toolchain icons are assets here. Putting them into executables (the `fogu` binary, and programs built without an icon of their own) is work of the compiler, in another branch.

## Palette

| Name | Hex | Use |
|---|---|---|
| Night | `#0B0D18` | background of every icon square and tile; the word "Fôgu" on light backgrounds |
| Cream | `#FFF1DC` | the g of the monogram; the word "Fôgu" on dark backgrounds |
| Fire | `#FF8A00` | the top of the f, the circumflex of "Fôgu", the toolchain rim, the padlock of `fogu.lock` |
| Ember | `#FF5A1F` | the base of the f and of the rim: Fire fades into Ember |
| Conóbia back | `#1B358A`, crown `#1E3A9A` | back, tail and crown of the bird |
| Conóbia crest | `#3FB4DC` | the bars of the crest |
| Conóbia breast | `#B8622A` | head and breast |
| Conóbia throat | `#F5F0E6` | throat |
| Conóbia bill | `#E8622A` | bill and feet |
| Conóbia eye | `#0D1222` | eye |

The site's colors stay: kingfisher blue `#2443A8` on `#F7F8FA` (light) and `#5B86F7` on `#0A0C10` (dark), rufous `#A4521C` / `#E8945A`, turquoise `#3FB4DC`.

Why these:

- The bird keeps the colors of the drawing of the site (`logo.svg`), which are the species': blue back and crown, turquoise crest bars, rufous breast, white throat, orange-red bill. They are not changed to fit the fire.
- Orange is the fire, so it is the accent of the tools, not of the bird. Fire and Ember come from the proposal of v1.2; Ember is the bill of the conóbia (`#E8622A`) made brighter, so the f of fire and the bird's bill read as the same family.
- Night is the very dark blue of the proposal. It is one step from the site's dark background, `#0A0C10`, with a little more blue, so an icon square reads as dark blue and not as black next to other icons in a dock or a taskbar. Pages keep `#0A0C10`.
- Cream is used for letters, not white, so the monogram is warm next to the fire; it is close to the bird's throat, `#F5F0E6`.

## Rules

- No icon depends on text to be recognised: the monogram is two letters drawn as shapes, and the logo is the only element with the name in it.
- Every icon is checked at 16, 32 and 256 px. At 16 px the monogram is still an orange f and a cream g; the toolchain rim is about one pixel; the conóbia is still a bird with an orange bill.
- The word "Fôgu" in the logo is drawn with strokes, not set in a font, so it needs no font installed. Where the name is typeset, it uses Space Grotesk.
- The conóbia is not redrawn: its geometry is that of the site's `logo.svg`. The simplified one drops crest bars and feet, nothing else.
- fg is never used for `fogu.lock` or for programs built by Fôgu.

## Files

`scripts/branding.sh` makes every PNG, ICO and ICNS from the SVGs, and copies the icon and the file icons into `editors/vscode/images`. It installs the rasteriser, `@resvg/resvg-js` 2.6.2, in a temporary folder, and writes the ICO (PNG entries of 16, 24, 32, 48, 64, 128 and 256 px) and ICNS (ARGB entries of 16 and 32 px, PNG entries up to 1024 px, as `iconutil` writes them) itself, so the output is the same on any system. Each PNG names the tool in a `Software` text chunk. The SVGs are the sources: change them and run the script.

## The names before

The project began as Nox and was then called BÊ, up to version 0.5.0-beta.4. On 2026-12-16 it became Fogu, from version 0.9.0: it continues Fogu 0.8, which was dynamic and interpreted, with the architecture of this compiler. The change of name changed neither the architecture nor the semantics.

| BÊ | Fogu |
|---|---|
| `be` | `fogu` |
| `.bex` files | `.fg` |
| `be f()` (launch a task) | `fg f()` |
| `"be:std"` | `"fogu:std"` |
| `be.toml`, `be.lock` | `fogu.json`, `fogu.lock` |
| `BE_CORES` and the other variables | `FOGU_CORES` |
| `~/.be` | `~/.fogu` |

There are no aliases. `docs/M4_manifesto.sha256` was left as it was, because it is a record of the past.
