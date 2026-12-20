// What a name is: the types come from the compiler (`fogu check --types`), the members of the standard
// modules from their source (`fogu modules`), and those of other files from the files.
import { code, declarations, imports, moduleFile, type Declaration, type Kind } from './core.ts'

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

export const parseInfo = (stdout: string): Info | undefined => {
  const line = stdout.split('\n').find((l) => l.startsWith('{"types"'))
  return line ? (JSON.parse(line) as Info) : undefined
}

/**
 * The types of a check that stopped at an error, and those of the last check for the names it did not reach:
 * the compiler gives the types of what it checked before the error. `T$m2` of `before` is renumbered for `now`.
 */
export function merge(before: Info | undefined, now: Info): Info {
  if (!before) return now
  const modules = [...now.modules]
  const index = (m: string) => {
    const i = modules.indexOf(m)
    return i >= 0 ? i : modules.push(m) - 1
  }
  const renumber = (type: string) => type.replace(/\$m(\d+)/g, (all, n: string) => {
    const m = before.modules[Number(n)]
    return m === undefined ? all : `$m${index(m)}`
  })
  const seen = new Set(now.types.map((t) => t[0]))
  const old = before.types.filter((t) => !seen.has(t[0])).map(([n, l, c, t]): [string, number, number, string] => [n, l, c, renumber(t)])
  return { types: [...now.types, ...old], modules }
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
  const lines = text.slice(0, text.lastIndexOf('\n', start - 1) + 1).split('\n').slice(0, -1)
  const out: string[] = []
  while (lines.length && /^\s*\/\//.test(lines.at(-1)!)) out.unshift(lines.pop()!.replace(/^\s*\/\/ ?/, ''))
  // the first comment of a file is about the file
  return lines.length ? out.join('\n') : ''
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

/** What another file can use of a module; of this file, everything at the top level. */
export function exportsOf(w: World, module: string, depth = 0): Member[] {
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
]
const MAP: [string, string, string][] = [
  ['has', 'has(key): bool', ''],
  ['get', 'get(key, default)', 'The value, or `default` if the key is not there.'],
  ['remove', 'remove(key): bool', 'Was it there?'],
  ['keys', 'keys()', 'A list, in insertion order.'],
  ['values', 'values()', 'A list, in insertion order.'],
  ['len', 'len(): int', ''],
]

const builtin = ([name, detail, doc]: [string, string, string]): Member => ({ name, kind: 'method', detail, doc, module: '', start: 0, type: signature(detail)?.returns })

/** The methods of text and lists that are written in Fôgu: `text_upper(s: str): String` is `upper(): String`. */
function prelude(w: World, kind: 'text' | 'list'): Member[] {
  const module = 'fogu:prelude'
  const text = w.standard[module] ?? ''
  const all = declarations(text).filter((d) => d.name.startsWith(`${kind}_`)).map((d) => {
    const m = member(text, module, d)
    const s = signature(m.detail)
    const name = d.name.slice(kind.length + 1).replace(/_to$/, '')
    return { ...m, kind: 'method' as const, name, detail: `${name}(${s?.params.slice(1).join(', ') ?? ''})${s?.returns ? `: ${s.returns}` : ''}` }
  })
  // of `slice(from)` and `slice(from, to)`, the longest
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
  if (type.startsWith('list<') || type.startsWith('[')) return [...LIST.map(builtin), ...prelude(w, 'list')]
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

/** The type that the compiler gave to a name, at the place of its closest use before `line`. */
function typeOf(w: World, name: string, line: number): string | undefined {
  const all = w.info.types.filter((t) => t[0] === name)
  return (all.filter((t) => t[1] <= line).at(-1) ?? all[0])?.[3]
}

const NAME = /^[\p{L}_][\p{L}\p{N}_]*$/u
const lineAt = (text: string, at: number) => text.slice(0, at).split('\n').length

/**
 * A local that the compiler has not seen, because it was written after the last check that got that far:
 * `let v: T = …` is a `T`, and `const v = json.object()` what the right side gives, followed in the sources
 * as after a dot. Nothing is guessed: if the right side cannot be followed, there is no type.
 */
function written(w: World, name: string, at: number, depth: number): Ref | undefined {
  if (depth > 4) return undefined
  const clean = code(w.text)
  const declared = (part: string) => part.split(':')[0]!.trim() === name
  const found = [...clean.slice(0, at).matchAll(/\b(?:let|const|mutable)\s+([^=\n;]+?)\s*=(?!=)/gu)].reverse().find((m) => split(m[1]!).some(declared))
  if (!found) return undefined
  const names = split(found[1]!)
  const position = names.findIndex(declared)
  const part = names[position]!
  if (part.includes(':')) return { kind: 'value', type: part.slice(part.indexOf(':') + 1).trim(), module: w.file }
  // the right side: up to the end of the line, or a `;`, outside brackets
  const from = found.index! + found[0].length
  let end = from
  for (let open = 0; end < clean.length; end++) {
    const c = clean[end]!
    if ('([{'.includes(c)) open++
    else if (')]}'.includes(c)) open--
    else if ((c === '\n' || c === ';') && open <= 0) break
  }
  const right = w.text.slice(from, end).trim()
  if (!right) return undefined
  let ref: Ref | undefined
  const made = /^new\s+([\p{L}_][\p{L}\p{N}_.]*)\s*\(/u.exec(right)
  if (made) ref = { kind: 'value', type: made[1]!, module: w.file }
  else {
    const chain = chainBefore(w.text, clean, from + w.text.slice(from, end).trimEnd().length)
    if (chain && !(chain.steps[0]?.name === name && !chain.literal)) ref = follow(w, chain, lineAt(w.text, from), from, depth + 1)
  }
  if (!ref || ref.kind !== 'value' || names.length < 2) return ref
  // `const v, err = f()`: a part of `(T, error)`
  const parts = /^\((.*)\)$/.exec(ref.type.trim())
  const type = parts && split(parts[1]!)[position]
  return type ? { ...ref, type } : undefined
}

/** The type of a name used at `at`: what the compiler said, or else what is written above it. */
function refOfName(w: World, name: string, at: number, depth = 0): Ref | undefined {
  const type = typeOf(w, name, lineAt(w.text, at))
  if (type) return { kind: 'value', type, module: w.file }
  return NAME.test(name) ? written(w, name, at, depth) : undefined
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
    const local = first.call ? undefined : at === undefined ? typeOf(w, first.name, line) : undefined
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

/** The names that can be used at `at` without a dot: the parameters and locals written above it in its function. */
export function localsAt(w: World, at: number): { name: string; type?: string }[] {
  const clean = code(w.text)
  const inside = declarations(w.text).filter((d) => (d.kind === 'function' || d.kind === 'method') && d.start < at && (d.stop >= at || d.stop <= d.start)).at(-1)
  const out = new Map<string, string | undefined>()
  const add = (name: string) => {
    if (!NAME.test(name) || out.has(name)) return
    const ref = refOfName(w, name, at)
    out.set(name, ref?.kind === 'value' ? ref.type.replace(/\$m\d+/g, '') : undefined)
  }
  for (const p of (inside && signature(inside.detail)?.params) ?? []) add(p.split(':')[0]!.trim())
  const body = clean.slice(inside ? clean.lastIndexOf('\n', inside.start) + 1 : 0, at)
  for (const m of body.matchAll(/\b(?:let|const|mutable)\s+([^=\n;]+?)\s*=(?!=)/gu)) for (const n of split(m[1]!)) add(n.split(':')[0]!.trim())
  for (const m of body.matchAll(/\bfor\s+([^{\n]+?)\s+in\b/gu)) for (const n of m[1]!.split(',')) add(n.trim())
  for (const m of body.matchAll(/\bfn\s*\(([^)]*)\)/gu)) for (const p of split(m[1]!)) add(p.split(':')[0]!.trim())
  // the word being written is not a local yet
  let word = at
  while (word > 0 && WORD.test(clean[word - 1]!)) word--
  const typing = clean.slice(word, at)
  return [...out].filter(([n]) => n !== typing).map(([name, type]) => ({ name, type }))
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
