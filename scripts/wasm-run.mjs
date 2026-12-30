// Runs a program that `fogu build --target wasm32-wasi` made, with the WASI of node.
// usage: node scripts/wasm-run.mjs [--root <folder>] <app.wasm> [args]
// The program sees `folder` as `/`, which is also its current folder; without it, it has no files.
// The code is that of the program, or 134 if the system ended it: it left its memory, or its calls had no more stack.
import { readFileSync } from "node:fs";
import { basename } from "node:path";

// node says that WASI is experimental, in the errors of the program
const warn = process.emitWarning;
process.emitWarning = () => {};
const { WASI } = await import("node:wasi");
process.emitWarning = warn;

const args = process.argv.slice(2);
const preopens = {};
if (args[0] === "--root") {
  preopens["/"] = args[1];
  args.splice(0, 2);
}
if (args.length === 0) {
  console.error("usage: node scripts/wasm-run.mjs [--root <folder>] <app.wasm> [args]");
  process.exit(2);
}
// a folder of this system, which the program does not have
const { TMPDIR, ...env } = process.env;
const wasi = new WASI({ version: "preview1", args: [basename(args[0]), ...args.slice(1)], env, preopens, returnOnExit: true });
const module = await WebAssembly.compile(readFileSync(args[0]));
const instance = await WebAssembly.instantiate(module, wasi.getImportObject());
try {
  process.exitCode = wasi.start(instance);
} catch (e) {
  if (!(e instanceof WebAssembly.RuntimeError || e instanceof RangeError)) throw e;
  console.error(`the program was ended: ${e.message}`);
  process.exitCode = 134;
}
