import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import * as core from '../src/core.ts'

const here = import.meta.dirname
const lang = join(here, '../../..')
const fogu = process.env.FOGU || join(lang, 'bin/fogu')

test('the extension has the version of the compiler', () => {
  const version = readFileSync(join(lang, 'src/driver/cli.rs'), 'utf8').match(/const VERSION: &str = "([^"]+)"/)?.[1]
  assert.ok(version)
  for (const file of ['package.json', 'package-lock.json']) {
    assert.equal(JSON.parse(readFileSync(join(here, '..', file), 'utf8')).version, version, file)
  }
})

test('declarations: the top level and the members of structs', () => {
  const text = [
    '// fn comment()',
    'export const limit = 10',
    'export struct Conta {',
    '    saldo: int',
    '    new(saldo: int) { self.saldo = saldo }',
    '    fn soma(n: int): int { let local = 1 return self.saldo + n }',
    '}',
    'let text = "fn no() {"',
    'fn main() {',
    '    let inner = { "a": 1 }',
    '    print(`${new Conta(1).soma(2)} }`)',
    '}',
    'fn depois() { }',
  ].join('\n')
  const found = core.declarations(text).map((d) => `${d.parent ?? ''}.${d.name}:${d.kind}`)
  assert.deepEqual(found, ['.limit:constant', '.Conta:struct', 'Conta.saldo:field', 'Conta.new:method', 'Conta.soma:method', '.text:variable', '.main:function', '.depois:function'])
  const main = core.declarations(text).find((d) => d.name === 'main')!
  assert.equal(text.slice(main.start, main.end), 'main')
  assert.ok(text.slice(main.start, main.stop).endsWith('}`)\n}'))
})

test('declarations: interfaces, and embed', () => {
  const text = 'interface Shape {\n    area(): float\n}\nstruct Base { id: int = 0 }\nstruct Square {\n    embed Base\n    side: float = 1.0\n    area(): float { return self.side }\n}\n'
  const found = core.declarations(text).map((d) => `${d.parent ?? ''}.${d.name}:${d.kind}`)
  assert.deepEqual(found, ['.Shape:struct', 'Shape.area:method', '.Base:struct', 'Base.id:field', '.Square:struct', 'Square.side:field', 'Square.area:method'])
})

test('main and imports', () => {
  assert.ok(core.hasMain('fn main() { }'))
  assert.ok(core.isProgram('const a = 1\nprint(a)\n') && core.isProgram('fn main() { }') && core.isProgram('for i in 0..2 {\n  print(i)\n}'))
  assert.ok(!core.isProgram('import { a } from "./m"\nexport const b = [\n  a(1),\n]\nfn f() {\n  print(b)\n}\nstruct S { a: int = 1 }\nextern fn g(\n  a: int,\n)\n// print(1)\nconst t = `\nprint(1)\n`'))
  assert.ok(!core.hasMain('// fn main()\nfn mainly() { }\nconst a = "\\nfn main()"'))
  const [a, b, c] = core.imports('import { x, y as z } from "./m"\nimport * as m from "../n"\nimport k from "pkg"')
  assert.deepEqual([...a!.names], [['x', 'x'], ['z', 'y']])
  assert.deepEqual([b!.modules, b!.path, c!.modules, c!.path], [['m'], '../n', ['k'], 'pkg'])
})

test('where fogu is', () => {
  const home = mkdtempSync(join(tmpdir(), 'fogu-vscode-'))
  assert.equal(core.findFogu('', { HOME: home, PATH: '/nothing' }), undefined)
  assert.equal(core.findFogu('~/x/fogu', { HOME: home }), join(home, 'x/fogu'))
  mkdirSync(join(home, '.fogu/bin'), { recursive: true })
  writeFileSync(join(home, '.fogu/bin/fogu'), '')
  chmodSync(join(home, '.fogu/bin/fogu'), 0o755)
  assert.equal(core.findFogu('', { HOME: home, PATH: '/nothing' }), join(home, '.fogu/bin/fogu'))
})

test('the version of fogu', () => {
  assert.deepEqual(core.parseVersion('fogu 0.9.0-beta.1\n'), { major: 0, minor: 9, patch: 0, text: '0.9.0-beta.1' })
  assert.equal(core.parseVersion('Fogu 0.8.12')?.text, '0.8.12')
  assert.equal(core.supported(core.parseVersion('fogu 0.8.12')), false)
  assert.equal(core.supported(core.parseVersion('fogu 0.9.0-beta.1')), true)
  assert.equal(core.supported(core.parseVersion('fogu 1.0.0')), true)
  assert.equal(core.supported(undefined), false)
  // what 0.8.9 prints: the bare version
  assert.equal(core.parseVersion('0.8.9\n')?.text, '0.8.9')
  assert.equal(core.supported(core.parseVersion('0.8.9\n')), false)
  assert.equal(core.parseVersion('fogu 0.9')?.text, '0.9')
  assert.equal(core.parseVersion('error: unknown flag --version\n'), undefined)
})

