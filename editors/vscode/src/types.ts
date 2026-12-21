// What a name is: the types come from the compiler (`fogu check --types`), the members of the standard
// modules from their source (`fogu modules`), and those of other files from the files.
import { code, declarations, imports, jsonLines, lineAt, lineText, moduleFile, remember, type Declaration, type Kind } from './core.ts'

/** Each name where it is used: name, line, column (from 1, in UTF-16) and type; `T$m2` is from `modules[2]`. */
export type Info = { types: [string, number, number, string][]; modules: string[] }

export type World = {
  /** The file being edited. */
  file: string
  text: string
  info: Info
  /** `fogu:fs` -> its source. */
  standard: Record<string, string>
  read(path: string): string | undefined
  /** The file of `import ... from "spec"` in `from` that is a package, as the compiler resolves it. */
  resolve?(from: string, spec: string): string | undefined
}

/** A module, or a value whose type is written as in `module`. */
export type Ref = { kind: 'module'; module: string } | { kind: 'value'; type: string; module: string }

export type Member = {
  name: string
  kind: Kind | 'module'
  /** As it is declared: `fn readText(path: str): (String, error)`. */
  detail: string
  doc: string
  /** Where it is declared, to go there. */
  module: string
  start: number
  /** Of a call, for a function. */
  type?: string
  /** The module that it is. */
  target?: string
}

export const parseInfo = (stdout: string): Info | undefined =>
  jsonLines(stdout).find((o) => Array.isArray(o.types) && Array.isArray(o.modules)) as Info | undefined

/**
 * The types of a check that stopped at an error, with some of the last check's for the names it did not reach:
 * the compiler gives the types of what it checked before the error. An old type is kept only for a name whose
 * declarations are all above the error and are written as they were when it was given (lines may have moved);
 * any other old type could be stale, and is dropped. `T$m2` of `before` is renumbered for `now`.
 */
export function merge(before: Known | undefined, now: Info, text: string, error: number): Info {
  if (!before) return now
  const modules = [...now.modules]
  const index = (m: string) => {
    const i = modules.indexOf(m)
    return i >= 0 ? i : modules.push(m) - 1
  }
  const renumber = (type: string) => type.replace(/\$m(\d+)/g, (all, n: string) => {
    const m = before.info.modules[Number(n)]
    return m === undefined ? all : `$m${index(m)}`
  })
  const seen = new Set(now.types.map((t) => t[0]))
  const [then, later] = [declaredLines(before.text), declaredLines(text)]
  /** How many lines the declarations of `name` moved, if it can be kept. */
  const moved = new Map<string, number | undefined>()
  const shift = (name: string) => {
    if (moved.has(name)) return moved.get(name)
    const [a, b] = [then.get(name) ?? [], later.get(name) ?? []]
    const same = a.length > 0 && a.length === b.length && b.every((line, i) => line < error && lineText(text, line).trim() === lineText(before.text, a[i]!).trim())
    const deltas = new Set(b.map((line, i) => line - a[i]!))
    const delta = same && deltas.size === 1 ? [...deltas][0] : undefined
    moved.set(name, delta)
    return delta
  }
  const old: [string, number, number, string][] = []
  for (const [n, l, c, t] of before.info.types) {
    if (seen.has(n)) continue
    const delta = shift(n)
    if (delta !== undefined) old.push([n, l + delta, c, renumber(t)])
  }
  return { types: [...now.types, ...old], modules }
}

/** Types, with the text they were given for. */
export type Known = { info: Info; text: string }

const source = (w: World, module: string) => (module === w.file ? w.text : (w.standard[module] ?? w.read(module)))

/** The module that `path` is, imported from `from`. */
function imported(w: World, from: string, path: string): string | undefined {
  if (path in w.standard) return path
  if (from in w.standard) return undefined
  return moduleFile(from, path) ?? w.resolve?.(from, path)
}

