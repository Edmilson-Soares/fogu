// Runs inside VS Code (see run.sh): fogu.json and fogu.lock, opened before any .json file,
// get the JSON extension's errors, formatting and outline.
const vscode = require('vscode')
const assert = require('node:assert')
const path = require('node:path')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function test() {
  const folder = vscode.workspace.workspaceFolders[0].uri.fsPath
  const open = async (name) => {
    const uri = vscode.Uri.file(path.join(folder, name))
    const doc = await vscode.workspace.openTextDocument(uri)
    await vscode.window.showTextDocument(doc)
    return { uri, doc }
  }
  const json = await open('fogu.json')
  assert.equal(json.doc.languageId, 'fogu-json')
  let errors = []
  for (let i = 0; i < 80 && !errors.length; i++) {
    await sleep(250)
    errors = vscode.languages.getDiagnostics(json.uri)
  }
  assert.ok(errors.some((e) => e.range.start.line === 3), `an error on line 4 of fogu.json, got ${JSON.stringify(errors)}`)
  const symbols = await vscode.commands.executeCommand('vscode.executeDocumentSymbolProvider', json.uri)
  assert.deepEqual((symbols ?? []).map((s) => s.name), ['name', 'entry', 'deps'])

  const lock = await open('fogu.lock')
  assert.equal(lock.doc.languageId, 'fogu-lock')
  let edits = null
  for (let i = 0; i < 40 && !edits?.length; i++) {
    edits = await vscode.commands.executeCommand('vscode.executeFormatDocumentProvider', lock.uri, { tabSize: 2, insertSpaces: true })
    if (!edits?.length) await sleep(250)
  }
  assert.ok(edits?.length > 0, 'fogu.lock is formatted')
  assert.equal(vscode.extensions.getExtension('microaitec.fogu-lang')?.isActive, true)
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
