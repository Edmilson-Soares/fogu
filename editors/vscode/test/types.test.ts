import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import * as types from '../src/types.ts'
import * as core from '../src/core.ts'

const fogu = process.env.FOGU || join(import.meta.dirname, '../../../bin/fogu')
const skip = !existsSync(fogu) && 'bin/fogu does not exist'
const folder = mkdtempSync(join(tmpdir(), 'fogu-types-'))
writeFileSync(join(folder, 'shapes.fg'), '// Shapes.\n\n// A square.\nexport struct Square {\n    side: int = 1\n    // Its area.\n    area(): int { return self.side * self.side }\n}\nexport fn square(side: int): Square {\n    let s = new Square()\n    s.side = side\n    return s\n}\n')
const file = join(folder, 'main.fg')

const VALID = `import std from "fogu:std"
import { fs } from "fogu:io"
import * as process from "fogu:process"
import { json } from "fogu:std"
import * as shapes from "./shapes"

struct Person {
    name: String = "Ana"
    tags: list<String> = []
    // Says hello.
    greet(to: str): String { return "hi " + to }
}

fn make(): Person { return new Person() }

fn main() {
    let p = new Person()
    const stat = fs.stat("/")?
    const s = std.net.tcp.server("127.0.0.1:0")?
    const square = shapes.square(2)
    const words = "a b".split(" ")
    const out = process.run("ls", ["/"])?
    print(p.name, stat.size, s.addr(), square.side, words, out.code, json.parse("1")?.kind(), make().name, process.os)
    // here
}
`

/** The text being written has `line` where the comment is; the types are from before. */
function world(line: string): { w: types.World; at: number } {
  const standard = JSON.parse(execFileSync(fogu, ['modules'], { encoding: 'utf8', maxBuffer: 1 << 24 })) as Record<string, string>
  const r = spawnSync(fogu, ['check', '--json', '--types', '--stdin', file], { input: VALID, encoding: 'utf8' })
  const info = types.parseInfo(r.stdout)
  assert.ok(info, r.stdout + r.stderr)
  const text = VALID.replace('// here', line.replace('|', ''))
  const read = (path: string) => (existsSync(path) ? readFileSync(path, 'utf8') : undefined)
  return { w: { file, text, info, standard, read }, at: VALID.indexOf('// here') + line.indexOf('|') }
}

const after = (line: string) => {
  const { w, at } = world(line)
  return types.completions(w, at)?.map((m) => m.name) ?? []
}

test('after a dot: interfaces, and what embed gives', { skip }, () => {
  const text = 'interface Named {\n    name: String\n    label(): String\n}\nstruct Base {\n    id: int = 7\n    name: String = "b"\n    show(): String { return "x" }\n}\nstruct User {\n    embed Base\n    name: String = "u"\n    label(): String { return "l" }\n}\nfn tell(n: Named) { print(n.label()) }\nfn all(l: list<Named>) { for x in l { print(x.label()) } }\nfn main() {\n    let u = new User()\n    all([new User()])\n    tell(u)\n    print(u.id)\n}\n'
  const r = spawnSync(fogu, ['check', '--json', '--types', '--stdin', file], { input: text, encoding: 'utf8' })
  const info = types.parseInfo(r.stdout)
  assert.ok(info, r.stdout + r.stderr)
  const w: types.World = { file, text, info, standard: {}, read: () => undefined }
  const at = (what: string) => types.completions(w, text.indexOf(what) + what.length)?.map((m) => `${m.name}:${m.detail}`) ?? []
  const user = at('print(u.')
  assert.deepEqual(user.map((m) => m.split(':')[0]).sort(), ['id', 'label', 'name', 'show'])
  assert.ok(user.some((m) => m.includes('"u"')) && !user.some((m) => m.includes('"b"')), user.join('\n'))
  assert.deepEqual(at('print(x.').map((m) => m.split(':')[0]).sort(), ['label', 'name'])
  assert.deepEqual(at('print(n.').map((m) => m.split(':')[0]).sort(), ['label', 'name'])
})