/** The comment above a declaration. */
export function docOf(text: string, start: number): string {
  // line by line, up from the line of the declaration
  const out: string[] = []
  let end = text.lastIndexOf('\n', start - 1)
  while (end >= 0) {
    const begin = text.lastIndexOf('\n', end - 1) + 1
    const line = text.slice(begin, end)
    if (!/^\s*\/\//.test(line)) return out.join('\n')
    out.unshift(line.replace(/^\s*\/\/ ?/, ''))
    if (begin === 0) break
    end = begin - 1
  }
  // the first comment of a file is about the file
  return ''
}

/** The parts of `a, b: map<str, int>` between the commas that are not inside anything. */
export function split(text: string): string[] {
  const out: string[] = []
  let depth = 0
  let part = ''
  for (const c of text) {
    if ('(<[{'.includes(c)) depth++
    if (')>]}'.includes(c)) depth--
    if (c === ',' && depth === 0) {
      out.push(part.trim())
      part = ''
    } else part += c
  }
  return part.trim() ? [...out, part.trim()] : out
}

/** The parameters in `fn f(a: int, b): T`, and `T`. */
export function signature(detail: string): { params: string[]; returns?: string } | undefined {
  const open = detail.indexOf('(')
  if (open < 0) return undefined
  let depth = 0
  for (let i = open; i < detail.length; i++) {
    if (detail[i] === '(') depth++
    if (detail[i] === ')' && --depth === 0) {
      return { params: split(detail.slice(open + 1, i)), returns: /^\s*:\s*(.+)$/.exec(detail.slice(i + 1))?.[1]?.trim() }
    }
  }
  return undefined
}

/** Said of a function declared with `extern fn`: its body is in a linked library. */
export const NATIVE = 'Native function (C ABI): declared in Fôgu, defined in a linked library.'

function member(text: string, module: string, d: Declaration): Member {
  const native = d.kind === 'function' && /\bextern\s+fn\s+$/.test(code(text.slice(text.lastIndexOf('\n', d.start) + 1, d.start)))
  const written = d.detail.replace(/^export\s+(default\s+)?/, '')
  const detail = native && !/^extern\b/.test(written) ? `extern ${written}` : written
  const type = d.kind === 'function' || d.kind === 'method'
    ? signature(detail)?.returns
    : /^(?:let\s+|const\s+)?[\p{L}_][\p{L}\p{N}_]*\s*:\s*([^=]+)/u.exec(detail)?.[1]?.replace(/\/\/.*$/, '').trim()
  const doc = docOf(text, d.start) || (/\/\/\s*(.*)$/.exec(detail)?.[1] ?? '')
  return { name: d.name, kind: d.kind, detail: detail.replace(/\s*\/\/.*$/, ''), doc: native ? [doc, NATIVE].filter(Boolean).join('\n\n') : doc, module, start: d.start, type }
}

/** Kept for one World: what a module exports, and what its imports bring. */
const exported = new WeakMap<World, Map<string, Member[]>>()
const brought = new WeakMap<World, Map<string, Map<string, Member>>>()
function once<T>(cache: WeakMap<World, Map<string, T>>, w: World, module: string, make: () => T): T {
  let known = cache.get(w)
  if (!known) cache.set(w, (known = new Map()))
  let value = known.get(module)
  if (value === undefined) known.set(module, (value = make()))
  return value
}

/** What another file can use of a module; of this file, everything at the top level. */
export function exportsOf(w: World, module: string, depth = 0): Member[] {
  return depth ? exportsNow(w, module, depth) : once(exported, w, module, () => exportsNow(w, module, 0))
}

function exportsNow(w: World, module: string, depth: number): Member[] {
  const text = source(w, module)
  if (text === undefined || depth > 8) return []
  const clean = code(text)
  const out: Member[] = []
  const listed = new Map<string, string>()
  for (const m of clean.matchAll(/^[ \t]*export\s*\{([^}]*)\}(\s*from)?/gm)) {
    const names = m[1]!.split(',').map((s) => s.trim().split(/\s+as\s+/)).filter(([n]) => n)
    // the path is a string, which `code` leaves blank
    const path = m[2] && /^\s*["']([^"']+)["']/.exec(text.slice(m.index + m[0].length))?.[1]
    const from = path ? imported(w, module, path) : undefined
    for (const [name, alias] of names) {
      if (!from) listed.set(name!, alias ?? name!)
      else out.push(...exportsOf(w, from, depth + 1).filter((e) => e.name === name).map((e) => ({ ...e, name: alias ?? name! })))
    }
  }
  for (const d of declarations(text)) {
    if (d.parent || d.name === 'main') continue
    const exported = /\bexport\b/.test(clean.slice(clean.lastIndexOf('\n', d.start) + 1, d.start))
    if (exported || module === w.file) out.push(member(text, module, d))
    else if (listed.has(d.name)) out.push({ ...member(text, module, d), name: listed.get(d.name)! })
  }
  for (const [name, m] of importedNames(w, module, depth)) {
    if (listed.has(name)) out.push({ ...m, name: listed.get(name)! })
  }
  return out
}

