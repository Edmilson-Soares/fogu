// Runs inside VS Code (see run.sh), with the fogu of the setting fogu.path, on the project in
// test/e2e/project: what someone who writes Fôgu sees. Each scenario is one row of the audit; with
// AUDIT=1 the rows are printed and nothing fails.
const vscode = require('vscode')
const assert = require('node:assert')
const fs = require('node:fs')
const path = require('node:path')
const { execFileSync } = require('node:child_process')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const audit = process.env.AUDIT === '1'
const rows = []
/** The files as they were, to see that each scenario leaves them so. */
const pristine = new Map()
async function scenario(name, body) {
  try {
    await body()
    rows.push(['works', name, ''])
  } catch (e) {
    rows.push(['FAILS', name, String(e.message ?? e).split('\n')[0].slice(0, 1500)])
  }
  for (const doc of vscode.workspace.textDocuments) {
    const before = pristine.get(doc.uri.toString())
    if (before !== undefined && doc.getText() !== before) {
      rows.push(['FAILS', `${name}: left ${path.basename(doc.fileName)} changed`, ''])
      const edit = new vscode.WorkspaceEdit()
      edit.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), before)
      await vscode.workspace.applyEdit(edit)
    }
  }
}

const text = (hover) => (hover ?? []).flatMap((h) => h.contents).map((c) => (typeof c === 'string' ? c : c.value)).join('\n')
const labels = (list) => (list?.items ?? []).map((i) => (typeof i.label === 'string' ? i.label : i.label.label))

async function until(what, get, ok, ms = 15000) {
  let value
  for (const end = Date.now() + ms; Date.now() < end; await sleep(200)) {
    value = await get()
    if (ok(value)) return value
  }
  throw new Error(`${what}: got ${JSON.stringify(value)?.slice(0, 600)}`)
}

