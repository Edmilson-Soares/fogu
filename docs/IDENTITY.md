# Fogu: identity

Visual identity v1.3.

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
| Symbol | The conóbia, the bird of São Tomé, as the owner drew it for the brand: orange crest, black cap and back, cream breast, orange wing, long orange-red tail, on a cream branch |
| Monogram | fg: an f of cream that becomes fire, and a cream g, for the tools |
| Narrative | "Born in São Tomé. Built for the World." |

Everything in the project is written in English. What is published only says what is implemented.

## The principle

The conóbia represents the language; fg identifies the tools and the files. Programs built by Fôgu use the conóbia by default and may set their own icon.

**File icons = the fg mark (+ a badge); the conóbia = executables and the application icon only.**

## Elements

All the drawings follow the owner's proposal of v1.2 (the image of the bird with "Fôgu" and of the fg square). Their paths were traced from that image (contours of its colour areas, simplified and smoothed), not drawn anew: the bird, the word "Fôgu" and the monogram have its shapes and proportions.

| Element | What it is | Where | File |
|---|---|---|---|
| Logo | The bird above the word "Fôgu", as in the proposal | site, docs, presentations | `logo/fogu-logo.svg` (dark backgrounds), `logo/fogu-logo-light.svg` (light backgrounds) |
| Horizontal logo | The bird, and the word on its right | headers | `logo/fogu-logo-horizontal.svg`, `logo/fogu-logo-horizontal-light.svg` |
| Mark | The bird on its branch, no text | next to the name where it is typeset | `logo/fogu-mark.svg` |
| Extension icon | fg on a night rounded square, no outline, no text | the VS Code extension | `extension/fogu-extension.svg`, `.png` (256 px; `editors/vscode/images/icon.png` is a copy) |
| Toolchain icon | The same fg with a thin orange rim inside the edge of the square | the `fogu` executable, installers, official distributions | `toolchain/fogu-toolchain.svg`, `.png`, `.ico`, `.icns` |
| Application icon | The bird alone on a night rounded square; at 16 to 32 px, its head (`fogu-app-small.svg`) | programs built by Fôgu whose project sets no icon | `application/fogu-app.svg`, `fogu-app-small.svg`, `.png`, `.ico`, `.icns` |
| File icon of `.fg` | fg on its night rounded square, as in the extension icon | `.fg` files in VS Code | `file-icons/fogu-fg.svg` (`editors/vscode/images/file.svg` is a copy) |
| File icon of `.test.fg` | The fg, smaller in the top left, and the round badge with a bold cream ✓ | `*.test.fg` files in VS Code | `file-icons/fogu-test.svg` (`editors/vscode/images/fogu-test.svg` is a copy) |
| File icon of `fogu.json` | The fg, smaller in the top left, and a square badge with cream braces `{}` | `fogu.json` in VS Code | `file-icons/fogu-json.svg` |
| File icon of `fogu.lock` | The fg, smaller in the top left, and the round badge with a closed cream padlock | `fogu.lock` in VS Code | `file-icons/fogu-lock.svg` |

The badges are drawn for 16 px first, the size at which VS Code shows file icons; one pixel there is 32 units of the 512 px canvas. The round badge of `.test.fg` and `fogu.lock` is an orange disc (Orange to Orange-red, top to bottom) of radius 136 centred at (344, 344), cut out of the tile by a Night ring 16 wide that stays inside the tile; `fogu.json` has instead an orange rounded square of 224 from (244, 244), with the same ring, so that it is told apart by its shape too. The fg beside them is at 0.46 of its size in the extension icon, centred at (160, 160). Each badge has one heavy cream sign without inner detail: a ✓ of strokes 60 wide; a closed padlock, a body of 176 × 112 with no keyhole under a shackle of strokes 36 wide around a hole of 60; braces `{ }` of strokes 36 wide, 120 apart. At 16 px (rendered and looked at, at 1x and at 8x): the disc is about 8.5 px across; the ✓ is a cream V; the padlock is a cream block with its shackle and a one-pixel hole above it; the square badge has two cream vertical strokes, the braces, which at that size read as bars rather than as `{}` — the shape of the badge tells it apart. No file icon has a word: "TEST" would not be legible at 16 px.