/** What the imports of a module bring. */
function importedNames(w: World, module: string, depth = 0): Map<string, Member> {
  return depth ? broughtNow(w, module, depth) : once(brought, w, module, () => broughtNow(w, module, 0))
}

function broughtNow(w: World, module: string, depth: number): Map<string, Member> {
  const out = new Map<string, Member>()
  const text = source(w, module)
  if (text === undefined) return out
  for (const i of imports(text)) {
    const from = imported(w, module, i.path)
    if (!from) continue
    const head = /^((?:\/\/[^\n]*\n)+)/.exec(source(w, from) ?? '')?.[1]?.replace(/^\/\/ ?/gm, '').trim() ?? ''
    for (const name of i.modules) out.set(name, { name, kind: 'module', detail: `module "${i.path}"`, doc: head, module: from, start: 0, target: from })
    if (!i.names.size) continue
    const all = exportsOf(w, from, depth + 1)
    for (const [local, name] of i.names) {
      const found = all.find((e) => e.name === name)
      if (found) out.set(local, { ...found, name: local })
    }
  }
  return out
}

const LIST: [string, string, string][] = [
  ['push', 'push(x)', 'Adds at the end.'],
  ['pop', 'pop()', 'Removes the last element and gives it.'],
  ['len', 'len(): int', ''],
  ['contains', 'contains(x): bool', ''],
  ['clone', 'clone()', 'A copy.'],
]
const MAP: [string, string, string][] = [
  ['has', 'has(key): bool', ''],
  ['get', 'get(key, default)', 'The value, or `default` if the key is not there.'],
  ['remove', 'remove(key): bool', 'Was it there?'],
  ['keys', 'keys()', 'A list, in insertion order.'],
  ['values', 'values()', 'A list, in insertion order.'],
  ['len', 'len(): int', ''],
  ['clone', 'clone()', 'A copy.'],
]

const builtin = ([name, detail, doc]: [string, string, string]): Member => ({ name, kind: 'method', detail, doc, module: '', start: 0, type: signature(detail)?.returns })

/** The methods of text and lists that are written in Fôgu: `text_upper(s: str): String` is `upper(): String`. */
function prelude(w: World, kind: 'text' | 'list'): Member[] {
  const module = 'fogu:prelude'
  const text = w.standard[module] ?? ''
  const all = declarations(text).filter((d) => d.name.startsWith(`${kind}_`)).map((d) => {
    const m = member(text, module, d)
    const s = signature(m.detail)
    // `list_slice_to` is `slice(from, to)`, and `list_sort_by` is `sort(f)`
    const name = d.name.slice(kind.length + 1).replace(/_(?:to|by)$/, '')
    return { ...m, kind: 'method' as const, name, detail: `${name}(${s?.params.slice(1).join(', ') ?? ''})${s?.returns ? `: ${s.returns}` : ''}` }
  })
  // of `slice(from)` and `slice(from, to)`, or `sort()` and `sort(f)`, the longest
  return all.filter((m) => !all.some((o) => o.name === m.name && o.detail.length > m.detail.length))
}