async function test() {
  const folder = vscode.workspace.workspaceFolders[0].uri.fsPath
  const fogu = vscode.workspace.getConfiguration('fogu').get('path')
  const open = async (name) => {
    const doc = await vscode.workspace.openTextDocument(vscode.Uri.file(path.join(folder, name)))
    await vscode.window.showTextDocument(doc)
    if (['main.fg', 'app.fg', 'store.test.fg'].includes(name) && !pristine.has(doc.uri.toString())) pristine.set(doc.uri.toString(), doc.getText())
    return doc
  }
  /** The position of `|` in `marked`, a piece of the text that has it without `|`. */
  const at = (doc, marked, nth = 0) => {
    const plain = marked.replace('|', '')
    let i = -1
    for (let n = 0; n <= nth; n++) i = doc.getText().indexOf(plain, i + 1)
    assert.ok(i >= 0, `"${plain}" is in ${path.basename(doc.fileName)}`)
    // without a |, the start of the piece
    return doc.positionAt(i + Math.max(0, marked.indexOf('|')))
  }
  const hover = async (doc, marked, nth = 0) => text(await vscode.commands.executeCommand('vscode.executeHoverProvider', doc.uri, at(doc, marked, nth)))
  const complete = async (doc, pos, trigger) => labels(await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', doc.uri, pos, trigger))
  const replaceAll = async (doc, content) => {
    const edit = new vscode.WorkspaceEdit()
    edit.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), content)
    assert.ok(await vscode.workspace.applyEdit(edit))
  }
  /** Writes `line` before the line that has `before`, as if typed; the text comes back after `body`. */
  const typed = async (doc, before, line, body) => {
    const original = doc.getText()
    const start = doc.offsetAt(new vscode.Position(at(doc, before).line, 0))
    const edit = new vscode.WorkspaceEdit()
    edit.insert(doc.uri, doc.positionAt(start), line + '\n')
    assert.ok(await vscode.workspace.applyEdit(edit))
    try {
      // the end of what was typed
      return await body(doc.positionAt(start + line.length))
    } finally {
      await replaceAll(doc, original)
    }
  }
  const definition = async (name, doc, marked, check) => {
    await scenario(name, async () => {
      const found = await vscode.commands.executeCommand('vscode.executeDefinitionProvider', doc.uri, at(doc, marked))
      const l = found?.[0]
      assert.ok(l, 'a definition')
      const uri = l.uri ?? l.targetUri
      const range = l.range ?? l.targetSelectionRange ?? l.targetRange
      const target = await vscode.workspace.openTextDocument(uri)
      check(uri, target.lineAt(range.start.line).text)
    })
  }

  const main = await open('main.fg')
  await scenario('analysis: hover on a local gives its type once the file is open (store: Store)', async () => {
    await until('hover on store', () => hover(main, 'let st|ore = open()'), (h) => /Store/.test(h))
  })

  // ---- hover
  await scenario('hover: local of a std struct type (app: Server)', async () => {
    assert.match(await hover(main, 'let a|pp = http'), /app: Server/)
  })
  await scenario('hover: local from a tuple with an error (task: Task)', async () => {
    assert.match(await hover(main, 'const ta|sk, err'), /Task/)
  })
  await scenario('hover: error value (err: error)', async () => {
    assert.match(await hover(main, 'const task, e|rr'), /err: error/)
  })
  await scenario('hover: map local (counts: map<…>)', async () => {
    assert.match(await hover(main, 'const cou|nts'), /map</)
  })
  await scenario('hover: closure local (double: fn(int): int)', async () => {
    assert.match(await hover(main, 'const dou|ble'), /fn\(int\): int/)
  })
  await scenario('hover: parameter (req: &Request)', async () => {
    assert.match(await hover(main, 'fn all(re|q'), /Request/)
  })
  await scenario('hover: field of a struct of another file (task.title: String)', async () => {
    assert.match(await hover(main, 'task.ti|tle'), /title: String/)
  })
  await scenario('hover: method of a struct of another file, with its doc (store.find)', async () => {
    const h = await hover(main, 'store.fi|nd(1)')
    assert.match(h, /find\(id: int\): \(Task, error\)/)
    assert.match(h, /The task with this id/)
  })
  await scenario('hover: std function, whole signature (fs.readText)', async () => {
    assert.match(await hover(main, 'fs.read|Text'), /readText\(path: str\): \(String, error\)/)
  })
  await scenario('hover: method of a value returned by std (app.get)', async () => {
    assert.match(await hover(main, 'app.g|et('), /get\(/)
  })
  await scenario('hover: imported function, with its doc (open, from ./store)', async () => {
    const h = await hover(main, 'let store = op|en()')
    assert.match(h, /open\(\): Store/)
    assert.match(h, /A new, empty store/)
  })
  await scenario('hover: module name (http)', async () => {
    assert.match(await hover(main, 'let app = ht|tp'), /fogu:http/)
  })
  await scenario('hover: text method (name.upper)', async () => {
    assert.match(await hover(main, 'name.up|per'), /upper\(\): String/)
  })
  await scenario('hover: built-in function (print)', async () => {
    assert.match(await hover(main, 'pri|nt(double'), /print/)
  })
  await scenario('hover: optional return (first: String?)', async () => {
    assert.match(await hover(main, 'fn fir|st('), /String\?/)
  })

  // ---- completion after a dot, on a line that does not compile yet
  const dot = async (name, line, expected, before = '    print(double') => {
    await scenario(name, async () => {
      await typed(main, before, line, async (end) => {
        const got = await complete(main, end, '.')
        for (const e of expected) assert.ok(got.includes(e), `${e} in [${got.slice(0, 30).join(', ')}]`)
      })
    })
  }
  await dot('completion: struct of another file (store.)', '    store.', ['add', 'find', 'tasks'])
  await dot('completion: std struct from a std function (app. after http.server())', '    app.', ['get', 'post', 'listen', 'close'])
  await dot('completion: struct returned with an error (task.)', '    task.', ['title', 'id', 'toJson'])
  await dot('completion: text (name.)', '    name.', ['upper', 'split', 'trim', 'len'])
  await dot('completion: map (counts.)', '    counts.', ['has', 'get', 'keys'])
  await dot('completion: error (err.)', '    err.', ['message'])
  await dot('completion: std module (http.)', '    http.', ['server', 'client', 'json', 'problem'])
  await dot('completion: std module (fs.)', '    fs.', ['readText', 'writeText', 'exists'])
  await dot('completion: list parameter (words.)', '    words.', ['push', 'pop', 'len'], '    if words.len()')
  await dot('completion: json value (out. after json.array())', '    out.', ['push', 'setText', 'setInt'], '    return http.json(&out)')
  await dot('completion: parameter of a std type (req.)', '    req.', ['json', 'params'], '    return http.json(&out)')
  await dot('completion: chain (task.title.)', '    task.title.', ['upper'])
  await dot('completion: local declared in this edit, from a method with an error (const later = store.find(2)?; later.)', '    const later = store.find(2)?\n    later.', ['title', 'toJson'])
  await dot('completion: local declared in this edit, with a written type (let ws: list<String> = []; ws.)', '    let ws: list<String> = []\n    ws.', ['push', 'join'])
  await dot('completion: tuple local declared in this edit (const t3, e3 = store.find(3); t3.)', '    const t3, e3 = store.find(3)\n    t3.', ['title'])
  await dot('completion: local declared in this edit, of a std type (let v = json.object(); v.)', '    let v = json.object()\n    v.', ['setText'])

  await scenario('completion: nothing at all after a dot on an unknown type (const w = nowhere(); w.), no word suggestions either', async () => {
    assert.equal(vscode.workspace.getConfiguration('editor', { languageId: 'fogu' }).get('wordBasedSuggestions'), 'off')
    await typed(main, '    print(double', '    const w = nowhere()\n    w.', async (end) => {
      // every provider, VS Code's own words included
      const all = await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', main.uri, end, '.')
      assert.deepEqual(labels(all), [])
    })
  })

  await scenario('completion: right after typing "." on an edited file, before its check (tx. after let tx = tsx[0])', async () => {
    await typed(main, '    print(double', '    let tsx = ["a", "b"]\n    let tx = tsx[0]\n    print(tx)', async () => {
      // the check of these lines has come back
      await until('tx: str', () => hover(main, 'print(t|x)'), (h) => /tx: str/.test(h))
      const line = at(main, '    print(tx)').line
      const e = new vscode.WorkspaceEdit()
      e.insert(main.uri, new vscode.Position(line, 0), '    tx.\n')
      assert.ok(await vscode.workspace.applyEdit(e))
      // at once, as VS Code asks when "." is typed
      const list = await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', main.uri, new vscode.Position(line, 7), '.')
      const got = labels(list)
      assert.ok(got.includes('upper') && got.includes('split'), `[${got.join(', ')}]`)
      const undo = new vscode.WorkspaceEdit()
      undo.delete(main.uri, new vscode.Range(line, 0, line + 1, 0))
      assert.ok(await vscode.workspace.applyEdit(undo))
    })
  })

  // ---- completion without a dot
  const word = async (name, line, expected, before = '    print(double') => {
    await scenario(name, async () => {
      await typed(main, before, line, async (end) => {
        const got = await complete(main, end)
        for (const e of expected) assert.ok(got.includes(e), `${e} in [${got.slice(0, 40).join(', ')}]`)
      })
    })
  }
  await word('completion: locals of the function (sto → store, task, counts, name, double)', '    sto', ['store', 'task', 'counts', 'name', 'double'])
  await word('completion: parameters and locals (in load: store, path, text)', '    pa', ['path', 'store', 'text'], '    return lines.len()')
  await word('completion: keywords (ret → return, for, if, let, const)', '    ret', ['return', 'for', 'if', 'let', 'const'])
  await word('completion: imported names and modules (Store, open, http)', '    o', ['open', 'Store', 'http', 'json'])
  await word('completion: top-level functions of the file (first, load)', '    fi', ['first', 'load'])

  // ---- signature help
  const signature = async (name, line, label, param) => {
    await scenario(name, async () => {
      await typed(main, '    print(double', line, async (end) => {
        const help = await vscode.commands.executeCommand('vscode.executeSignatureHelpProvider', main.uri, end, '(')
        const s = help?.signatures?.[0]
        assert.ok(s, 'a signature')
        assert.match(s.label, label)
        if (param !== undefined) {
          const p = s.parameters[help.activeParameter]
          assert.ok(p, 'the active parameter')
          assert.match(typeof p.label === 'string' ? p.label : s.label.slice(...p.label), param)
        }
      })
    })
  }
  await signature('signature help: std function (fs.readText()', '    fs.readText(', /readText\(path: str\): \(String, error\)/, /path: str/)
  await signature('signature help: method of a struct of another file (store.find()', '    store.find(', /find\(id: int\)/, /id: int/)
  await signature('signature help: second parameter of a std method (app.get("/x", )', '    app.get("/x", ', /get\(/, /.+/)
  await signature('signature help: constructor (new Task()', '    const t2 = new Task(', /Task\(id: int, title: str\)/, /id: int/)
  await signature('signature help: closure local (double()', '    double(', /int/)
  await signature('signature help: function of the file, second parameter (load(&mut store, )', '    load(&mut store, ', /load\(/, /path: str/)

  // ---- go to definition
  await definition('definition: imported function in another file (open)', main, 'let store = op|en()', (uri, line) => {
    assert.equal(path.basename(uri.fsPath), 'store.fg')
    assert.match(line, /fn open/)
  })
  await definition('definition: method of a struct in another file (store.find)', main, 'store.fi|nd(1)', (uri, line) => {
    assert.equal(path.basename(uri.fsPath), 'store.fg')
    assert.match(line, /find\(id/)
  })
  await definition('definition: field of a struct in another file (task.title)', main, 'task.ti|tle', (uri, line) => {
    assert.equal(path.basename(uri.fsPath), 'store.fg')
    assert.match(line, /title: String/)
  })
  await definition('definition: std function (fs.readText)', main, 'fs.read|Text', (uri, line) => {
    assert.equal(uri.scheme, 'fogu-std')
    assert.match(line, /fn readText/)
  })
  await definition('definition: method of a std struct (app.get)', main, 'app.g|et(', (uri, line) => {
    assert.equal(uri.scheme, 'fogu-std')
    assert.match(line, /get\(/)
  })
  await definition('definition: function of the file (first)', main, 'fn fir|st', (uri, line) => assert.match(line, /fn first/))

  // ---- errors while typing
  await scenario('diagnostics: a type error shows while typing, before saving', async () => {
    await typed(main, '    print(double', '    const bad: int = "x"', async () => {
      const errors = await until('a type error', () => vscode.languages.getDiagnostics(main.uri), (e) => e.some((d) => /mismatch|expected/.test(d.message)))
      assert.ok(errors.length)
    })
    await until('no error', () => vscode.languages.getDiagnostics(main.uri), (e) => e.length === 0)
  })
  await scenario('diagnostics: an incomplete line shows a syntax error', async () => {
    await typed(main, '    print(double', '    const x = (', async () => {
      await until('an error', () => vscode.languages.getDiagnostics(main.uri), (e) => e.length > 0)
    })
    await until('no error', () => vscode.languages.getDiagnostics(main.uri), (e) => e.length === 0)
  })
  await scenario('diagnostics: a new file that does not compile yet', async () => {
    fs.writeFileSync(path.join(folder, 'broken.fg'), 'fn main() {\n    let n: int = "text"\n}\n')
    const doc = await open('broken.fg')
    const errors = await until('an error', () => vscode.languages.getDiagnostics(doc.uri), (e) => e.length > 0)
    assert.equal(errors[0].range.start.line, 1)
  })
  await scenario('diagnostics: the error of an imported file is shown in that file', async () => {
    const store = await open('store.fg')
    const original = store.getText()
    try {
      await replaceAll(store, original.replace('return id\n', 'return "id"\n'))
      await store.save()
      await open('main.fg')
      const errors = await until('an error in store.fg', () => vscode.languages.getDiagnostics(store.uri), (e) => e.length > 0)
      assert.match(errors[0].message, /mismatch|expected/)
    } finally {
      await replaceAll(store, original)
      await store.save()
    }
    await open('main.fg')
  })
  await scenario('hover: still works while a line above is incomplete (store: Store)', async () => {
    await typed(main, '    const task, err', '    store.', async () => {
      await sleep(1500)
      assert.match(await hover(main, 'const task, err = sto|re.find'), /Store/)
    })
  })

  // ---- lenses and outline
  await scenario('code lens: Run on fn main', async () => {
    const lenses = await vscode.commands.executeCommand('vscode.executeCodeLensProvider', main.uri)
    assert.ok((lenses ?? []).some((l) => /Run/.test(l.command?.title ?? '')))
  })
  await scenario('code lens: Run Test on test_ functions', async () => {
    const t = await open('store.test.fg')
    const lenses = await vscode.commands.executeCommand('vscode.executeCodeLensProvider', t.uri)
    assert.ok((lenses ?? []).some((l) => /Test/.test(l.command?.title ?? '') && l.command.arguments?.[1] === 'test_add'))
  })
  await scenario('outline: structs with their members (store.fg)', async () => {
    const store = await open('store.fg')
    const symbols = await vscode.commands.executeCommand('vscode.executeDocumentSymbolProvider', store.uri)
    const names = (symbols ?? []).map((s) => s.name)
    assert.deepEqual(names.filter((n) => ['Task', 'Store', 'open'].includes(n)), ['Task', 'Store', 'open'])
    assert.ok(symbols.find((s) => s.name === 'Store').children.some((c) => c.name === 'add'))
  })

  // ---- *.test.fg: its own language id, for the test icon, with every feature of .fg
  await scenario('test files: *.test.fg has the test icon (language fogu-test), .fg keeps fogu', async () => {
    const t = await open('store.test.fg')
    assert.equal(t.languageId, 'fogu-test')
    const ext = vscode.extensions.getExtension('microaitec.fogu-lang')
    const language = ext.packageJSON.contributes.languages.find((l) => l.id === 'fogu-test')
    assert.equal(language.icon.dark, './images/fogu-test.svg')
    assert.ok(fs.existsSync(path.join(ext.extensionPath, 'images/fogu-test.svg')))
    assert.equal((await open('main.fg')).languageId, 'fogu')
  })
  await scenario('test files: hover, completion, signature, definition, errors and snippets in a .test.fg', async () => {
    const t = await open('store.test.fg')
    await until('hover on s', () => hover(t, 'let |s = open()'), (h) => /s: Store/.test(h))
    await typed(t, '    equal(s.add', '    s.', async (end) => {
      const got = await complete(t, end, '.')
      assert.ok(got.includes('add') && got.includes('find'), `[${got.join(', ')}]`)
    })
    await typed(t, '    equal(s.add', '    s.find(', async (end) => {
      const help = await vscode.commands.executeCommand('vscode.executeSignatureHelpProvider', t.uri, end, '(')
      assert.match(help?.signatures?.[0]?.label ?? '', /find\(id: int\)/)
    })
    const found = await vscode.commands.executeCommand('vscode.executeDefinitionProvider', t.uri, at(t, 'let s = op|en()'))
    assert.equal(path.basename((found[0].uri ?? found[0].targetUri).fsPath), 'store.fg')
    await typed(t, '    equal(s.add', '    const bad: int = "x"', async () => {
      await until('an error', () => vscode.languages.getDiagnostics(t.uri), (e) => e.length > 0)
    })
    const items = (await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', t.uri, new vscode.Position(t.lineCount - 1, 0)))?.items ?? []
    const snippets = items.filter((i) => i.kind === vscode.CompletionItemKind.Snippet).map((i) => (typeof i.label === 'string' ? i.label : i.label.label))
    assert.ok(snippets.includes('test') && snippets.includes('testfile'), `the snippets: ${snippets}`)
  })

  // ---- extern fn
  await scenario('hover and completion: extern fn declared in Fôgu, marked native (C ABI)', async () => {
    fs.writeFileSync(path.join(folder, 'native.fg'), '// The length of a C string.\nextern fn strlen(s: *u8): usize\n\nfn main() {\n    unsafe { print(strlen(nil)) }\n}\n')
    const doc = await open('native.fg')
    const h = await hover(doc, 'print(str|len')
    assert.match(h, /extern fn strlen\(s: \*u8\): usize/)
    assert.match(h, /Native function \(C ABI\)/)
    assert.ok((await complete(doc, at(doc, 'print(str|len'))).includes('strlen'), 'strlen is completed')
  })

  // ---- snippets
  await scenario('snippets: main, fn, fnv, struct, structm, for, fori, while, if, ife, err, import, importstd, test, testfile', async () => {
    const doc = await open('main.fg')
    const items = (await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', doc.uri, new vscode.Position(doc.lineCount - 1, 0)))?.items ?? []
    const snippets = items.filter((i) => i.kind === vscode.CompletionItemKind.Snippet).map((i) => (typeof i.label === 'string' ? i.label : i.label.label))
    for (const s of ['main', 'fn', 'fnv', 'struct', 'structm', 'for', 'fori', 'while', 'if', 'ife', 'err', 'import', 'importstd', 'test', 'testfile']) assert.ok(snippets.includes(s), `${s} in [${snippets.join(', ')}]`)
  })

  // ---- a package: libs/greet, found by the compiler as it finds it when it builds
  const app = await open('app.fg')
  await scenario('package: hover on a value of a package type (p: Person)', async () => {
    await until('hover on p', () => hover(app, 'const |p = new'), (h) => /Person/.test(h))
  })
  await scenario('package: hover on an imported function, signature and doc (greet)', async () => {
    const h = await until('hover on greet', () => hover(app, 'const words = gr|eet'), (h) => /greet\(name: str, times: int\): String/.test(h))
    assert.match(h, /Greets by name/)
  })
  await scenario('package: completion after "g." (greet, Person, DEFAULT)', async () => {
    await typed(app, '    print(p.hello()', '    g.', async (end) => {
      const got = await complete(app, end, '.')
      for (const e of ['greet', 'Person', 'DEFAULT']) assert.ok(got.includes(e), `${e} in [${got.join(', ')}]`)
    })
  })
  await scenario('package: fields and methods of a value of a package struct (p.)', async () => {
    await typed(app, '    print(p.hello()', '    p.', async (end) => {
      const got = await complete(app, end, '.')
      assert.ok(got.includes('hello') && got.includes('name'), `[${got.join(', ')}]`)
    })
  })
  await scenario('package: signature help with the doc of the package (greet("a", )', async () => {
    await typed(app, '    print(p.hello()', '    greet("a", ', async (end) => {
      const help = await vscode.commands.executeCommand('vscode.executeSignatureHelpProvider', app.uri, end, ',')
      const s = help?.signatures?.[0]
      assert.ok(s, 'a signature')
      assert.equal(s.parameters[help.activeParameter]?.label, 'times: int')
      assert.match(typeof s.documentation === 'string' ? s.documentation : s.documentation?.value ?? '', /Greets by name/)
    })
  })
  await definition('package: definition into the package source (g.Person)', app, 'new g.Per|son', (uri, line) => {
    assert.match(uri.fsPath, /libs[\\/]greet[\\/]greet\.fg$/)
    assert.match(line, /struct Person/)
  })
  await definition('package: definition of a named import (greet)', app, 'const words = gr|eet', (uri, line) => {
    assert.match(uri.fsPath, /greet\.fg$/)
    assert.match(line, /fn greet/)
  })
  await scenario('package: a package with a syntax error, fixed on disk, is found again (definition of g.Person)', async () => {
    const lib = path.join(folder, 'libs/greet/greet.fg')
    const good = fs.readFileSync(lib, 'utf8')
    const defs = async () => (await vscode.commands.executeCommand('vscode.executeDefinitionProvider', app.uri, at(app, 'new g.Per|son'))) ?? []
    try {
      fs.writeFileSync(lib, good + '\nexport fn syn( {\n')
      await until('not found while broken', defs, (d) => d.length === 0, 20000)
      fs.writeFileSync(lib, good)
      await until('found again', defs, (d) => d.length === 1, 20000)
    } finally {
      fs.writeFileSync(lib, good)
    }
  })
  await scenario('imports: an import that cannot be resolved is an error on its line', async () => {
    await typed(app, 'import { greet, Person }', 'import * as nope from "nope"', async () => {
      const errors = await until('an error about nope', () => vscode.languages.getDiagnostics(app.uri), (e) => e.some((d) => /nope/.test(d.message)))
      assert.equal(errors.find((d) => /nope/.test(d.message)).range.start.line, 2)
    })
  })
  await scenario('imports: a local module changed on disk is seen without opening it (new field)', async () => {
    const file = path.join(folder, 'store.fg')
    const original = fs.readFileSync(file, 'utf8')
    try {
      fs.writeFileSync(file, original.replace('    done: bool = false\n', '    done: bool = false\n    priority: int = 0\n'))
      await typed(main, '    print(double', '    task.', async (end) => {
        await until('priority', () => complete(main, end, '.'), (got) => got.includes('priority'))
      })
    } finally {
      fs.writeFileSync(file, original)
    }
  })
  // ---- no old type, after a check that stops at an error: the right type, or nothing
  const rightOrNothing = (h, name, right) => assert.ok(h === '' || new RegExp(`${name}: ${right}\\b`).test(h) || !new RegExp(`${name}: `).test(h), `${name}: ${h}`)
  await scenario('stale: a function the check does not reach changed its return type (count: str or nothing, never int)', async () => {
    const file = path.join(folder, 'stale1.fg')
    fs.writeFileSync(file, 'fn compute(): int {\n    return 1\n}\n\nfn helper() {\n    let count = compute()\n    print(count)\n}\n\nfn main() {\n    let total: int = compute()\n    helper()\n    print(total)\n}\n')
    try {
      const d = await open('stale1.fg')
      await until('count: int', () => hover(d, 'print(cou|nt)'), (h) => /count: int/.test(h))
      const e = new vscode.WorkspaceEdit()
      e.replace(d.uri, new vscode.Range(0, 0, 1, 12), 'fn compute(): str {\n    return "a"')
      assert.ok(await vscode.workspace.applyEdit(e))
      await until('an error', () => vscode.languages.getDiagnostics(d.uri), (x) => x.length > 0)
      rightOrNothing(await hover(d, 'print(cou|nt)'), 'count', 'str')
      assert.ok(!/count: int/.test(await hover(d, 'print(cou|nt)')))
      await vscode.commands.executeCommand('workbench.action.files.revert')
    } finally {
      await vscode.commands.executeCommand('workbench.action.closeActiveEditor')
      fs.rmSync(file, { force: true })
    }
  })
  await scenario('stale: lines added above, before the next check (x in f: int, x in main: str)', async () => {
    const file = path.join(folder, 'stale2.fg')
    fs.writeFileSync(file, 'fn f() {\n    let x = 1\n    print(x)\n}\n\nfn main() {\n    let x = "s"\n    print(x)\n    f()\n}\n')
    try {
      const d = await open('stale2.fg')
      await until('x: str', () => hover(d, 'print(|x)', 1), (h) => /x: str/.test(h))
      const e = new vscode.WorkspaceEdit()
      e.insert(d.uri, new vscode.Position(0, 0), '// a\n// b\n// c\n// d\n// e\n')
      assert.ok(await vscode.workspace.applyEdit(e))
      // at once, before any check
      rightOrNothing(await hover(d, 'print(|x)', 0), 'x', 'int')
      rightOrNothing(await hover(d, 'print(|x)', 1), 'x', 'str')
      await vscode.commands.executeCommand('workbench.action.files.revert')
    } finally {
      await vscode.commands.executeCommand('workbench.action.closeActiveEditor')
      fs.rmSync(file, { force: true })
    }
  })
  await scenario('stale: an imported module changed a return type and has an error now (g: int or nothing, never String)', async () => {
    const [dep, use] = [path.join(folder, 'stale3dep.fg'), path.join(folder, 'stale3.fg')]
    fs.writeFileSync(dep, 'export fn greet(): String {\n    return String("hi")\n}\n')
    fs.writeFileSync(use, 'import { greet } from "./stale3dep"\n\nfn main() {\n    const g = greet()\n    print(g)\n}\n')
    try {
      const d = await open('stale3.fg')
      await until('g: String', () => hover(d, 'const |g'), (h) => /g: String/.test(h))
      fs.writeFileSync(dep, 'export fn greet(): int {\n    return 1\n}\nfn bad() {\n    let b: int = "x"\n}\n')
      await until('the error of the import', () => vscode.languages.getDiagnostics(vscode.Uri.file(dep)), (x) => x.length > 0)
      const h = await until('not String', () => hover(d, 'const |g'), (h) => !/g: String/.test(h))
      rightOrNothing(h, 'g', 'int')
    } finally {
      await vscode.commands.executeCommand('workbench.action.closeActiveEditor')
      fs.rmSync(dep, { force: true })
      fs.rmSync(use, { force: true })
    }
  })
  await scenario('completion without a dot: the locals closest first', async () => {
    await typed(main, '    print(double', '    ', async (end) => {
      const list = (await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', main.uri, end))?.items ?? []
      const locals = list.filter((i) => i.kind === vscode.CompletionItemKind.Variable).sort((a, b) => (a.sortText ?? '').localeCompare(b.sortText ?? '')).map((i) => i.label.label ?? i.label)
      // double is declared after store in main
      assert.ok(locals.indexOf('double') >= 0 && locals.indexOf('double') < locals.indexOf('store'), locals.join(', '))
    })
  })
  await scenario('imports: the type of a local follows a change of the imported module on disk (open(): Task)', async () => {
    const file = path.join(folder, 'store.fg')
    const original = fs.readFileSync(file, 'utf8')
    try {
      fs.writeFileSync(file, original.replace('export fn open(): Store {\n    return new Store()', 'export fn open(): Task {\n    return new Task(0, "x")'))
      await until('store: Task', () => hover(main, 'let st|ore = open()'), (h) => /store: Task/.test(h))
    } finally {
      fs.writeFileSync(file, original)
    }
    await until('store: Store', () => hover(main, 'let st|ore = open()'), (h) => /store: Store/.test(h))
  })

  // ---- every export of every standard module: discovered, completed, its whole signature and doc in the
  // hover, the hover of a named import, and the definition
  const modules = JSON.parse(execFileSync(fogu, ['modules'], { encoding: 'utf8', maxBuffer: 1 << 26 }))
  const all = Object.keys(modules).filter((m) => m !== 'fogu:prelude')
  /** name -> { declaration as written, the comment above it } */
  const exported = (source) => {
    const out = new Map()
    const lines = source.split('\n')
    lines.forEach((line, i) => {
      const m = /^export\s+(?:default\s+)?((?:extern\s+)?(?:fn|struct|const|let)\s+([\p{L}_][\p{L}\p{N}_]*).*)$/u.exec(line)
      if (!m) return
      const doc = []
      for (let j = i - 1; j >= 0 && /^\s*\/\//.test(lines[j]); j--) doc.unshift(lines[j].replace(/^\s*\/\/ ?/, ''))
      // the first comment of a file is about the file
      const first = doc.length && lines.slice(0, i - doc.length).every((l) => /^\s*$/.test(l))
      const declaration = m[1].replace(/\s*\{.*$/, '').replace(/\s*\/\/.*$/, '').trim()
      out.set(m[2], { declaration, doc: first ? '' : doc.join(' ').trim() })
    })
    for (const m of source.replace(/\/\/[^\n]*/g, '').matchAll(/^export\s*\{([^}]*)\}/gm)) {
      for (const n of m[1].split(',')) if (n.trim()) out.set(n.trim().split(/\s+as\s+/).at(-1), { declaration: '', doc: '' })
    }
    return out
  }
  const flat = (s) => s.replace(/\s+/g, ' ')
  const coverage = []
  for (const module of all) {
    const names = exported(modules[module])
    const list = [...names.keys()]
    const file = path.join(folder, `std_${module.replace(/\W/g, '_')}.fg`)
    fs.writeFileSync(file, `import * as m from "${module}"\nimport { ${list.join(', ')} } from "${module}"\n\nfn main() {\n${list.map((n) => `    m.${n}`).join('\n')}\n    m.\n}\n`)
    const doc = await open(path.basename(file))
    const got = new Set(await complete(doc, new vscode.Position(4 + list.length, 6), '.'))
    for (const [i, n] of list.entries()) {
      const { declaration, doc: comment } = names.get(n)
      const pos = new vscode.Position(4 + i, 6 + Math.ceil(n.length / 2))
      const h = flat(text(await vscode.commands.executeCommand('vscode.executeHoverProvider', doc.uri, pos)))
      const named = text(await vscode.commands.executeCommand('vscode.executeHoverProvider', doc.uri, at(doc, `${n}|`, 0)))
      const found = await vscode.commands.executeCommand('vscode.executeDefinitionProvider', doc.uri, pos)
      const l = found?.[0]
      let definition = false
      if (l) {
        const uri = l.uri ?? l.targetUri
        const range = l.range ?? l.targetSelectionRange ?? l.targetRange
        const target = await vscode.workspace.openTextDocument(uri)
        definition = uri.scheme === 'fogu-std' && target.lineAt(range.start.line).text.includes(n)
      }
      coverage.push({
        module, name: n,
        completion: got.has(n),
        signature: declaration ? h.includes(flat(declaration.replace(/^extern\s+/, ''))) : h.includes(n),
        doc: comment ? h.includes(flat(comment).slice(0, 40)) : null,
        named: named.includes(n),
        definition,
      })
    }
    await vscode.commands.executeCommand('workbench.action.closeActiveEditor')
  }
  const covered = (c) => c.completion && c.signature && c.doc !== false && c.named && c.definition
  for (const [what, key] of [['completion after "module."', 'completion'], ['hover with the whole signature', 'signature'], ['hover with the doc comment', 'doc'], ['hover on a named import', 'named'], ['go to definition into the std source', 'definition']]) {
    await scenario(`std: ${what}, for every export of the ${all.length} modules (${coverage.length} exports)`, async () => {
      const bad = coverage.filter((c) => c[key] === false).map((c) => `${c.module}.${c.name}`)
      assert.equal(bad.length, 0, `${bad.length} missing: ${bad.slice(0, 15).join(' ')}`)
    })
  }

  // what compiler 0.9.0-beta.1 does not have, so there is nothing to show
  for (const what of [
    'enum variants: there are no enums in beta.1',
    'generics: "generic and union types are not supported yet" in beta.1',
    'match: "`match` is not supported yet" in beta.1',
    'auto-import: beta.1 has no index of the names a project could import',
    'references, rename: beta.1 gives no uses of a name across files',
  ]) rows.push(['n/a', what, ''])

  const report = [
    ...rows.map(([s, n, why]) => `${s.padEnd(5)}  ${n}${why ? `  -- ${why}` : ''}`),
    '',
    `standard modules: ${coverage.filter(covered).length} of ${coverage.length} exports fully covered (completion, signature, doc, named import, definition)`,
    ...all.map((m) => {
      const of = coverage.filter((c) => c.module === m)
      const count = (k) => of.filter((c) => c[k]).length
      return `  ${m.padEnd(20)} ${String(of.length).padStart(3)} exports; completion ${count('completion')}, signature ${count('signature')}, doc ${of.filter((c) => c.doc === true).length}/${of.filter((c) => c.doc !== null).length}, named ${count('named')}, definition ${count('definition')}, full ${of.filter(covered).length}`
    }),
    'exports not fully covered:',
    ...coverage.filter((c) => !covered(c)).map((c) => `  ${c.module}.${c.name}: ${['completion', 'signature', 'doc', 'named', 'definition'].filter((k) => c[k] === false).join(', ')} missing`),
    'exports whose std source has no doc comment (the hover has the signature only):',
    ...all.map((m) => [m, coverage.filter((c) => c.module === m && c.doc === null).map((c) => c.name)]).filter(([, n]) => n.length).map(([m, n]) => `  ${m}: ${n.join(' ')}`),
  ].join('\n')
  console.log(report)
  if (process.env.FOGU_E2E_REPORT) fs.writeFileSync(process.env.FOGU_E2E_REPORT, report)
  const failed = rows.filter(([s]) => s === 'FAILS')
  if (!audit) assert.equal(failed.length, 0, `${failed.length} scenarios fail:\n${report}`)
}

// a failure is printed, with where it happened; and the result is written for run.sh, which stops VS Code if it
// does not quit
exports.run = async function () {
  const done = (result) => process.env.FOGU_E2E_RESULT && require('node:fs').writeFileSync(process.env.FOGU_E2E_RESULT, result)
  try {
    await test()
    done('ok')
  } catch (e) {
    console.error(`e2e: ${__filename.split(/[\\/]/).pop()}: ${e?.stack ?? e}`)
    done('failed')
    throw e
  }
}