test('what comes after a dot', { skip }, () => {
  const has = (line: string, ...names: string[]) => {
    const all = after(line)
    for (const name of names) assert.ok(all.includes(name), `${line} has ${name}: ${all}`)
  }
  has('std.|', 'io', 'net', 'math', 'json', 'time')
  has('std.io.|', 'fs', 'path', 'process', 'system')
  has('std.io.fs.re|', 'readText', 'stat', 'glob')
  has('std.net.tcp.|', 'server', 'connect', 'Stream')
  has('process.stdin.|', 'readLine', 'isTerminal')
  has('stat.|', 'size', 'isDir', 'modified')
  has('s.|', 'accept', 'close')
  has('s.accept()?.|', 'readLine', 'write')
  has('out.stdout.|', 'trim', 'split', 'len')
  has('out.stdout.lines().|', 'join', 'push', 'first')
  has('out.stdout.lines()[0].|', 'upper')
  has('fs.readText("a.b")?.|', 'trim', 'replace')
  has('"text".|', 'upper')
  has('p.|', 'name', 'tags', 'greet')
  has('p.tags[0].|', 'lower')
  has('make().name.|', 'trim')
  has('square.|', 'side', 'area')
  has('shapes.|', 'square', 'Square')
  has('std.time.date(2026, 1, 1, 0, 0, 0)?.|', 'year', 'format')
  assert.deepEqual(after('0..|'), [])
  assert.ok(!after('std.io.fs.|').includes('text'), 'only what is exported')
})

test('what a name is', { skip }, () => {
  const at = (line: string) => {
    const { w, at } = world(line)
    return types.describe(w, at)
  }
  const read = at('fs.re|adText("x")')!
  assert.equal(read.detail, 'fn readText(path: str): (String, error)')
  assert.equal(read.module, 'fogu:fs')
  assert.ok(at('process.ru|n("a", [])')!.doc.includes('Runs a program'))
  assert.equal(at('sta|t.size')!.detail, 'stat: Stat')
  assert.equal(at('stat.si|ze')!.kind, 'field')
  assert.equal(at('"a".slic|e(1)')!.detail, 'slice(from: int, to: int): String')
  assert.equal(at('p.gre|et("x")')!.doc, 'Says hello.')
  assert.equal(at('square.are|a()')!.doc, 'Its area.')
  assert.ok(at('std.i|o')!.doc.includes('fogu:io'))
})

test('the arguments of a call', { skip }, () => {
  const at = (line: string) => {
    const { w, at } = world(line)
    const call = types.callAt(w, at)
    return call && [call.member.name, types.signature(call.member.detail)!.params[call.argument]]
  }
  assert.deepEqual(at('fs.copy("a", |'), ['copy', 'to: str'])
  assert.deepEqual(at('std.net.tcp.connectWithin("a,b(", 5|'), ['connectWithin', 'ms: int'])
  assert.deepEqual(at('p.greet(|'), ['greet', 'to: str'])
  assert.deepEqual(at('new process.Command(|'), ['Command', 'program: String'])
  assert.equal(at('[1, |'), undefined)
})

/**
 * What a hover on the last `word` of `v2` says after a check of `v1` and then of `v2`, as the extension does it:
 * the types of the last check only, and what is written for the rest. `old` is what it said of `v1`: when `v2`
 * does not compile, the answer is the right type or nothing, never `old`.
 */
function stale(v1: string, v2: string, word: string, right: string, from = file): void {
  const check = (text: string) => {
    const r = spawnSync(fogu, ['check', '--json', '--types', '--stdin', from], { input: text, encoding: 'utf8' })
    return types.parseInfo(r.stdout) ?? { types: [], modules: [] }
  }
  const hover = (text: string) => types.describe({ file: from, text, info: check(text), standard: {}, read: (p) => (existsSync(p) ? readFileSync(p, 'utf8') : undefined) }, text.lastIndexOf(word) + 1)?.detail
  const old = hover(v1)
  const now = hover(v2)
  assert.notEqual(old, right, `the case shows a change: ${old}`)
  assert.ok(now === right || now === undefined || now === word.replace(/\W.*$/, ''), `${JSON.stringify(v2)}: ${now}, not ${right} or nothing (it was ${old})`)
}

