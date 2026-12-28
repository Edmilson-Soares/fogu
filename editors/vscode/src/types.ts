// What a name is: the types come from the compiler (`fogu check --types`), the members of the standard
// modules from their source (`fogu modules`), and those of other files from the files.
import { code, declarations, imports, jsonLines, lineAt, moduleFile, remember, type Declaration, type Kind } from './core.ts'

/** Each name where it is used: name, line, column (from 1, in UTF-16) and type; `T$m2` is from `modules[2]`. */
export type Info = {
  types: [string, number, number, string][]
  modules: string[]
  /** For types of an earlier text: the first line, from 1, that changed since, from which on there are none. */
  cut?: number
}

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
  /** The types of `info` are of the last check, of a text that was edited since: a hover says so. */
  old?: boolean
}

/** A module, or a value whose type is written as in `module`. */
export type Ref = { kind: 'module'; module: string } | { kind: 'value'; type: string; module: string; old?: boolean }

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
 * The types of a check of `then`, for the text `now` that was edited since: the lines that are the same at the
 * start keep theirs; with `below`, those that are the same at the end are moved with them. The lines between,
 * which changed, have none until the next check; without `below`, nor have the lines after the first change, as
 * their types may depend on it (a return type, a constant, a new `let` above).
 */
export function shift(info: Info, then: string, now: string, below = true): Info {
  if (then === now) return info
  const [a, b] = [then.split('\n'), now.split('\n')]
  let head = 0
  while (head < a.length && head < b.length && a[head] === b[head]) head++
  let tail = 0
  while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++
  const delta = b.length - a.length
  const types: Info['types'] = []
  for (const t of info.types) {
    const line = t[1] - 1
    if (line < head) types.push(t)
    else if (below && line >= a.length - tail) types.push([t[0], t[1] + delta, t[2], t[3]])
  }
  return below ? { types, modules: info.modules } : { types, modules: info.modules, cut: head + 1 }
}

/** Types, with the text they were given for. */
export type Known = { info: Info; text: string }

/**
 * The types to use for `text`, from the last check (of `last.text`), with fogu.check set to `mode`. While it is
 * `type`, a check comes some 300 ms after an edit: until then the lines above the first change keep their types,
 * and the others have none, as a type of before the edit may be wrong there (a return type, a constant, a new
 * `let` above); what is written is used for them. With `save` or `off`, the types of the lines that did not
 * change are kept, moved with them, and `old` says that they are of the last check.
 */
export function typesFor(last: Known | undefined, text: string, mode: string): { info: Info; old: boolean } {
  if (!last) return { info: { types: [], modules: [] }, old: false }
  if (last.text === text) return { info: last.info, old: false }
  const onType = mode === 'type'
  return { info: shift(last.info, last.text, text, !onType), old: !onType }
}

/**
 * Is a check of `text` still to come, so that a completion may have more after it? Only while fogu.check is
 * `type`, with a fogu that can check, for a file on disk (`file`) that the last check was not of.
 */
export function checkPending(mode: string, usable: boolean, file: boolean, last: Known | undefined, text: string): boolean {
  return mode === 'type' && usable && file && last?.text !== text
}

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
  return { name: /(?:struct|interface)\s+([\p{L}_][\p{L}\p{N}_]*)/u.exec(found.detail)?.[1] ?? found.name, module: found.module }
}

/** Without the reference and the `?`. `[]T` is `list<T>`, and in `[]T?` what may be nil is the element. */
const bare = (type: string): string => {
  const t = type.replace(/^[&*]+(mut\s+)?/, '').trim()
  return t.startsWith('[]') ? `list<${t.slice(2).trim()}>` : t.replace(/\?$/, '').trim()
}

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
  return structMembers(w, s, [])
}