The files are in `assets/branding/fogu/`. The logos, the mark, the extension, application and toolchain icons have a PNG of the same name; the file icons and `fogu-app-small.svg` (used only inside the ICO and ICNS) have none.

v1.3 (2026-12-20) changed only the file icons: in v1.2 `.fg` and `fogu.lock` had the head of the bird; `.test.fg` is new.

The extension icon and the toolchain icon are the same monogram: the orange rim is what tells the tools that build and run programs from the editor extension. The file icons are the monogram too; `.test.fg`, `fogu.lock` and `fogu.json` add the badge, so the files are told apart at a glance in a file list.

The application and toolchain icons are assets here. Putting them into executables (the `fogu` binary, and programs built without an icon of their own) is done by the compiler: `build.rs` for `fogu`, `src/driver/app.rs` for the programs (`docs/PACKAGES.md`, "app").

## Palette

| Name | Hex | Use |
|---|---|---|
| Night | `#0B0D18` | background of every icon square and tile; the word "Fôgu" on light backgrounds |
| Cream | `#FFF1DC` | breast, throat and branch of the bird; the top and crossbar of the f, the g; the word "Fôgu" on dark backgrounds |
| Orange | `#FF8A00` | crest, the top of the wing and of the tail, the top of the flame of the f, the top of the toolchain rim, the padlock |
| Orange-red | `#FF5A1F` | where the orange fades to: the end of the wing and of the tail, the base of the flame, the bottom of the rim |
| Black | `#05060A` | cap and back of the bird |
| Slate | `#6B7A99` | bill and eye ring |

These are the colours of the proposal, measured on it: its background is about `#090F1F`, its cream `#FCEDD7`, its orange from `#FE9908` to `#FC5E06`, its bill `#7E8EB4`. Night, Cream, Orange and Orange-red are the values of the brief, which those measures round to.

- The bird is the brand's stylised conóbia, in the colours of the brand, not of the species: fire on the bird is the name of the language.
- The black of the cap and back is next to Night, as in the proposal: on a dark background the bird reads by its crest, breast, wing and tail, and the eye. On light backgrounds the black shows, and the cream shapes get a thin Night edge so they do not disappear.
- Night is the very dark blue of the proposal. The site's dark background, `#0A0C10`, is one step from it.
- Cream is used for letters, not white, so the monogram is warm next to the fire.

## Rules

- No icon depends on text to be recognised: the monogram is two letters drawn as shapes, and the logos are the only elements with the name in them.
- Every icon is checked at 16, 32 and 256 px, on dark and light. At 16 px the monogram is still a cream and orange f and a cream g; the toolchain rim is a faint orange frame; the application icon uses the head of the bird, which keeps the orange crest, the eye, the cream throat and the slate bill. In those small drawings the bill is thicker and the eye is a cream dot, so they survive 16 px.
- The word "Fôgu" is drawn as paths, not set in a font, so it needs no font installed. Where the name is typeset, it uses Space Grotesk.
- File icons have only the fg mark, with the badge where one is needed; the conóbia is never a file icon. fg is never the icon of a program built by Fôgu.
- On macOS the icons keep the margin of the system's icon grid: the square is 824 of 1024 px in the ICNS. The PNG and ICO keep the fuller square (480 of 512), as Windows and Linux icons do.

## Files

`scripts/branding.sh` makes every PNG, ICO and ICNS from the SVGs, and copies the extension icon and the file icons into `editors/vscode/images`. It needs Node 22.2 or later, and installs the rasteriser, `@resvg/resvg-js` 2.6.2, in a temporary folder, never globally. It writes the ICO (PNG entries of 16, 24, 32, 48, 64, 128 and 256 px) and the ICNS (ARGB entries of 16 and 32 px and PNG entries up to 1024 px, as `iconutil` writes them) itself, so the output is the same on any system. An icon with a `-small.svg` drawing uses it for 16 to 32 px. Each PNG names the tool in a `Software` text chunk. The SVGs are the sources: change them and run the script.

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