test('no stale type after a check that stopped at an error (the cases of the review)', { skip }, () => {
  // A: an error in the syntax, and the value changed
  stale('fn main() {\n  let x = 1\n  print(x)\n}\n', 'fn main() {\n  let x = "hi"\n  print(x)\n  print(\n}\n', 'x)', 'x: str')
  // B: the type is written
  stale('fn main() {\n  let x = 1\n  print(x)\n}\n', 'fn main() {\n  let x: String = "hi"\n  print(x)\n  let y: int = "a"\n}\n', 'x)', 'x: String')
  // C: a type error above, and a later local changed
  stale('fn main() {\n  let a = 1\n  let x = 1\n  print(x)\n}\n', 'fn main() {\n  let a: int = "s"\n  let x = "now a string"\n  print(x)\n}\n', 'x)', 'x: str')
  // D: lines moved, and a local of the same name in another function
  stale('fn f() {\n  let x = 1\n  print(x)\n}\nfn main() {\n  let x = "s"\n  print(x)\n}\n', 'fn f() {\n  let x = 1\n  print(x)\n}\n\n\n\nfn main() {\n  let q: int = "e"\n  let x = 2.5\n  print(x)\n}\n', 'x)', 'x: float')
  // E: the check stopped before the local
  stale('fn main() {\n  let a = 1\n  let x = 1\n  print(a, x)\n}\n', 'fn main() {\n  let a = 1\n  print(a)\n  let b: int = "e"\n  let x = "s"\n  print(x)\n}\n', 'x)', 'x: str')
  // F: the local is now something else
  stale('fn main() {\n  let a = 1\n  let count = 1\n  print(a, count)\n}\nstruct Thing { n: int = 0 }\n', 'fn main() {\n  let a = 1\n  print(a)\n  let b: int = "e"\n  let count = new Thing()\n  print(count)\n}\nstruct Thing { n: int = 0 }\n', 'count)', 'count: Thing')
  // G: a declaration on two lines
  stale('fn main() {\n  let x =\n    1\n  print(x)\n}\n', 'fn main() {\n  let x =\n    "s"\n  print(x)\n  print(\n}\n', 'x)', 'x: str')
  // I: what it comes from changed: the return type of a function
  stale('fn f(): int { return 1 }\nfn main() {\n  let x = f()\n  print(x)\n}\n', 'fn f(): str { return "a" }\nfn main() {\n  let x = f()\n  print(x)\n  print(\n}\n', 'x)', 'x: str')
  // J: the type of a parameter
  stale('fn g(a: int) {\n  let x = a\n  print(x)\n}\nfn main() {}\n', 'fn g(a: str) {\n  let x = a\n  print(x)\n  print(\n}\nfn main() {}\n', 'x)', 'x: str')
  // K: the type of a field
  stale('struct P { n: int = 0 }\nfn main() {\n  let p = new P()\n  let x = p.n\n  print(x)\n}\n', 'struct P { n: str = "" }\nfn main() {\n  let p = new P()\n  let x = p.n\n  print(x)\n  print(\n}\n', 'x)', 'x: str')
  // L: a constant
  stale('const K = 1\nfn main() {\n  let x = K\n  print(x)\n}\n', 'const K = "a"\nfn main() {\n  let x = K\n  print(x)\n  print(\n}\n', 'x)', 'x: str')
  // an imported file changed, and has an error now
  const dir = mkdtempSync(join(tmpdir(), 'fogu-stale-'))
  const main = join(dir, 'main.fg')
  const uses = 'import * as dep from "./dep"\nfn main() {\n  let x = dep.f()\n  print(x)\n}\n'
  writeFileSync(join(dir, 'dep.fg'), 'export fn f(): int { return 1 }\n')
  const r = spawnSync(fogu, ['check', '--json', '--types', '--stdin', main], { input: uses, encoding: 'utf8' })
  const before = types.describe({ file: main, text: uses, info: types.parseInfo(r.stdout)!, standard: {}, read: (p) => readFileSync(p, 'utf8') }, uses.lastIndexOf('x)') + 1)?.detail
  assert.equal(before, 'x: int')
  writeFileSync(join(dir, 'dep.fg'), 'export fn f(): str { return "a" }\nfn broken( {\n')
  const after = spawnSync(fogu, ['check', '--json', '--types', '--stdin', main], { input: uses, encoding: 'utf8' })
  assert.ok(core.parseReport(after.stdout), 'the import has an error')
  const now = types.describe({ file: main, text: uses, info: types.parseInfo(after.stdout) ?? { types: [], modules: [] }, standard: {}, read: (p) => readFileSync(p, 'utf8') }, uses.lastIndexOf('x)') + 1)?.detail
  assert.ok(now === 'x: str' || now === undefined || now === 'x', `the imported file changed: ${now}`)
})

