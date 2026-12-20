// Runs inside VS Code (see run.sh), with fogu.path set to a fogu that says it is 0.8.12: the extension says
// which fogu it found and that it cannot be used, and does not run `fogu check` with it.
const vscode = require('vscode')
const assert = require('node:assert')
const path = require('node:path')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

exports.run = async function () {
  const folder = vscode.workspace.workspaceFolders[0].uri.fsPath
  const doc = await vscode.workspace.openTextDocument(path.join(folder, 'main.fg'))
  await vscode.window.showTextDocument(doc)
  const ext = vscode.extensions.getExtension('microaitec.fogu-lang')
  const api = ext.isActive ? ext.exports : await ext.activate()
  await api.ready()
  const found = api.compiler()
  assert.ok(found, 'a fogu was found')
  assert.equal(found.path, vscode.workspace.getConfiguration('fogu').get('path'))
  assert.equal(found.version?.text, '0.8.12')
  assert.equal(found.ok, false)
  assert.match(api.log(), /0\.8\.12/)
  // the warning, with what to do, once the other fogus have been asked
  for (let i = 0; i < 50 && !/fogu\.path/.test(api.log()); i++) await sleep(200)
  assert.match(api.log(), /cannot be used .*Set fogu\.path|set it to a fogu 0\.9/)
  await sleep(1500)
  assert.deepEqual(vscode.languages.getDiagnostics(doc.uri), [], 'no errors from a fogu that cannot check')
}