/** The members of a struct or interface, then those that it has from `embed Other`: its own stay, and of two `embed`, the last. */
function structMembers(w: World, s: { name: string; module: string }, seen: string[]): Member[] {
  const text = source(w, s.module) ?? ''
  const all = declarations(text)
  const out = all.filter((d) => d.parent === s.name && d.name !== 'new').map((d) => member(text, s.module, d))
  const d = all.find((d) => d.kind === 'struct' && d.name === s.name)
  const key = `${s.module}:${s.name}`
  if (!d || seen.includes(key)) return out
  const embeds = [...code(text).slice(d.end, d.stop).matchAll(/(?<=[{,;\n]\s*)embed\s+([\p{L}_][\p{L}\p{N}_.]*)/gu)].reverse()
  for (const [, name] of embeds) {
    const other = struct(w, name!, s.module)
    if (!other) continue
    for (const m of structMembers(w, other, [...seen, key])) if (!out.some((o) => o.name === m.name)) out.push(m)
  }
  return out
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

/** The names that a function declares itself: its parameters, and its `let`, `const` and `for`. */
const declaredIn = remember((_text: string) => new Map<number, Set<string>>())
function localsOf(text: string, f: Declaration): Set<string> {
  const known = declaredIn(text)
  let out = known.get(f.start)
  if (out) return out
  const clean = code(text)
  out = new Set<string>()
  for (const p of signature(f.detail)?.params ?? []) out.add(bound(p.replace(/^(?:&|mut\s)+/, '')))
  const to = f.stop > f.start ? f.stop : clean.length
  for (const b of scan(clean, f.start, to)) for (const n of b.names) out.add(bound(n))
  const body = clean.slice(f.start, to)
  for (const m of body.matchAll(/\bfor\s+([^{\n]+?)\s+in\b/gu)) for (const n of m[1]!.split(',')) out.add(n.trim())
  for (const m of body.matchAll(/\bfn\s*\(([^)]*)\)/gu)) for (const p of split(m[1]!)) out.add(bound(p))
  known.set(f.start, out)
  return out
}

/**
 * The type that the compiler gave to a name at `at`: that of its closest use before it. A local is looked for in
 * its function only (another function may have a local of the same name); a name of the top level, in the uses
 * outside the functions that have a local of that name.
 */
function typeOf(w: World, name: string, at: number): string | undefined {
  let all = usesOf(w.info, name)
  if (!all.length) return undefined
  const inside = enclosing(w.text, at)
  const lines = (f: Declaration): [number, number] => [lineAt(w.text, f.start), f.stop > f.start ? lineAt(w.text, f.stop) : Infinity]
  if (inside && (localsOf(w.text, inside).has(name) || !globals(w.text).has(name))) {
    const [from, to] = lines(inside)
    all = all.filter((t) => t[1] >= from && t[1] <= to)
  } else {
    const shadowed = bodies(w.text).filter((f) => localsOf(w.text, f).has(name)).map(lines)
    all = all.filter((t) => !shadowed.some(([from, to]) => t[1] >= from && t[1] <= to))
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

/**
 * The bindings of the function that `at` is in, before `at`; outside a function, none. They are read up from
 * `at`, a piece at a time, and the reading stops past `until` (a time) or once `enough` says so, so that the
 * closest are there; `from` is where the reading stopped. A whole reading is kept for the next call.
 */
let scanned: { text: string; from: number; at: number; found: Binding[] } | undefined
function bindingsBefore(text: string, at: number, until = Infinity, enough?: (found: Binding[]) => boolean): { found: Binding[]; from: number } {
  const inside = enclosing(text, at)
  if (!inside) return { found: [], from: at }
  const clean = code(text)
  const from = clean.lastIndexOf('\n', inside.start) + 1
  if (scanned?.text === text && scanned.from === from && scanned.at >= at) return { found: scanned.found.filter((b) => b.at < at), from }
  const pieces: Binding[][] = []
  let hi = at
  while (hi > from) {
    const lo = Math.max(from, clean.lastIndexOf('\n', hi - 16_384) + 1)
    const piece = scan(clean, lo, hi)
    pieces.unshift(piece)
    hi = lo
    if (hi > from && (performance.now() > until || enough?.(piece))) break
  }
  const found = pieces.flat()
  if (hi <= from) scanned = { text, from, at, found }
  return { found, from: hi }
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

/**
 * `fn(n: int): int { … }` is a `fn(int): int`, as the compiler writes it; without the type of a parameter,
 * nothing. Brackets are matched: `fn(a: fn(int): int, b: map<str, int>)` has two parameters.
 */
function closure(right: string): string | undefined {
  const m = /^fn\s*\(/.exec(right)
  if (!m) return undefined
  const open = m[0].length - 1
  let depth = 0
  let close = -1
  for (let i = open; i < right.length && close < 0; i++) {
    const c = right[i]!
    if ('(<['.includes(c)) depth++
    else if (')>]'.includes(c) && --depth === 0) close = i
  }
  if (close < 0) return undefined
  // the return type: up to the `{` of the body, outside brackets
  const rest = right.slice(close + 1)
  depth = 0
  let body = -1
  for (let i = 0; i < rest.length && body < 0; i++) {
    const c = rest[i]!
    if ('(<['.includes(c)) depth++
    else if (')>]'.includes(c)) depth--
    else if (c === '{' && depth === 0) body = i
  }
  if (body < 0) return undefined
  const returns = /^\s*(?::\s*(.+?))?\s*$/s.exec(rest.slice(0, body))
  if (!returns) return undefined
  const params = split(right.slice(open + 1, close))
  if (params.some((p) => !p.includes(':'))) return undefined
  const types = params.map((p) => p.slice(p.indexOf(':') + 1).trim())
  return `fn(${types.join(', ')})${returns[1] ? `: ${returns[1].trim()}` : ''}`
}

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
  const has = (b: Binding) => b.names.some((n) => bound(n) === name)
  const found = near(bindingsBefore(w.text, at, Infinity, (piece) => piece.some(has)).found) ?? near(topBindings(w.text))
  if (!found) {
    // `for t in ts`: an element of what `ts` is, when that is a list or an array
    const loop = forOf(w, name, at, depth)
    if (loop) return loop
    // a parameter of the function, with its written type: `req: &http.Request` is a `&http.Request`
    const inside = enclosing(w.text, at)
    const param = (inside && signature(inside.detail)?.params.find((p) => bound(p.replace(/^(?:&|mut\s)+/, '')) === name)) || undefined
    // with its `&` or `&mut`, as the compiler shows it
    const type = param?.includes(':') ? param.slice(param.indexOf(':') + 1).trim() : undefined
    return type ? { kind: 'value', type, module: w.file } : undefined
  }
  const position = found.names.findIndex((n) => bound(n) === name)
  const part = found.names[position]!
  if (part.includes(':')) return { kind: 'value', type: part.slice(part.indexOf(':') + 1).trim(), module: w.file }
  const right = w.text.slice(found.right, found.end).trim()
  if (!right) return undefined
  let ref: Ref | undefined
  const made = /^new\s+([\p{L}_][\p{L}\p{N}_.]*)\s*\(/u.exec(right)
  const plain = found.names.length === 1 ? literal(right) ?? closure(right) : undefined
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

/** The variable of the closest `for name in expr {` above `at`, in its function: an element of a list or array. */
function forOf(w: World, name: string, at: number, depth: number): Ref | undefined {
  const clean = code(w.text)
  const inside = enclosing(w.text, at)
  const from = inside ? clean.lastIndexOf('\n', inside.start) + 1 : 0
  let found: RegExpExecArray | undefined
  const FOR = /\bfor\s+([\p{L}_][\p{L}\p{N}_]*)\s+in\s+([^{\n]+?)\s*\{/gu
  FOR.lastIndex = from
  for (let m = FOR.exec(clean); m && m.index < at; m = FOR.exec(clean)) if (m[1] === name) found = m
  if (!found) return undefined
  const end = found.index + found[0].length - 1
  const exprEnd = clean.lastIndexOf(found[2]!, end) + found[2]!.length
  const chain = chainBefore(w.text, clean, exprEnd)
  if (!chain) return undefined
  const ref = follow(w, chain, lineAt(w.text, found.index), found.index, depth + 1)
  if (ref?.kind !== 'value') return undefined
  const element = after(ref.type, { name: '', call: false, index: true, tries: false })
  return element && !/^map</.test(bare(ref.type)) ? { kind: 'value', type: element, module: ref.module } : undefined
}

/**
 * A parameter with an interface, or an element of a list of them: the compiler gives the struct of one call, and
 * the function may use only what the interface has.
 */
function asInterface(w: World, name: string, at: number, depth: number): Ref | undefined {
  const inside = enclosing(w.text, at)
  const params = (inside && signature(inside.detail)?.params) || []
  const isInterface = (type: string): boolean => {
    const s = struct(w, bare(type).replace(/^list<(.*)>$/, '$1'), w.file)
    return !!s && declarations(source(w, s.module) ?? '').some((d) => d.name === s.name && /\binterface\s/.test(d.detail))
  }
  const typed = params.map((p) => ({ name: bound(p.replace(/^(?:&|mut\s)+/, '')), type: p.slice(p.indexOf(':') + 1).trim(), written: p.includes(':') })).filter((p) => p.written && isInterface(p.type))
  if (!typed.length) return undefined
  const param = typed.find((p) => p.name === name)
  if (param) {
    const again = bindingsBefore(w.text, at).found.some((b) => b.names.some((n) => bound(n) === name))
    return again ? undefined : { kind: 'value', type: param.type, module: w.file }
  }
  const element = forOf(w, name, at, depth)
  return element?.kind === 'value' && isInterface(element.type) ? element : undefined
}

/** The type of a name used at `at`: what the compiler said, or else what is written above it. */
function refOfName(w: World, name: string, at: number, depth = 0): Ref | undefined {
  // past the first changed line, a name declared again there is not the one the compiler saw above it
  const cut = w.info.cut
  if (cut !== undefined && lineAt(w.text, at) >= cut && NAME.test(name)) {
    const from = lineOffset(w.text, cut)
    const again = bindingsBefore(w.text, at).found.some((b) => b.at >= from && b.names.some((n) => bound(n) === name))
    if (again) return written(w, name, at, depth)
  }
  const seen = NAME.test(name) && depth <= 4 ? asInterface(w, name, at, depth) : undefined
  if (seen) return seen
  const type = typeOf(w, name, at)
  if (type) return { kind: 'value', type, module: w.file, old: w.old }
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
  const before = /(?:fn|struct|interface|embed|new)\s+$/.test(clean.slice(Math.max(0, start - 12), start))
  const declared = topLevel(w).find((m) => m.name === name)
  // a call of a function of the file or an import; or of a local that is a function: `const double = fn(…)`
  const ref = before || (called && declared) ? undefined : refOfName(w, name, start)
  if (ref?.kind === 'value') return { name, kind: 'variable', detail: `${name}: ${ref.type.replace(/\$m\d+/g, '')}`, doc: ref.old ? '(from the last check)' : '', module: '', start: 0, type: ref.type }
  return declared
}

/**
 * The names that can be used at `at` without a dot: the parameters and locals written above it in its function,
 * with the type the compiler gave them, if it did (what is written is followed only by `typeAt`, for the items
 * shown). At most `limit` of them, the closest first.
 */
export function localsAt(w: World, at: number, limit = 500, budget = 50): { name: string; type?: string }[] {
  // past the budget, in ms, what was found so far: the names closest to `at`, and then without their types
  const until = performance.now() + budget
  const clean = code(w.text)
  const inside = enclosing(w.text, at)
  const from = inside ? clean.lastIndexOf('\n', inside.start) + 1 : 0
  const names: string[] = []
  const add = (name: string) => NAME.test(name) && names.push(name)
  for (const p of (inside && signature(inside.detail)?.params) ?? []) add(bound(p.replace(/^(?:&|mut\s)+/, '')))
  // up from `at`, until there are `limit` of them
  let count = 0
  const read = inside ? bindingsBefore(w.text, at, until, (piece) => (count += piece.length) >= limit) : { found: topBindings(w.text).filter((b) => b.at < at), from }
  for (const b of read.found) for (const n of b.names) add(bound(n))
  const body = clean.slice(Math.max(from, read.from), at)
  for (const m of body.matchAll(/\bfor\s+([^{\n]+?)\s+in\b/gu)) for (const n of m[1]!.split(',')) add(n.trim())
  for (const m of body.matchAll(/\bfn\s*\(([^)]*)\)/gu)) for (const p of split(m[1]!)) add(bound(p))
  // the word being written is not a local yet
  let word = at
  while (word > 0 && WORD.test(clean[word - 1]!)) word--
  const typing = clean.slice(word, at)
  const out = new Map<string, string | undefined>()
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
      const declared = /(?:struct|interface)\s+([\p{L}_][\p{L}\p{N}_]*)/u.exec(found.detail)?.[1] ?? found.name
      const make = declarations(text).find((d) => d.parent === declared && d.name === 'new')
      if (!make) return undefined
      const m = member(text, found.module, make)
      return { member: { ...m, name: found.name, detail: m.detail.replace(/^new\b/, `new ${found.name}`) }, argument }
    }
  }
  return undefined
}
