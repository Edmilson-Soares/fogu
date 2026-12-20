import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import * as types from '../src/types.ts'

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
  const before: types.Info = { types: [['a', 1, 1, 'Json$m0'], ['b', 2, 1, 'int']], modules: ['fogu:json'] }
  const now: types.Info = { types: [['b', 2, 1, 'str'], ['c', 3, 1, 'Stat$m1']], modules: ['fogu:time', 'fogu:fs'] }
  assert.deepEqual(types.merge(before, now), {
    types: [['b', 2, 1, 'str'], ['c', 3, 1, 'Stat$m1'], ['a', 1, 1, 'Json$m2']],
    modules: ['fogu:time', 'fogu:fs', 'fogu:json'],
  })
  assert.equal(types.merge(undefined, now), now)
})

test('locals written after the last check', { skip }, () => {
  const has = (line: string, ...names: string[]) => {
    const all = after(line)
    for (const name of names) assert.ok(all.includes(name), `${line} has ${name}: ${all}`)
  }
  // the right side is followed in the sources; a written type is taken as it is
  has('let v = json.parse("1")?\n    v.|', 'kind')
  has('const t, e = fs.stat("/")\n    t.|', 'size')
  has('let ws: list<String> = []\n    ws.|', 'push', 'join')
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