/** Where a struct is declared: `Stat`, `fs.Stat` or `Stat$m3`, as written in `module`. */
function struct(w: World, name: string, module: string): { name: string; module: string } | undefined {
  const numbered = /^(.*)\$m(\d+)$/.exec(name)
  if (numbered) {
    const at = w.info.modules[Number(numbered[2])]
    return at === undefined ? undefined : { name: numbered[1]!, module: at }
  }
  const parts = name.split('.')
  if (parts.length === 1 && declarations(source(w, module) ?? '').some((d) => d.kind === 'struct' && d.name === name)) return { name, module }
  let found = importedNames(w, module).get(parts[0]!)
  for (const part of parts.slice(1)) found = found?.target ? exportsOf(w, found.target).find((e) => e.name === part) : undefined
  if (found?.kind !== 'struct') return undefined
  return { name: /struct\s+([\p{L}_][\p{L}\p{N}_]*)/u.exec(found.detail)?.[1] ?? found.name, module: found.module }
}

const bare = (type: string) => type.replace(/^[&*]+(mut\s+)?/, '').replace(/\?$/, '').trim()

/** What can come after `ref.` */
export function membersOf(w: World, ref: Ref): Member[] {
  if (ref.kind === 'module') return exportsOf(w, ref.module)
  const type = bare(ref.type)
  if (type === 'str' || type === 'String') return [builtin(['len', 'len(): int', 'The number of characters.']), ...prelude(w, 'text')]
  // an array has a fixed length: no push or pop
  if (type.startsWith('[')) return [...LIST.filter(([n]) => n !== 'push' && n !== 'pop').map(builtin), ...prelude(w, 'list')]
  if (type.startsWith('list<')) return [...LIST.map(builtin), ...prelude(w, 'list')]
  if (type.startsWith('map<')) return MAP.map(builtin)
  if (type === 'error') return [{ ...builtin(['message', 'message: str', '']), kind: 'field', type: 'str' }]
  const s = struct(w, type, ref.module)
  if (!s) return []
  const text = source(w, s.module) ?? ''
  return declarations(text).filter((d) => d.parent === s.name && d.name !== 'new').map((d) => member(text, s.module, d))
}

type Step = { name: string; call: boolean; index: boolean; tries: boolean }
export type Chain = { steps: Step[]; literal: boolean }

const WORD = /[\p{L}\p{N}_]/u

/** `std.io.fs.readText(p)?.` read backwards from the dot at `dot`; `undefined` if it starts with something else. */
export function chainBefore(text: string, clean: string, dot: number): Chain | undefined {
  const steps: Step[] = []
  let i = dot
  for (;;) {
    // here `clean[i]` is the dot after the step
    const step: Step = { name: '', call: false, index: false, tries: false }
    i--
    while (/\s/.test(clean[i] ?? '') && /\s/.test(text[i] ?? '')) i--
    if (clean[i] === '?') {
      step.tries = true
      i--
    }
    while (clean[i] === ')' || clean[i] === ']') {
      const close = clean[i]!
      let depth = 0
      for (; i >= 0; i--) {
        if (')]}'.includes(clean[i]!)) depth++
        if ('([{'.includes(clean[i]!) && --depth === 0) break
      }
      if (i < 0) return undefined
      if (close === ')') step.call = true
      else step.index = true
      i--
    }
    const end = i + 1
    while (i >= 0 && WORD.test(clean[i]!)) i--
    step.name = clean.slice(i + 1, end)
    if (!step.name) {
      const literal = '"\'`'.includes(text[end - 1] ?? ' ') && !step.call
      return literal ? { steps, literal } : undefined
    }
    steps.unshift(step)
    let before = i
    while (/\s/.test(clean[before] ?? '')) before--
    if (clean[before] !== '.' || clean[before - 1] === '.') return { steps, literal: false }
    i = before
  }
}