test('the types of the last check follow the lines that moved, and lines that changed have none', { skip }, () => {
  const v1 = 'fn f() {\n    let x = 1\n    print(x)\n}\n\nfn main() {\n    let x = "s"\n    print(x)\n    f()\n}\n'
  const r = spawnSync(fogu, ['check', '--json', '--types', '--stdin', file], { input: v1, encoding: 'utf8' })
  const info = types.parseInfo(r.stdout)!
  const hover = (text: string, nth: number) => {
    let at = -1
    for (let i = 0; i <= nth; i++) at = text.indexOf('print(x)', at + 1)
    return types.describe({ file, text, info: types.shift(info, v1, text), standard: {}, read: () => undefined }, at + 6)?.detail
  }
  // five lines above, before any check
  const moved = '// a\n// b\n// c\n// d\n// e\n' + v1
  assert.equal(hover(moved, 0), 'x: int')
  assert.equal(hover(moved, 1), 'x: str')
  // main above f: what the check said is not used, what is written is
  const swapped = '// a\nfn main() {\n    let x = "s"\n    print(x)\n    f()\n}\n\nfn f() {\n    let x = 1\n    print(x)\n}\n'
  assert.equal(hover(swapped, 0), 'x: str')
  assert.equal(hover(swapped, 1), 'x: int')
  assert.deepEqual(types.shift(info, v1, swapped).types.filter((t) => t[0] === 'x'), [])
})

test('without any type of the compiler: parameters with a written type, and closures', { skip }, () => {
  const standard = JSON.parse(execFileSync(fogu, ['modules'], { encoding: 'utf8', maxBuffer: 1 << 24 })) as Record<string, string>
  const text = 'import * as http from "fogu:http"\n\nfn all(req: &http.Request): (http.Response, error) {\n    req.\n}\n\nfn main() {\n    const double = fn(n: int): int { return n * 2 }\n    double(\n}\n'
  // a check of this text stops at a syntax error, and gives no types
  const w: types.World = { file, text, info: { types: [], modules: [] }, standard, read: () => undefined }
  const names = types.completions(w, text.indexOf('req.') + 4)?.map((m) => m.name) ?? []
  assert.ok(names.includes('json') && names.includes('params'), names.join(','))
  assert.equal(types.describe(w, text.lastIndexOf('double(') + 1)?.detail, 'double: fn(int): int')
  assert.match(types.callAt(w, text.lastIndexOf('double(') + 7)?.member.detail ?? '', /int/)
})

