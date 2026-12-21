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

test('the types of the last check, for what a check that stopped did not reach', () => {
  const text = 'fn main() {\n  let a = json.object()\n  let b = 1\n  let c = fs.stat("/")\n}\n'
  const before: types.Known = { info: { types: [['a', 2, 7, 'Json$m0'], ['b', 3, 7, 'int']], modules: ['fogu:json'] }, text }
  const now: types.Info = { types: [['b', 3, 7, 'str'], ['c', 4, 7, 'Stat$m1']], modules: ['fogu:time', 'fogu:fs'] }
  // a is above the error and written as it was: kept, and renumbered
  assert.deepEqual(types.merge(before, now, text, 5), {
    types: [['b', 3, 7, 'str'], ['c', 4, 7, 'Stat$m1'], ['a', 2, 7, 'Json$m2']],
    modules: ['fogu:time', 'fogu:fs', 'fogu:json'],
  })
  // the error is above it: dropped
  assert.deepEqual(types.merge(before, now, text, 2).types.map((t) => t[0]), ['b', 'c'])
  // lines were added above it: kept, on its new line
  const moved = '\n\n' + text
  assert.deepEqual(types.merge(before, now, moved, 9).types.at(-1), ['a', 4, 7, 'Json$m2'])
  // its declaration changed: dropped
  assert.deepEqual(types.merge(before, now, text.replace('json.object()', '1'), 5).types.map((t) => t[0]), ['b', 'c'])
  assert.equal(types.merge(undefined, now, text, 1), now)
})

/** What a hover on the last `word` of `v2` says, with the types of a check of `v1` and of a check of `v2`. */
function stale(v1: string, v2: string, word: string): string | undefined {
  const check = (text: string) => {
    const r = spawnSync(fogu, ['check', '--json', '--types', '--stdin', file], { input: text, encoding: 'utf8' })
    return { report: core.parseReport(r.stdout), info: types.parseInfo(r.stdout)! }
  }
  const [a, b] = [check(v1), check(v2)]
  const info = b.report ? types.merge({ info: a.info, text: v1 }, b.info, v2, b.report.line) : b.info
  return types.describe({ file, text: v2, info, standard: {}, read: () => undefined }, v2.lastIndexOf(word) + 1)?.detail
}

test('no stale type after a check that stopped at an error (the cases of the review)', { skip }, () => {
  // A: an error in the syntax, and the value changed
  assert.equal(stale('fn main() {\n  let x = 1\n  print(x)\n}\n', 'fn main() {\n  let x = "hi"\n  print(x)\n  print(\n}\n', 'x)'), 'x: str')
  // B: the type is written
  assert.equal(stale('fn main() {\n  let x = 1\n  print(x)\n}\n', 'fn main() {\n  let x: String = "hi"\n  print(x)\n  let y: int = "a"\n}\n', 'x)'), 'x: String')
  // C: a type error above, and a later local changed
  assert.equal(stale('fn main() {\n  let a = 1\n  let x = 1\n  print(x)\n}\n', 'fn main() {\n  let a: int = "s"\n  let x = "now a string"\n  print(x)\n}\n', 'x)'), 'x: str')
  // D: lines moved, and a local of the same name in another function
  assert.equal(stale('fn f() {\n  let x = 1\n  print(x)\n}\nfn main() {\n  let x = "s"\n  print(x)\n}\n', 'fn f() {\n  let x = 1\n  print(x)\n}\n\n\n\n\n\nfn main() {\n  let q: int = "e"\n  let x = 2.5\n  print(x)\n}\n', 'x)'), 'x: float')
  // E: the check stopped before the local
  assert.equal(stale('fn main() {\n  let a = 1\n  let x = 1\n  print(a, x)\n}\n', 'fn main() {\n  let a = 1\n  print(a)\n  let b: int = "e"\n  let x = "s"\n  print(x)\n}\n', 'x)'), 'x: str')
  // F: the local is now something else
  assert.equal(stale('fn main() {\n  let a = 1\n  let count = 1\n  print(a, count)\n}\n', 'fn main() {\n  let a = 1\n  print(a)\n  let b: int = "e"\n  let count = new Thing()\n  print(count)\n}\nstruct Thing { n: int = 0 }\n', 'count)'), 'count: Thing')
})

test('completion without a dot is fast on a big file', () => {
  // 10k lines, 400 locals each made from the one before
  let body = ''
  for (let i = 0; i < 400; i++) body += `  let v${i} = v${Math.max(0, i - 1)}.next()\n`
  let head = ''
  for (let f = 0; f < 24; f++) head += `fn f${f}() {\n${body}}\n`
  // a new text each time, as when typing; the best of three, as the machine may be busy
  let took = Infinity
  for (const typed of ['v', 'va', 'val']) {
    const text = `${head}fn main() {\n${body}  ${typed}\n}\n`
    assert.ok(text.split('\n').length > 10_000)
    const at = text.lastIndexOf('\n}\n')
    const w: types.World = { file: '/x/main.fg', text, info: { types: [], modules: [] }, standard: {}, read: () => undefined }
    const start = performance.now()
    const locals = types.localsAt(w, at)
    // and the types of the first items that are shown
    for (const l of locals.slice(0, 50)) types.typeAt(w, l.name, at)
    took = Math.min(took, performance.now() - start)
    assert.equal(locals.length, 400)
  }
  assert.ok(took < 100, `${took} ms`)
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