/** The type after `(...)`, `?` and `[...]`. */
function after(type: string | undefined, step: Step): string | undefined {
  let t = type?.trim()
  if (!t) return undefined
  if (step.tries) t = /^\((.*),\s*error\)$/.exec(t)?.[1] ?? t
  if (step.index) {
    t = bare(t)
    const map = /^map<(.*)>$/.exec(t)
    const list = /^list<(.*)>$/.exec(t) ?? /^\[(.*);[^;]*\]$/.exec(t)
    t = map ? split(map[1]!)[1] : list?.[1]
  }
  return t
}

/** The functions and methods of a text: where they start and stop. */
const bodies = remember((text: string) => declarations(text).filter((d) => d.kind === 'function' || d.kind === 'method'))

/** The function or method that `at` is in. */
function enclosing(text: string, at: number): Declaration | undefined {
  let found: Declaration | undefined
  for (const d of bodies(text)) if (d.start < at && (d.stop >= at || d.stop <= d.start)) found = d
  return found
}

/** The names of the top level of a text. */
const globals = remember((text: string) => new Set(declarations(text).filter((d) => !d.parent).map((d) => d.name)))

/** The uses of each name, from the compiler. */
const uses = new WeakMap<Info, Map<string, Info['types']>>()
function usesOf(info: Info, name: string): Info['types'] {
  let all = uses.get(info)
  if (!all) {
    all = new Map()
    for (const t of info.types) {
      const list = all.get(t[0])
      if (list) list.push(t)
      else all.set(t[0], [t])
    }
    uses.set(info, all)
  }
  return all.get(name) ?? []
}

/**
 * The type that the compiler gave to a name at `at`: that of its closest use before it, in the same function
 * (another function may have a local of the same name); for a name of the top level, of any use.
 */
function typeOf(w: World, name: string, at: number): string | undefined {
  let all = usesOf(w.info, name)
  const inside = enclosing(w.text, at)
  if (inside && !globals(w.text).has(name)) {
    const [from, to] = [lineAt(w.text, inside.start), inside.stop > inside.start ? lineAt(w.text, inside.stop) : Infinity]
    all = all.filter((t) => t[1] >= from && t[1] <= to)
  }
  const line = lineAt(w.text, at)
  return (all.filter((t) => t[1] <= line).at(-1) ?? all[0])?.[3]
}

const NAME = /^[\p{L}_][\p{L}\p{N}_]*$/u

/** A `let` or `const` of a text: its names, and where its right side is. */
type Binding = { names: string[]; at: number; right: number; end: number }
/** The `let` and `const` of `clean` between `from` and `to`. */
function scan(clean: string, from: number, to: number): Binding[] {
  const out: Binding[] = []
  const LET = /\b(?:let|const)\s+([^=\n]+?)\s*=(?!=)/gu
  LET.lastIndex = from
  for (let m = LET.exec(clean); m && m.index < to; m = LET.exec(clean)) {
    const right = m.index + m[0].length
    let end = right
    // up to the end of the line, or a `;`, outside brackets
    for (let open = 0; end < clean.length; end++) {
      const c = clean[end]!
      if (c === '(' || c === '[' || c === '{') open++
      else if (c === ')' || c === ']' || c === '}') open--
      else if ((c === '\n' || c === ';') && open <= 0) break
    }
    out.push({ names: split(m[1]!), at: m.index, right, end })
  }
  return out
}
const bindings = remember((text: string): Binding[] => scan(code(text), 0, Infinity))