test('after an edit, before the next check: no type of before it (check on type), or one that says so (on save)', { skip }, () => {
  const cases: [string, string, string, string][] = [
    // the return type of f changed
    ['fn f(): int { return 1 }\nfn main() {\n    let x = f()\n    print(x)\n}\n', 'fn f(): str { return "a" }\nfn main() {\n    let x = f()\n    print(x)\n}\n', 'x)', 'x: str'],
    // a constant changed
    ['const K = 1\nfn main() {\n    let x = K\n    print(x)\n}\n', 'const K = "a"\nfn main() {\n    let x = K\n    print(x)\n}\n', 'x)', 'x: str'],
    // a new `let x` above a use that did not change
    ['fn main() {\n    let x = 1\n    print(x)\n}\n', 'fn main() {\n    let x = 1\n    let x = "s"\n    print(x)\n}\n', 'x)', 'x: str'],
  ]
  for (const [v1, v2, word, right] of cases) {
    const r = spawnSync(fogu, ['check', '--json', '--types', '--stdin', file], { input: v1, encoding: 'utf8' })
    const info = types.parseInfo(r.stdout)!
    const at = v2.lastIndexOf(word) + 1
    const last: types.Known = { info, text: v1 }
    // fogu.check = type: no types from the first changed line on, until the check comes back
    const now = types.describe({ file, text: v2, ...types.typesFor(last, v2, 'type'), standard: {}, read: () => undefined }, at)
    assert.ok(now?.detail === right || now?.detail === undefined || now?.detail === 'x', `${JSON.stringify(v2)}: ${now?.detail}`)
    // fogu.check = save: the types of the last check, moved, and said to be so
    const saved = types.describe({ file, text: v2, ...types.typesFor(last, v2, 'save'), standard: {}, read: () => undefined }, at)
    assert.ok(saved?.detail === right || saved?.doc === '(from the last check)', `${JSON.stringify(v2)}: ${saved?.detail} ${saved?.doc}`)
  }
})

test('closures and parameters from what is written: brackets matched, references kept', { skip }, () => {
  const text = 'struct P { n: int = 0 }\nfn g(p: &P, q: &mut P) {\n    print(p, q)\n}\nfn main() {\n    const h = fn(a: fn(int): int, b: map<str, int>): bool { return true }\n    const k = fn(xs: list<(int, str)>) { }\n    print(h, k)\n}\n'
  const w: types.World = { file, text, info: { types: [], modules: [] }, standard: {}, read: () => undefined }
  const hover = (word: string) => types.describe(w, text.lastIndexOf(word) + 1)?.detail
  assert.equal(hover('h, k'), 'h: fn(fn(int): int, map<str, int>): bool')
  assert.equal(hover('k)'), 'k: fn(list<(int, str)>)')
  assert.equal(hover('p, q'), 'p: &P')
  assert.equal(hover('q)'), 'q: &mut P')
})

test('completion right after typing a dot, before the next check, in both modes (typesFor, as the extension)', { skip }, () => {
  const standard = JSON.parse(execFileSync(fogu, ['modules'], { encoding: 'utf8', maxBuffer: 1 << 24 })) as Record<string, string>
  const cases: [string, string, string, string, string][] = [
    ['an index', 'fn main() {\n  let ts = ["a", "b"]\n  let t = ts[0]\n  print(t)\n}\n', '  t.\n', '  print(t)', 'upper'],
    ['a for variable', 'fn main() {\n  let ts = ["a", "b"]\n  for t in ts {\n    print(t)\n  }\n}\n', '    t.\n', '    print(t)', 'upper'],
    ['a closure parameter without a type', 'fn main() {\n  let ts = ["a", "b"]\n  ts.each(fn(t) {\n    print(t)\n  })\n}\n', '    t.\n', '    print(t)', 'upper'],
    ['the keys of a map', 'fn main() {\n  let m = {"a": 1}\n  let t = m.keys()\n  print(t)\n}\n', '  t.\n', '  print(t)', 'push'],
  ]
  for (const [name, v1, typed, before, expected] of cases) {
    const r = spawnSync(fogu, ['check', '--json', '--types', '--stdin', file], { input: v1, encoding: 'utf8' })
    const info = types.parseInfo(r.stdout)!
    const v2 = v1.replace(before, typed + before)
    const at = v2.indexOf(typed) + typed.length - 1
    const last: types.Known = { info, text: v1 }
    for (const mode of ['type', 'save']) {
      // what the extension uses, right after the edit, before the check of v2
      const w: types.World = { file, text: v2, ...types.typesFor(last, v2, mode), standard, read: () => undefined }
      const names = types.completions(w, at)?.map((m) => m.name) ?? []
      assert.ok(names.includes(expected), `${name}, ${mode}: ${names.join(',')}`)
    }
    // and VS Code is told to ask again while the check is on its way, and only then
    assert.equal(types.checkPending('type', true, true, last, v2), true)
    assert.equal(types.checkPending('type', true, true, { info, text: v2 }, v2), false)
    assert.equal(types.checkPending('save', true, true, last, v2), false)
    assert.equal(types.checkPending('type', false, true, last, v2), false, 'no fogu that can check')
    assert.equal(types.checkPending('type', true, false, undefined, v2), false, 'an untitled file')
  }
})

