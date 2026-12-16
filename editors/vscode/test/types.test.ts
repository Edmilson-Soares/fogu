import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import * as types from '../src/types.ts'

const fogu = join(import.meta.dirname, '../../../bin/fogu')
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