/** The bindings of the function that `at` is in, before `at`; outside a function, none. The last one is kept. */
let scanned: { text: string; from: number; at: number; found: Binding[] } | undefined
function bindingsBefore(text: string, at: number): Binding[] {
  const inside = enclosing(text, at)
  if (!inside) return []
  const clean = code(text)
  const from = clean.lastIndexOf('\n', inside.start) + 1
  if (scanned?.text === text && scanned.from === from && scanned.at >= at) return scanned.found.filter((b) => b.at < at)
  const found = scan(clean, from, at)
  scanned = { text, from, at, found }
  return found
}

/** The bindings of the top level. */
const topBindings = remember((text: string): Binding[] => {
  const clean = code(text)
  const out: Binding[] = []
  for (const d of declarations(text)) {
    if (d.parent || (d.kind !== 'variable' && d.kind !== 'constant')) continue
    out.push(...scan(clean, clean.lastIndexOf('\n', d.start) + 1, d.end))
  }
  return out
})
const bound = (part: string) => part.split(':')[0]!.trim()

/** Each name of a text -> the lines, from 1, where it is declared: let, const, for, parameters. */
const declaredLines = remember((text: string): Map<string, number[]> => {
  const out = new Map<string, number[]>()
  const add = (name: string, at: number) => {
    if (!NAME.test(name)) return
    const line = lineAt(text, at)
    const list = out.get(name)
    if (!list) out.set(name, [line])
    else if (list.at(-1) !== line) list.push(line)
  }
  for (const b of bindings(text)) for (const n of b.names) add(bound(n), b.at)
  const clean = code(text)
  for (const m of clean.matchAll(/\bfor\s+([^{\n]+?)\s+in\b/gu)) for (const n of m[1]!.split(',')) add(n.trim(), m.index)
  for (const m of clean.matchAll(/\bfn\b[^(\n]*\(([^)]*)\)/gu)) for (const p of split(m[1]!)) add(bound(p.replace(/^(?:&|mut\s)+/, '')), m.index)
  for (const d of bodies(text)) if (d.kind === 'method') for (const p of signature(d.detail)?.params ?? []) add(bound(p), d.start)
  return out
})

/** The literal types: what a number, a text or a bool is. */
function literal(right: string): string | undefined {
  if (/^-?\d[\d_]*$/.test(right)) return 'int'
  if (/^-?\d[\d_]*\.\d[\d_]*$/.test(right)) return 'float'
  if (/^"(?:\\.|[^"\\])*"$/.test(right)) return 'str'
  if (right === 'true' || right === 'false') return 'bool'
  return undefined
}

/**
 * A local that the compiler has not seen, because it was written after the last check that got that far:
 * `let v: T = …` is a `T`, and `const v = json.object()` what the right side gives, followed in the sources
 * as after a dot. Nothing is guessed: if the right side cannot be followed, there is no type.
 */