test('imports of packages and of files', () => {
  for (const spec of ['greet', 'greet/extra', '@ana/greet', '@ana/greet/x.fg', 'a.b-c_d']) assert.ok(core.isPackageImport(spec), spec)
  for (const spec of ['./a', '../a', 'fogu:fs', '-x', '.x', '@ana', 'a/../b', 'a"b', '']) assert.ok(!core.isPackageImport(spec), spec)
  const root = mkdtempSync(join(tmpdir(), 'fogu-vscode-'))
  writeFileSync(join(root, 'a.fg'), '')
  writeFileSync(join(root, 'b.txt'), '')
  const from = join(root, 'main.fg')
  assert.equal(core.moduleFile(from, './a'), join(root, 'a.fg'))
  assert.equal(core.moduleFile(from, './a.fg'), join(root, 'a.fg'))
  assert.equal(core.moduleFile(from, './b.txt'), join(root, 'b.txt'))
  assert.equal(core.moduleFile(from, './c'), undefined)
  assert.ok(core.samePath(join(root, 'a.fg'), join(root, '.', 'a.fg')))
  assert.ok(!core.samePath(join(root, 'a.fg'), join(root, 'b.txt')))
})

// FOGU_CASE_VOLUME: a folder on a case-sensitive volume, such as a case-sensitive APFS disk image under /Volumes
const cased = process.env.FOGU_CASE_VOLUME
test('paths that differ in case, on a case-sensitive volume', { skip: !cased && 'set FOGU_CASE_VOLUME' }, () => {
  const root = mkdtempSync(join(cased!, 'fogu-case-'))
  writeFileSync(join(root, 'A.fg'), '')
  writeFileSync(join(root, 'a.fg'), '')
  // two files
  assert.equal(core.samePath(join(root, 'A.fg'), join(root, 'a.fg')), false)
  // and names that do not exist yet
  assert.equal(core.samePath(join(root, 'B.fg'), join(root, 'b.fg')), false)
})

test('paths that differ in case, on the volume of the temporary folder', () => {
  const root = mkdtempSync(join(tmpdir(), 'fogu-case-'))
  writeFileSync(join(root, 'A.fg'), '')
  const insensitive = existsSync(join(root, 'a.fg'))
  assert.equal(core.samePath(join(root, 'A.fg'), join(root, 'a.fg')), insensitive)
  assert.equal(core.samePath(join(root, 'B.fg'), join(root, 'b.fg')), insensitive)
})

test('errors of the compiler', { skip: !existsSync(fogu) && 'build the compiler first: scripts/install.sh' }, () => {
  const check = (text: string) => core.parseReport(spawnSync(fogu, ['check', '--json', '--stdin', 'new.fg'], { input: text, encoding: 'utf8' }).stdout)
  assert.equal(check('fn main() { }'), undefined)
  // the types come in a line of their own, also when there is no error
  assert.equal(core.parseReport(spawnSync(fogu, ['check', '--json', '--types', '--stdin', 'new.fg'], { input: 'fn main() { }', encoding: 'utf8' }).stdout), undefined)
  const r = check('fn main() {\n    print(missing)\n}\n')!
  assert.deepEqual([r.file, r.line, r.column, r.endColumn], ['new.fg', 2, 11, 18])
  const root = mkdtempSync(join(tmpdir(), 'fogu-vscode-'))
  execFileSync(fogu, ['new', 'app'], { cwd: root })
  assert.equal(core.entryOf(core.projectOf(join(root, 'app/src/other.fg'))!), join(root, 'app/main.fg'))
  writeFileSync(join(root, 'app/fogu.json'), '{ "entry": "src/b.fg" }')
  assert.equal(core.entryOf(join(root, 'app')), join(root, 'app/src/b.fg'))
  writeFileSync(join(root, 'app/fogu.json'), '{ "entry": ')
  assert.equal(core.entryOf(join(root, 'app')), join(root, 'app/main.fg'))
})

test('warnings are not errors', { skip: !existsSync(fogu) && 'build the compiler first: scripts/install.sh' }, () => {
  // a fogu that also prints a warning, before and after what the real one prints
  const root = mkdtempSync(join(tmpdir(), 'fogu-vscode-'))
  const warns = join(root, 'fogu')
  const warning = '{"file":"new.fg","line":1,"column":1,"endLine":1,"endColumn":3,"message":"careful","severity":"warning"}'
  writeFileSync(warns, `#!/bin/sh\necho '${warning}'\n"${fogu}" "$@"\ns=$?\necho '${warning}'\nexit $s\n`)
  chmodSync(warns, 0o755)
  const check = (text: string) => spawnSync(warns, ['check', '--json', '--types', '--stdin', 'new.fg'], { input: text, encoding: 'utf8' }).stdout
  const fine = check('fn main() { }')
  assert.equal(core.parseReport(fine), undefined)
  assert.deepEqual(core.parseWarnings(fine).map((w) => w.message), ['careful', 'careful'])
  const bad = check('fn main() {\n    print(missing)\n}\n')
  assert.equal(core.parseReport(bad)?.line, 2)
  // a line that is not JSON, or not a report, is left out
  assert.equal(core.parseReport('{"types":[],"modules":[]}\n{oops\n'), undefined)
})

