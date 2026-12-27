// Runs inside VS Code (see run.sh), with the packaged extension installed: it is that one, with the version that it
// has to have; it finds the fogu of fogu.path, gives the errors of a file, and forgets them when they are corrected.
const vscode = require('vscode')
const assert = require('node:assert')
const fs = require('node:fs')
const path = require('node:path')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function test() {
  const ext = vscode.extensions.getExtension('microaitec.fogu-lang')
  assert.ok(ext, 'the extension is installed')
  assert.ok(fs.realpathSync(ext.extensionPath).startsWith(fs.realpathSync(process.env.FOGU_E2E_EXTENSIONS)), ext.extensionPath)
  assert.equal(ext.packageJSON.version, process.env.FOGU_E2E_VERSION)
  const file = path.join(vscode.workspace.workspaceFolders[0].uri.fsPath, 'wrong.fg')
  fs.writeFileSync(file, 'fn main() {\n    const n: int = "x"\n    print(n)\n}\n')
  const doc = await vscode.workspace.openTextDocument(file)
  assert.equal(doc.languageId, 'fogu')
  const editor = await vscode.window.showTextDocument(doc)
  const api = ext.isActive ? ext.exports : await ext.activate()
  await api.ready()
  assert.equal(api.compiler()?.ok, true, api.log())
  const errors = () => vscode.languages.getDiagnostics(doc.uri)
  for (let i = 0; i < 150 && errors().length === 0; i++) await sleep(200)
  assert.equal(errors().length, 1, api.log())
  assert.equal(errors()[0].range.start.line, 1)
  await editor.edit((e) => e.replace(doc.lineAt(1).range, '    const n: int = 1'))
  await doc.save()
  for (let i = 0; i < 150 && errors().length > 0; i++) await sleep(200)
  assert.deepEqual(errors(), [], api.log())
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