function written(w: World, name: string, at: number, depth: number): Ref | undefined {
  if (depth > 4) return undefined
  // in the same function, or at the top level
  const near = (all: Binding[]) => {
    for (let i = all.length - 1; i >= 0; i--) if (all[i]!.at < at && all[i]!.names.some((n) => bound(n) === name)) return all[i]
    return undefined
  }
  const found = near(bindingsBefore(w.text, at)) ?? near(topBindings(w.text))
  if (!found) return undefined
  const position = found.names.findIndex((n) => bound(n) === name)
  const part = found.names[position]!
  if (part.includes(':')) return { kind: 'value', type: part.slice(part.indexOf(':') + 1).trim(), module: w.file }
  const right = w.text.slice(found.right, found.end).trim()
  if (!right) return undefined
  let ref: Ref | undefined
  const made = /^new\s+([\p{L}_][\p{L}\p{N}_.]*)\s*\(/u.exec(right)
  const plain = found.names.length === 1 ? literal(right) : undefined
  if (plain) ref = { kind: 'value', type: plain, module: w.file }
  else if (made) ref = { kind: 'value', type: made[1]!, module: w.file }
  else {
    const chain = chainBefore(w.text, code(w.text), found.right + w.text.slice(found.right, found.end).trimEnd().length)
    if (chain && !(chain.steps[0]?.name === name && !chain.literal)) ref = follow(w, chain, lineAt(w.text, found.right), found.right, depth + 1)
  }
  if (!ref || ref.kind !== 'value' || found.names.length < 2) return ref
  // `const v, err = f()`: a part of `(T, error)`
  const parts = /^\((.*)\)$/.exec(ref.type.trim())
  const type = parts && split(parts[1]!)[position]
  return type ? { ...ref, type } : undefined
}

/** The type of a name used at `at`: what the compiler said, or else what is written above it. */
function refOfName(w: World, name: string, at: number, depth = 0): Ref | undefined {
  const type = typeOf(w, name, at)
  if (type) return { kind: 'value', type, module: w.file }
  return NAME.test(name) ? written(w, name, at, depth) : undefined
}

/** The type of the local `name` at `at`, as completion shows it: asked only for the items that are shown. */
export function typeAt(w: World, name: string, at: number): string | undefined {
  const ref = refOfName(w, name, at)
  return ref?.kind === 'value' ? ref.type.replace(/\$m\d+/g, '') : undefined
}

/** The names that can start an expression: those of this file and of its imports. */
const topLevel = (w: World) => [...importedNames(w, w.file).values(), ...exportsOf(w, w.file)]

function refOf(m: Member, step: Step): Ref | undefined {
  if (m.target) return { kind: 'module', module: m.target }
  const type = after(m.type, step)
  return type ? { kind: 'value', type, module: m.module } : undefined
}

/** What the steps give; `line`, from 1, is where they are, and `at` the offset, if known. */
export function follow(w: World, chain: Chain, line: number, at?: number, depth = 0): Ref | undefined {
  let ref: Ref | undefined = chain.literal ? { kind: 'value', type: 'String', module: w.file } : undefined
  const first = chain.literal ? undefined : chain.steps[0]
  const rest = chain.literal ? chain.steps : chain.steps.slice(1)
  if (first) {
    const local = first.call || at !== undefined ? undefined : typeOf(w, first.name, lineOffset(w.text, line))
    const value: Ref | undefined = local ? { kind: 'value', type: local, module: w.file } : first.call || at === undefined ? undefined : refOfName(w, first.name, at, depth)
    if (value?.kind === 'value') {
      const t = after(value.type, first)
      ref = t ? { ...value, type: t } : undefined
    } else if (first.call && (first.name === 'str' || first.name === 'String')) ref = { kind: 'value', type: 'String', module: w.file }
    else {
      const found = topLevel(w).find((m) => m.name === first.name)
      ref = found && refOf(found, first)
    }
  }
  for (const step of rest) {
    if (!ref) return undefined
    const found = membersOf(w, ref).find((m) => m.name === step.name)
    ref = found && refOf(found, step)
  }
  return ref
}

/** The offset where line `line`, from 1, starts. */
const lineOffset = (text: string, line: number) => {
  let at = 0
  for (let n = 1; n < line && at >= 0; n++) at = text.indexOf('\n', at) + 1 || -1
  return Math.max(0, at)
}

/** What can be written at `at`, if it is after a dot. */
export function completions(w: World, at: number): Member[] | undefined {
  const clean = code(w.text)
  let i = at
  while (i > 0 && WORD.test(clean[i - 1]!)) i--
  if (clean[i - 1] !== '.' || clean[i - 2] === '.') return undefined
  const chain = chainBefore(w.text, clean, i - 1)
  const ref = chain && follow(w, chain, lineAt(w.text, at), i - 1)
  return ref ? membersOf(w, ref) : []
}

/** What the name at `at` is. */
export function describe(w: World, at: number): Member | undefined {
  const clean = code(w.text)
  let [start, end] = [at, at]
  while (start > 0 && WORD.test(clean[start - 1]!)) start--
  while (end < clean.length && WORD.test(clean[end]!)) end++
  const name = clean.slice(start, end)
  if (!name || /^\d/.test(name)) return undefined
  if (clean[start - 1] === '.' && clean[start - 2] !== '.') return completions(w, start)?.find((m) => m.name === name)
  const called = /^\s*\(/.test(clean.slice(end))
  const before = /(?:fn|struct|new)\s+$/.test(clean.slice(Math.max(0, start - 12), start))
  const declared = topLevel(w).find((m) => m.name === name)
  // a call of a function of the file or an import; or of a local that is a function: `const double = fn(…)`
  const ref = before || (called && declared) ? undefined : refOfName(w, name, start)
  if (ref?.kind === 'value') return { name, kind: 'variable', detail: `${name}: ${ref.type.replace(/\$m\d+/g, '')}`, doc: '', module: '', start: 0, type: ref.type }
  return declared
}

/**
 * The names that can be used at `at` without a dot: the parameters and locals written above it in its function,
 * with the type the compiler gave them, if it did (what is written is followed only by `typeAt`, for the items
 * shown). At most `limit` of them, the closest first.
 */
export function localsAt(w: World, at: number, limit = 500, budget = 50): { name: string; type?: string }[] {
  const clean = code(w.text)
  const inside = enclosing(w.text, at)
  const from = inside ? clean.lastIndexOf('\n', inside.start) + 1 : 0
  const names: string[] = []
  const add = (name: string) => NAME.test(name) && names.push(name)
  for (const p of (inside && signature(inside.detail)?.params) ?? []) add(bound(p.replace(/^(?:&|mut\s)+/, '')))
  for (const b of inside ? bindingsBefore(w.text, at) : topBindings(w.text).filter((b) => b.at < at)) for (const n of b.names) add(bound(n))
  const body = clean.slice(from, at)
  for (const m of body.matchAll(/\bfor\s+([^{\n]+?)\s+in\b/gu)) for (const n of m[1]!.split(',')) add(n.trim())
  for (const m of body.matchAll(/\bfn\s*\(([^)]*)\)/gu)) for (const p of split(m[1]!)) add(bound(p))
  // the word being written is not a local yet
  let word = at
  while (word > 0 && WORD.test(clean[word - 1]!)) word--
  const typing = clean.slice(word, at)
  const out = new Map<string, string | undefined>()
  // past the budget, in ms, the names without their types
  const until = performance.now() + budget
  let late = false
  for (const name of names.reverse()) {
    if (out.size >= limit) break
    if (out.size % 32 === 0) late ||= performance.now() > until
    if (name !== typing && !out.has(name)) out.set(name, late ? undefined : typeOf(w, name, at)?.replace(/\$m\d+/g, ''))
  }
  return [...out].map(([name, type]) => ({ name, type }))
}

/** The call around `at`: what it calls, and which argument is being written. */
export function callAt(w: World, at: number): { member: Member; argument: number } | undefined {
  const clean = code(w.text)
  let depth = 0
  let argument = 0
  for (let i = at - 1; i >= 0; i--) {
    const c = clean[i]!
    if (')]}'.includes(c)) depth++
    else if (c === ',' && depth === 0) argument++
    else if ('([{'.includes(c) && depth-- === 0) {
      if (c !== '(') return undefined
      const found = describe(w, i - 1)
      if (!found) return undefined
      if (found.kind !== 'struct') return signature(found.detail) ? { member: found, argument } : undefined
      // `new Name(`: the constructor, shown as `new Name(…)`
      const text = source(w, found.module) ?? ''
      const declared = /struct\s+([\p{L}_][\p{L}\p{N}_]*)/u.exec(found.detail)?.[1] ?? found.name
      const make = declarations(text).find((d) => d.parent === declared && d.name === 'new')
      if (!make) return undefined
      const m = member(text, found.module, make)
      return { member: { ...m, name: found.name, detail: m.detail.replace(/^new\b/, `new ${found.name}`) }, argument }
    }
  }
  return undefined
}
