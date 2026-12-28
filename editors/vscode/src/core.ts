// What does not need VS Code: finding the executable, reading its answer, and the names in a file.
import { accessSync, constants, existsSync, readFileSync, realpathSync, statSync } from 'node:fs'
import { basename, delimiter, dirname, extname, join } from 'node:path'

/** One error, or warning, as `fogu check --json` prints it: lines and UTF-16 columns that start at 1. */
export type Report = { file: string; line: number; column: number; endLine: number; endColumn: number; message: string; note: string | null; severity?: string }

/** The JSON objects that fogu printed, one a line; the other lines are not JSON. */
export function jsonLines(stdout: string): Record<string, unknown>[] {
  const out: Record<string, unknown>[] = []
  for (const line of stdout.split('\n')) {
    if (!line.startsWith('{')) continue
    try {
      const value: unknown = JSON.parse(line)
      if (value && typeof value === 'object' && !Array.isArray(value)) out.push(value as Record<string, unknown>)
    } catch {
      // not JSON
    }
  }
  return out
}

const isReport = (o: Record<string, unknown>) => typeof o.file === 'string' && typeof o.message === 'string' && typeof o.line === 'number'

/** The error of a check: not a warning, and not the line of the types that follows it. */
export function parseReport(stdout: string): Report | undefined {
  return jsonLines(stdout).find((o) => isReport(o) && o.severity !== 'warning') as Report | undefined
}

/** The warnings of a check. */
export function parseWarnings(stdout: string): Report[] {
  return jsonLines(stdout).filter((o) => isReport(o) && o.severity === 'warning') as Report[]
}

function isExecutable(path: string): boolean {
  try {
    accessSync(path, constants.X_OK)
    return statSync(path).isFile()
  } catch {
    return false
  }
}

/** The setting, then the PATH, then ~/.fogu/bin: an application opened from the desktop may not have the shell's PATH. */
export function findFogu(setting: string, env: Record<string, string | undefined> = process.env): string | undefined {
  const home = env.HOME ?? env.USERPROFILE ?? ''
  if (setting) return setting.replace(/^~(?=[\\/])/, home)
  // on Windows the variable is `Path`, and the file fogu.exe
  const path = env.PATH ?? Object.entries(env).find(([name]) => name.toUpperCase() === 'PATH')?.[1]
  const folders = (path ?? '').split(delimiter).filter(Boolean)
  return [...folders, join(env.FOGU_HOME || join(home, '.fogu'), 'bin')].map((f) => join(f, process.platform === 'win32' ? 'fogu.exe' : 'fogu')).find(isExecutable)
}

/** Every `fogu` that could be meant, in the order they are looked for: to say which other one exists. */
export function allFogus(setting: string, env: Record<string, string | undefined> = process.env): string[] {
  const home = env.HOME ?? env.USERPROFILE ?? ''
  const path = env.PATH ?? Object.entries(env).find(([name]) => name.toUpperCase() === 'PATH')?.[1]
  const folders = (path ?? '').split(delimiter).filter(Boolean)
  const found = [...folders, join(env.FOGU_HOME || join(home, '.fogu'), 'bin')].map((f) => join(f, process.platform === 'win32' ? 'fogu.exe' : 'fogu')).filter(isExecutable)
  const first = setting ? [setting.replace(/^~(?=[\\/])/, home)] : []
  return [...first, ...found].filter((f, i, all) => all.findIndex((g) => samePath(f, g)) === i)
}

export type Version = { major: number; minor: number; patch: number; text: string }

/** `fogu 0.9.0-beta.1` -> 0.9.0-beta.1, also `fogu 0.9`: the version after the word fogu, not any number. */
export function parseVersion(output: string): Version | undefined {
  // `fogu 0.9.0-beta.1`; a 0.8 prints the bare `0.8.9`, alone on its first line
  const m = /(?:^|\s)fogu\s+v?(\d+)\.(\d+)(?:\.(\d+))?([-+][\w.+-]*)?(?=\s|$)/im.exec(output) ??
    /^\s*v?(\d+)\.(\d+)(?:\.(\d+))?([-+][\w.+-]*)?\s*$/m.exec(output.trimStart().split('\n')[0] ?? '')
  if (!m) return undefined
  const text = `${m[1]}.${m[2]}${m[3] === undefined ? '' : `.${m[3]}`}${m[4] ?? ''}`
  return { major: Number(m[1]), minor: Number(m[2]), patch: Number(m[3] ?? 0), text }
}

/** Can this version answer `check --json --types` and `modules`, which the extension is built on? */
export const supported = (v: Version | undefined) => !!v && (v.major > 0 || v.minor >= 9)

const reals = new Map<string, string>()