test('a name of the top level is not typed by a local of the same name in another function', { skip }, () => {
  // main does not use n: its only uses after line 1 are those of the local of f
  const good = 'const n = [1, 2]\nfn f() {\n  let n = "s"\n  print(n)\n}\nfn main() {\n  print(1)\n}\n'
  const r = spawnSync(fogu, ['check', '--json', '--types', '--stdin', file], { input: good, encoding: 'utf8' })
  const info = types.parseInfo(r.stdout)!
  const text = good.replace('print(1)', 'n.')
  const w: types.World = { file, text, info, standard: {}, read: () => undefined }
  const names = types.completions(w, text.lastIndexOf('n.') + 2)?.map((m) => m.name) ?? []
  assert.ok(names.includes('push'), names.join(','))
  // and in f, the local
  const inF = good.replace('  print(n)\n}\nfn main', '  n.\n}\nfn main')
  const local = types.completions({ ...w, text: inF }, inF.indexOf('n.\n') + 2)?.map((m) => m.name) ?? []
  assert.ok(local.includes('len') && !local.includes('push'), local.join(','))
})

test('locals written after the last check', { skip }, () => {
  const has = (line: string, ...names: string[]) => {
    const all = after(line)
    for (const name of names) assert.ok(all.includes(name), `${line} has ${name}: ${all}`)
  }
  // the right side is followed in the sources; a written type is taken as it is
  has('let v = json.parse("1")?\n    v.|', 'kind')
  has('const t, e = fs.stat("/")\n    t.|', 'size')
  has('let ws: list<String> = []\n    ws.|', 'push', 'join', 'clone', 'sort', 'map')
  has('let ws: []String = []\n    ws.|', 'push', 'join', 'clone', 'sort', 'map')
  has('let ps: []Person = []\n    ps[0].|', 'greet')
  has('let ls: [][]int = []\n    ls[0].|', 'push')
  // an array has a fixed length
  const array = after('let a: [int; 3] = [1, 2, 3]\n    a.|')
  for (const name of ['len', 'clone', 'sort', 'map']) assert.ok(array.includes(name), `[int; 3] has ${name}: ${array}`)
  for (const name of ['push', 'pop', 'sort_by']) assert.ok(!array.includes(name), `[int; 3] has no ${name}`)
  has('let m: map<str, int> = {}\n    m.|', 'get', 'clone')
  has('const q = new Person()\n    q.|', 'greet')
  // nothing is guessed: an unknown right side gives nothing
  assert.deepEqual(after('const u = nowhere()\n    u.|'), [])
  const { w, at } = world('const double = fn(n: int): int { return n * 2 }\n    const ok = true\n    d|')
  const locals = types.localsAt(w, at).map((l) => l.name)
  for (const name of ['p', 'stat', 's', 'square', 'words', 'out', 'double', 'n', 'ok']) assert.ok(locals.includes(name), `${name} in ${locals}`)
  assert.ok(!locals.includes('d'), 'the word being written')
  assert.equal(types.localsAt(w, at).find((l) => l.name === 'stat')?.type, 'Stat')
})

test('native functions and constructors', { skip }, () => {
  const { w } = world('native(1)')
  const text = w.text.replace('fn make()', '// From C.\nextern fn native(n: int): int\n\nfn make()')
  const found = types.describe({ ...w, text }, text.indexOf('native(1)') + 2)!
  assert.equal(found.detail, 'extern fn native(n: int): int')
  assert.ok(found.doc.startsWith('From C.') && found.doc.includes(types.NATIVE), found.doc)
  const call = (line: string) => {
    const { w, at } = world(line)
    return types.callAt(w, at)?.member.detail
  }
  assert.equal(call('new Person(|'), undefined)
  assert.equal(call('new process.Command(|'), 'new Command(program: String, args: list<String>)')
})
