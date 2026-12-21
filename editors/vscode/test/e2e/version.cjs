// Runs inside VS Code (see run.sh), with fogu.path set to a fogu that says it is 0.8.12: the extension says
// which fogu it found and that it cannot be used, and does not run `fogu check` with it.
const vscode = require('vscode')
const assert = require('node:assert')
const path = require('node:path')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function test() {
  const folder = vscode.workspace.workspaceFolders[0].uri.fsPath
  const doc = await vscode.workspace.openTextDocument(path.join(folder, 'main.fg'))
  await vscode.window.showTextDocument(doc)
  const ext = vscode.extensions.getExtension('microaitec.fogu-lang')
  const api = ext.isActive ? ext.exports : await ext.activate()
  await api.ready()
  const found = api.compiler()
  assert.ok(found, 'a fogu was found')
  assert.equal(found.path, vscode.workspace.getConfiguration('fogu').get('path'))
  assert.equal(found.version?.text, '0.8.12', api.log())
  assert.equal(found.ok, false)
  assert.match(api.log(), /0\.8\.12/)
  // the warning, with what to do, once the other fogus have been asked
  for (let i = 0; i < 50 && !/need Fôgu 0\.9/.test(api.log()); i++) await sleep(200)
  assert.match(api.log(), /cannot be used .*need Fôgu 0\.9.*(Set fogu\.path to another fogu 0\.9|set it to another fogu 0\.9|set fogu\.path to (it|a fogu 0\.9))/)
  // the advice never names the fogu that was found as the one to use
  assert.ok(!api.log().includes(`such as ${found.path}`) && !api.log().includes(`puts it in ${found.path}`), api.log())
  await sleep(1500)
  assert.deepEqual(vscode.languages.getDiagnostics(doc.uri), [], 'no errors from a fogu that cannot check')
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