/** The file itself, through links; on Windows, with the case that the disk has. Remembered until `forgetPaths`. */
export function real(path: string): string {
  let found = reals.get(path)
  if (found === undefined) {
    try {
      found = realpathSync.native(path)
    } catch {
      found = path
    }
    if (reals.size > 2000) reals.clear()
    reals.set(path, found)
  }
  return found
}

/** Files may have moved: before each check, and when files change. */
export function forgetPaths(): void {
  reals.clear()
}

const folding = new Map<string, boolean>()

/**
 * Does the volume of `path` ignore case? Asked of the deepest part of it that exists and has a letter: is that
 * name with its case flipped the same file? On macOS a volume usually ignores case, not always (a case-sensitive
 * APFS under /Volumes). Remembered per folder.
 */
function ignoresCase(path: string): boolean {
  if (process.platform === 'win32') return true
  if (process.platform !== 'darwin') return false
  for (let at = path; at !== dirname(at); at = dirname(at)) {
    const name = basename(at)
    if (!/\p{L}/u.test(name) || !existsSync(at)) continue
    let found = folding.get(at)
    if (found === undefined) {
      const flipped = join(dirname(at), name.replace(/\p{L}/u, (c) => (c === c.toLowerCase() ? c.toUpperCase() : c.toLowerCase())))
      try {
        const [a, b] = [statSync(at), statSync(flipped)]
        found = a.dev === b.dev && a.ino === b.ino
      } catch {
        found = false
      }
      if (folding.size > 256) folding.clear()
      folding.set(at, found)
    }
    return found
  }
  return true
}

/**
 * Do both name the same file? The compiler gives real paths (`C:\\…`); VS Code gives `c:\\…`, and links. Names are
 * compared in NFC, as macOS may give them in NFD, and without case only where the disk ignores it; two files
 * that exist are the same if the disk says so.
 */
export function samePath(a: string, b: string): boolean {
  if (a === b) return true
  if (a.startsWith('fogu:') || b.startsWith('fogu:')) return false
  const [x, y] = [real(a).normalize('NFC'), real(b).normalize('NFC')]
  if (x === y) return true
  if (x.toLowerCase() !== y.toLowerCase()) return false
  if (process.platform === 'win32') return true
  try {
    const [s, t] = [statSync(x), statSync(y)]
    return s.dev === t.dev && s.ino === t.ino
  } catch {
    return ignoresCase(x)
  }
}

/** The folder with the fogu.json of the project that has `file`. */
export function projectOf(file: string): string | undefined {
  for (let dir = dirname(file); ; dir = dirname(dir)) {
    if (existsSync(join(dir, 'fogu.json'))) return dir
    if (dir === dirname(dir)) return undefined
  }
}

/** The entry file of the project in `root`. */
export function entryOf(root: string): string {
  let manifest: { entry?: unknown; main?: unknown } = {}
  try {
    manifest = JSON.parse(readFileSync(join(root, 'fogu.json'), 'utf8')) ?? {}
  } catch {
    // it may be half written: `fogu` says what is wrong when it runs
  }
  const entry = [manifest.entry, manifest.main].find((e) => typeof e === 'string')
  if (entry) return join(root, entry as string)
  return ['main.fg', 'index.fg', 'src/main.fg'].map((f) => join(root, f)).find((f) => existsSync(f)) ?? join(root, 'main.fg')
}

/** The same text without comments and the contents of strings, with every character at the same place. */
export const code = remember((text: string): string => {
  const blank = (s: string) => s.replace(/[^\n]/g, ' ')
  return text.replace(/\/\/[^\n]*|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\[^]|[^`\\])*`/g, blank)
})

/** `f`, which remembers its last few answers: the same text is read many times for one request. */
export function remember<T>(f: (text: string) => T, size = 8): (text: string) => T {
  const last = new Map<string, T>()
  return (text) => {
    const known = last.get(text)
    if (known !== undefined) return known
    const value = f(text)
    if (last.size >= size) last.delete(last.keys().next().value!)
    last.set(text, value)
    return value
  }
}

/** The offsets where the lines of a text start. */
const lineStarts = remember((text: string): number[] => {
  const out = [0]
  for (let i = text.indexOf('\n'); i >= 0; i = text.indexOf('\n', i + 1)) out.push(i + 1)
  return out
})

/** The line, from 1, of the offset `at`. */
export function lineAt(text: string, at: number): number {
  const starts = lineStarts(text)
  let [lo, hi] = [0, starts.length - 1]
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1
    if (starts[mid]! <= at) lo = mid
    else hi = mid - 1
  }
  return lo + 1
}

