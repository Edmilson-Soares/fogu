// Runs inside VS Code (see run.sh), with fogu.path set to a fogu that adds a warning to each check: the warning
// is shown as a warning, not as an error, and a package is still found though the check of its import warns.
const vscode = require('vscode')
const assert = require('node:assert')
const path = require('node:path')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function until(what, get, ok, ms = 20000) {
  let last
  for (const end = Date.now() + ms; Date.now() < end; await sleep(200)) if (ok((last = await get()))) return last
  assert.fail(`${what}: ${JSON.stringify(last)}`)
}

async function test() {
  const folder = vscode.workspace.workspaceFolders[0].uri.fsPath
  const ext = vscode.extensions.getExtension('microaitec.fogu-lang')
  const api = ext.isActive ? ext.exports : await ext.activate()
  const doc = await vscode.workspace.openTextDocument(path.join(folder, 'app.fg'))
  await vscode.window.showTextDocument(doc)
  await api.ready()
  assert.equal(api.compiler()?.ok, true, `the fogu that warns can be used: ${api.log()}`)
  const diagnostics = await until('a warning', () => vscode.languages.getDiagnostics(doc.uri), (d) => d.length > 0)
  assert.deepEqual(diagnostics.map((d) => [d.severity, d.message]), [[vscode.DiagnosticSeverity.Warning, 'a warning from the fake fogu']])
  // the package: its definition is in libs/greet
  const at = doc.getText().indexOf('new g.Person') + 'new g.Per'.length
  const found = await until('the definition in the package', () => vscode.commands.executeCommand('vscode.executeDefinitionProvider', doc.uri, doc.positionAt(at)), (l) => l?.length > 0)
  const uri = found[0].targetUri ?? found[0].uri
  assert.match(uri.fsPath, /libs[\\/]greet[\\/]greet\.fg$/)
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