test('every snippet compiles', { skip: !existsSync(fogu) && 'build the compiler first: scripts/install.sh' }, () => {
  const snippets: Record<string, { prefix: string; body: string[] }> = JSON.parse(readFileSync(join(here, '../snippets/fogu.json'), 'utf8'))
  const top = new Set(['main', 'fn', 'fne', 'struct', 'structm', 'interface', 'import', 'importstd'])
  const before = 'const list = [1]\n  const value = 1\n  const condition = true\n  const channel = chan<int>(1)\n'
  for (const { prefix, body } of Object.values(snippets)) {
    if (prefix === 'import' || prefix === 'test' || prefix === 'it' || prefix === 'testfile') continue
    const rest = prefix === 'fn' || prefix === 'fnv' ? 'return n' : ''
    // ${1|a,b|} is its first choice, and $1 after it the same
    const text = body.join('\n').replace(/\$\{\d+\|([^,|]*)[^}]*\}/g, '$1').replace(/\$\{\d+:([^}]*)\}/g, '$1').replace(/\$\{1\}/g, 'fs').replace('$0', rest).replace(/\$\d+/g, '')
    const helper = 'fn call(): (int, error) { return 1, nil }\n'
    const file = prefix === 'main' ? text : top.has(prefix) ? `${text}\nfn main() { }` : `${helper}fn main() {\n  ${before}  {\n${text}\n}\n}`
    const r = spawnSync(fogu, ['check', '--json', '--stdin', 'new.fg'], { input: file, encoding: 'utf8' })
    assert.equal(r.stdout, '', `${prefix}:\n${file}`)
  }
})

// the grammar, with the engine that VS Code uses
const require = createRequire(import.meta.url)
const { Registry, INITIAL } = require('vscode-textmate') as typeof import('vscode-textmate')
const onig = require('vscode-oniguruma') as typeof import('vscode-oniguruma')

async function grammar() {
  await onig.loadWASM(readFileSync(require.resolve('vscode-oniguruma/release/onig.wasm')).buffer as ArrayBuffer).catch(() => {})
  const registry = new Registry({
    onigLib: Promise.resolve({ createOnigScanner: (p) => new onig.OnigScanner(p), createOnigString: (s) => new onig.OnigString(s) }),
    loadGrammar: async () => JSON.parse(readFileSync(join(here, '../syntaxes/fogu.tmLanguage.json'), 'utf8')),
  })
  return (await registry.loadGrammar('source.fogu'))!
}

test('grammar', async () => {
  const g = await grammar()
  const scope = (line: string, word: string) => {
    const at = line.indexOf(word)
    return g.tokenizeLine(line, INITIAL).tokens.find((t) => t.startIndex <= at && at < t.endIndex)!.scopes.at(-1)
  }
  assert.equal(scope('export fn soma(n: int): int {', 'soma'), 'entity.name.function.fogu')
  assert.equal(scope('fg work(c)', 'fg'), 'keyword.control.task.fogu')
  assert.equal(scope('    let fg = 1', 'fg'), 'variable.other.fogu')
  assert.equal(scope('const c = new m.Conta(1)', 'Conta'), 'entity.name.type.struct.fogu')
  assert.equal(scope('print(`a ${f(x)} b`)', 'f('), 'entity.name.function.call.fogu')
  assert.equal(scope('print(`a ${f(x)} b`)', ' b'), 'string.template.fogu')
  assert.equal(scope('print("// no")', '// no'), 'string.quoted.double.fogu')
  assert.equal(scope('case timeout(20ms) { }', '20ms'), 'constant.numeric.fogu')
  assert.equal(scope('let p: map<str, int>', 'map'), 'support.type.fogu')
  assert.equal(scope('x.default', 'default'), 'source.fogu')
  assert.equal(scope('fn add(c: &mut Counter) {', 'mut'), 'storage.modifier.mut.fogu')
  assert.equal(scope('inc(&mut c)', 'mut'), 'storage.modifier.mut.fogu')
  assert.equal(scope('let p: *mut int', 'mut'), 'storage.modifier.mut.fogu')
  assert.equal(scope('import { now } from "fogu:time"', 'from'), 'keyword.control.import.fogu')
})

test('no example leaves a string or a brace open', async () => {
  const g = await grammar()
  const folder = join(lang, 'examples')
  for (const file of readdirSync(folder).filter((f) => f.endsWith('.fg'))) {
    let state = INITIAL
    for (const line of readFileSync(join(folder, file), 'utf8').split('\n')) state = g.tokenizeLine(line, state).ruleStack
    assert.equal(state.depth, 1, file)
  }
})