/** The text of line `n`, from 1. */
export function lineText(text: string, n: number): string {
  const starts = lineStarts(text)
  return n < 1 || n > starts.length ? '' : text.slice(starts[n - 1], (starts[n] ?? text.length + 1) - 1)
}

export const isTest = (file: string) => file.endsWith('.test.fg')

export const hasMain = (text: string) => /(^|[\n;}])[ \t]*fn\s+main\s*\(/.test(code(text))

/** Does the file run by itself: with a `main`, or with statements outside functions? */
export function isProgram(text: string): boolean {
  if (hasMain(text)) return true
  let depth = 0
  for (const line of code(text).split('\n')) {
    // a line that begins with a word which declares nothing, or with a call
    if (depth === 0 && /^[ \t]*(?!(?:import|export|extern|shared|struct|interface|fn|let|const|as|from|embed)\b)[\p{L}_][\p{L}\p{N}_.]*[ \t]*(?:\(|[-+*/%]?=(?!=)|<-|[\p{L}_(<!])/u.test(line)) return true
    for (const c of line) depth += '([{'.includes(c) ? 1 : ')]}'.includes(c) ? -1 : 0
  }
  return false
}

export type Kind = 'function' | 'struct' | 'method' | 'field' | 'variable' | 'constant'
/** An `interface` is a 'struct' too: it has members. `start`..`end` is the name; `stop` is where the declaration ends. */
export type Declaration = { name: string; kind: Kind; detail: string; start: number; end: number; stop: number; parent?: string }

const NAME = '[\\p{L}_][\\p{L}\\p{N}_]*'
const DECLARATION = new RegExp(`\\b(fn|struct|interface|let|const)\\s+(${NAME})`, 'uy')
const FIELD = new RegExp(`(${NAME})\\s*(?::|(\\())`, 'uy')

/** The declarations at the top level of a file, and the members of its structs. */
export const declarations = remember(declare)

function declare(text: string): Declaration[] {
  const clean = code(text)
  const out: Declaration[] = []
  const lineFrom = (at: number) => text.slice(at, (text.indexOf('\n', at) + 1 || text.length + 1) - 1).replace(/\s*\{.*$/, '').trim()
  let depth = 0
  let struct: Declaration | undefined
  /** The function whose body is being read, and the depth it was declared at. */
  let open: Declaration | undefined
  let outside = 0
  for (let i = 0; i < clean.length; i++) {
    const c = clean[i]!
    if (c === '{' || c === '(' || c === '[') depth++
    else if (c === '}' || c === ')' || c === ']') {
      depth--
      if (c === '}' && depth === outside && open) {
        open.stop = i + 1
        open = undefined
      }
      if (c === '}' && depth === 0 && struct) {
        struct.stop = i + 1
        struct = undefined
      }
    }
    if (!letter(c) || word(clean[i - 1] ?? '')) continue
    const inside = depth === 1 ? struct : undefined
    if (depth === 0 || inside) {
      DECLARATION.lastIndex = i
      FIELD.lastIndex = i
      const d = DECLARATION.exec(clean)
      const f = !d && inside ? FIELD.exec(clean) : null
      const name = d?.[2] ?? f?.[1]
      if (name) {
        const kind: Kind = !d
          ? f![2] ? 'method' : 'field'
          : d[1] === 'fn' ? (inside ? 'method' : 'function') : d[1] === 'struct' || d[1] === 'interface' ? 'struct' : d[1] === 'const' ? 'constant' : 'variable'
        const start = i + (d ? d[0].length - name.length : 0)
        const end = start + name.length
        const line = clean.indexOf('\n', end)
        const declaration: Declaration = { name, kind, detail: lineFrom(i), start, end, stop: line < 0 ? clean.length : line, parent: inside?.name }
        out.push(declaration)
        if (kind === 'struct') struct = declaration
        if (kind === 'function' || kind === 'method') {
          open = declaration
          outside = depth
        }
        i = end - 1
        continue
      }
    }
    // skip the rest of the word
    while (word(clean[i + 1] ?? '')) i++
  }
  // a function that is not closed, while it is written, goes to the end
  if (open) open.stop = clean.length
  return out
}

/** A letter or `_`; and that, or a digit. Plain ASCII is answered without a regex. */
function letter(c: string): boolean {
  const n = c.charCodeAt(0)
  if (n < 128) return (n >= 97 && n <= 122) || (n >= 65 && n <= 90) || n === 95
  return /[\p{L}_]/u.test(c)
}
function word(c: string): boolean {
  const n = c.charCodeAt(0)
  if (n < 128) return (n >= 97 && n <= 122) || (n >= 65 && n <= 90) || n === 95 || (n >= 48 && n <= 57)
  return c !== '' && /[\p{L}\p{N}_]/u.test(c)
}

export type Import = { path: string; names: Map<string, string>; modules: string[] }

/** `import { a as b } from "./m"`, `import * as m from`, `import m from`: local name -> name in the module. */
export const imports = remember(importsOf)

function importsOf(text: string): Import[] {
  const out: Import[] = []
  for (const m of text.matchAll(/^[ \t]*import\s+([^"'\n]*(?:\{[^}]*\})?[^"'\n]*?)\s*from\s*["']([^"'\n]+)["']/gm)) {
    const [, what = '', path = ''] = m
    const names = new Map<string, string>()
    for (const item of /\{([^}]*)\}/.exec(what)?.[1]?.split(',') ?? []) {
      const [name, alias] = item.trim().split(/\s+as\s+/)
      if (name) names.set(alias ?? name, name)
    }
    const modules = what.replace(/\{[^}]*\}/, '').split(',').map((s) => s.trim().replace(/^\*\s*as\s+/, '')).filter(Boolean)
    out.push({ path, names, modules })
  }
  return out
}

/**
 * The file of `import ... from "./path"`, as the compiler finds it (`resolve` in src/frontend/modules.rs): the
 * path if it is a file or has an extension, or else with `.fg`. Packages are found by asking `fogu`.
 */
export function moduleFile(from: string, path: string): string | undefined {
  if (!/^\.\.?\//.test(path)) return undefined
  const file = join(dirname(from), path)
  const found = isFile(file) || extname(file) ? file : `${file}.fg`
  return isFile(found) ? found : undefined
}

function isFile(path: string): boolean {
  try {
    return statSync(path).isFile()
  } catch {
    return false
  }
}

/** `name` or `@scope/name`, with a file after it or not: a package, as the compiler accepts it (src/driver/project.rs). */
export function isPackageImport(spec: string): boolean {
  if (spec.startsWith('fogu:') || /^\.\.?\//.test(spec) || /["\\\n]/.test(spec) || spec.split('/').includes('..')) return false
  const scope = spec.startsWith('@') ? spec.indexOf('/') + 1 : 0
  const slash = spec.indexOf('/', scope)
  const name = slash < 0 ? spec : spec.slice(0, slash)
  const part = (p: string) => !!p && !/^[.-]/.test(p) && !p.includes('..') && /^[A-Za-z0-9_.-]+$/.test(p)
  const parts = name.startsWith('@') ? name.slice(1).split('/') : ['scope', name]
  return name.length <= 100 && parts.length === 2 && part(parts[0]!) && part(parts[1]!)
}

export const builtins: Record<string, string> = {
  print: 'print(a, b, …) — writes its arguments separated by spaces, then a newline.',
  len: 'len(x) — characters of a string, elements of a list, array or map, values waiting in a channel.',
  typeof: 'typeof(x) — the type of a value, as text.',
  error: 'error("message") — creates an error value; err.message reads it, and nil means success.',
  close: 'close(c) — closes a channel; what is in it can still be received.',
  timeout: 'case <-timeout(d): — in a select: a duration, or milliseconds.',
  int: 'int(x) — converts to int, a 64-bit integer. A text that is not a number ends the program: parseInt gives an error instead.',
  float: 'float(x) — converts to float, with 64 bits. A text that is not a number ends the program: parseFloat gives an error instead.',
  parseInt: 'parseInt(text) — (int, error): the whole text is the number, such as "-42", with no spaces; otherwise an error.',
  parseFloat: 'parseFloat(text) — (float, error): the whole text is a finite number, such as "2.5e-3", with no spaces; otherwise an error.',
  str: 'str(x) — converts to text.',
  String: 'String(x) — converts a number, bool, char or text to an owned text; of a text, a copy. A String has one owner and is freed with it.',
  char: 'char(n) — the character with that code.',
  fg: 'fg f(args) — starts a cooperative task.',
}
export const keywords = ['fn', 'let', 'const', 'if', 'else', 'for', 'in', 'while', 'loop', 'break', 'continue', 'return', 'struct', 'new', 'self',
  'fg', 'select', 'case', 'default', 'match', 'defer', 'interface', 'embed', 'is', 'chan', 'import', 'export', 'from', 'as', 'extern', 'unsafe', 'nil', 'true', 'false']
// the names of named_type in the compiler's check.rs, but those that are also built-in functions (int, float, str, String, char, error)
export const types = ['any', 'duration', 'bool', 'list', 'map', 'i8', 'i16', 'i32', 'i64', 'int8', 'int16', 'int32', 'int64', 'u8', 'u16', 'u32', 'u64',
  'uint8', 'uint16', 'uint32', 'uint64', 'byte', 'usize', 'isize', 'float64', 'float32', 'bytes']
