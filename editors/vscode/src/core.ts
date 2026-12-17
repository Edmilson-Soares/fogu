// What does not need VS Code: finding the executable, reading its answer, and the names in a file.
import { accessSync, constants, existsSync, readFileSync, statSync } from 'node:fs'
import { delimiter, dirname, join } from 'node:path'

/**
 * One error or warning, as `fogu check --json` prints it, one per line: lines and UTF-16 columns that start at 1.
 * The error comes first; `severity` is missing in compilers before warnings existed, and then it is an error.
 */
export type Report = {
  file: string
  line: number
  column: number
  endLine: number
  endColumn: number
  message: string
  note: string | null
  severity?: 'error' | 'warning'
}

function reports(stdout: string): Report[] {
  return stdout
    .split('\n')
    .filter((l) => l.startsWith('{"file"'))
    .map((l) => JSON.parse(l) as Report)
}

/** The error, if there is one. */
export function parseReport(stdout: string): Report | undefined {
  return reports(stdout).find((r) => r.severity !== 'warning')
}

/** The warnings, in the order of the text. */
export function parseWarnings(stdout: string): Report[] {
  return reports(stdout).filter((r) => r.severity === 'warning')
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
export function code(text: string): string {
  const blank = (s: string) => s.replace(/[^\n]/g, ' ')
  return text.replace(/\/\/[^\n]*|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\[^]|[^`\\])*`/g, blank)
}

export const isTest = (file: string) => file.endsWith('.test.fg')

export const hasMain = (text: string) => /(^|[\n;}])[ \t]*fn\s+main\s*\(/.test(code(text))

export type Kind = 'function' | 'struct' | 'method' | 'field' | 'variable' | 'constant'
/** `start`..`end` is the name; `stop` is where the declaration ends. */
export type Declaration = { name: string; kind: Kind; detail: string; start: number; end: number; stop: number; parent?: string }

const NAME = '[\\p{L}_][\\p{L}\\p{N}_]*'
const DECLARATION = new RegExp(`\\b(fn|struct|let|const)\\s+(${NAME})`, 'uy')
const FIELD = new RegExp(`(${NAME})\\s*(?::|(\\())`, 'uy')

/** The declarations at the top level of a file, and the members of its structs. */
export function declarations(text: string): Declaration[] {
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
    if (!/[\p{L}_]/u.test(c) || /[\p{L}\p{N}_]/u.test(clean[i - 1] ?? '')) continue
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
          : d[1] === 'fn' ? (inside ? 'method' : 'function') : d[1] === 'struct' ? 'struct' : d[1] === 'const' ? 'constant' : 'variable'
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
    while (/[\p{L}\p{N}_]/u.test(clean[i + 1] ?? '')) i++
  }
  return out
}

export type Import = { path: string; names: Map<string, string>; modules: string[] }

/** `import { a as b } from "./m"`, `import * as m from`, `import m from`: local name -> name in the module. */
export function imports(text: string): Import[] {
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

/** The file of `import ... from "./path"`. Packages are in the store of `fogu`: they are not followed. */
export function moduleFile(from: string, path: string): string | undefined {
  if (!/^\.\.?\//.test(path)) return undefined
  const file = join(dirname(from), path)
  return [file, `${file}.fg`].find((f) => existsSync(f) && statSync(f).isFile())
}

export const builtins: Record<string, string> = {
  print: 'print(a, b, …) — writes its arguments separated by spaces, then a newline.',
  len: 'len(x) — characters of a string, elements of a list, array or map, values waiting in a channel.',
  typeof: 'typeof(x) — the type of a value, as text.',
  error: 'error("message") — creates an error value; err.message reads it, and nil means success.',
  close: 'close(c) — closes a channel; what is in it can still be received.',
  timeout: 'case <-timeout(d): — in a select: a duration, or milliseconds.',
  int: 'int(x) — converts to int, a 64-bit integer.',
  float: 'float(x) — converts to float, with 64 bits.',
  str: 'str(x) — converts to text.',
  String: 'String(x) — an owned copy of a text. A String has one owner and is freed with it.',
  char: 'char(n) — the character with that code.',
  fg: 'fg f(args) — starts a cooperative task.',
}
export const keywords = ['fn', 'let', 'const', 'if', 'else', 'for', 'in', 'while', 'loop', 'break', 'continue', 'return', 'struct', 'new', 'self',
  'fg', 'select', 'case', 'default', 'chan', 'import', 'export', 'from', 'as', 'extern', 'unsafe', 'nil', 'true', 'false']
export const types = ['bool', 'list', 'map', 'i8', 'i16', 'i32', 'i64', 'u8', 'u16', 'u32', 'u64', 'usize', 'isize', 'float32']
export const methods: Record<string, string> = {
  push: 'list.push(x) — adds at the end.',
  pop: 'list.pop() — removes the last element and gives it.',
  contains: 'list.contains(x)',
  has: 'map.has(key)',
  get: 'map.get(key, default)',
  remove: 'map.remove(key)',
  keys: 'map.keys() — a list, in insertion order.',
  values: 'map.values() — a list, in insertion order.',
  message: 'error.message — the text of an error.',
}
