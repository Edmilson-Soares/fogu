import * as vscode from 'vscode'
import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { dirname, isAbsolute, join, resolve } from 'node:path'
import * as core from './core.ts'
import * as types from './types.ts'

const LANGUAGE = 'fogu'
/** `*.test.fg`: the same language, with an id of its own only so that it has the test icon. */
const TEST_LANGUAGE = 'fogu-test'
const isFogu = (doc: vscode.TextDocument) => doc.languageId === LANGUAGE || doc.languageId === TEST_LANGUAGE
const settings = () => vscode.workspace.getConfiguration('fogu')
let output: vscode.OutputChannel
let status: vscode.StatusBarItem
let warned = false
/** The fogu that was found, and what it is; `undefined` while it has not been asked, or if there is none. */
let compiler: { path: string; version?: core.Version; ok: boolean } | undefined
let loading: Promise<void> = Promise.resolve()
/** What was written to the output channel, for the tests. */
let logged = ''
const log = (line: string) => {
  logged += `${line}\n`
  output.appendLine(line)
}
/** The last types that the compiler gave for each file: the text being written may not be a program. */
const known = new Map<string, types.Info>()
/** `fogu:fs` -> its source, of the installed compiler. */
let standard: Record<string, string> = {}
const STANDARD = 'fogu-std'

/** Asks the fogu that was found what it is, and for its standard modules; says so if it cannot be used. */
async function loadStandard(): Promise<void> {
  standard = {}
  compiler = undefined
  resolved.clear()
  const fogu = vscode.workspace.isTrusted ? executable() : undefined
  if (!fogu) {
    showStatus()
    return
  }
  let version: core.Version | undefined
  let why = ''
  try {
    const r = await run(fogu, ['--version'], process.cwd())
    version = core.parseVersion(r.stdout + r.stderr)
    if (!version) why = `\`fogu --version\` printed: ${(r.stdout + r.stderr).trim().slice(0, 200)}`
  } catch (e) {
    why = String(e)
  }
  if (core.supported(version)) {
    try {
      const r = await run(fogu, ['modules'], process.cwd())
      if (r.status === 0) standard = JSON.parse(r.stdout) as Record<string, string>
      else why = `\`fogu modules\` failed: ${r.stderr.trim().slice(0, 200)}`
    } catch (e) {
      why = `fogu modules: ${e}`
    }
  } else if (version) why = `it is ${version.text}; the extension needs 0.9 or later, for \`fogu check --json --types\` and \`fogu modules\``
  compiler = { path: fogu, version, ok: !why }
  log(`fogu: ${fogu}${version ? ` (${version.text})` : ''}${why ? ` cannot be used: ${why}` : ''}`)
  showStatus()
  if (why) void warnOld(fogu, why)
}

function showStatus(): void {
  if (!compiler) {
    status.text = '$(warning) Fôgu: no fogu'
    status.tooltip = 'The fogu executable was not found: install it, or set fogu.path. Click for the output.'
    status.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground')
  } else {
    status.text = `${compiler.ok ? '$(flame)' : '$(warning)'} Fôgu ${compiler.version?.text ?? '?'}`
    status.tooltip = `${compiler.path}${compiler.ok ? '' : '\nThis fogu cannot check files while you type: click for what to do.'}`
    status.backgroundColor = compiler.ok ? undefined : new vscode.ThemeColor('statusBarItem.warningBackground')
  }
  status.show()
}

/** A fogu older than 0.9, such as a 0.8 first in the PATH: say which one it is, and how to use another. */
async function warnOld(fogu: string, why: string): Promise<void> {
  let other: { path: string; version: core.Version } | undefined
  for (const path of core.allFogus('').filter((p) => !core.samePath(p, fogu))) {
    try {
      const v = core.parseVersion((await run(path, ['--version'], process.cwd())).stdout)
      if (v && core.supported(v)) {
        other = { path, version: v }
        break
      }
    } catch {
      // not one that runs
    }
  }
  const fix = settings().get('path', '')
    ? `It is the one of the setting fogu.path: set it to a fogu 0.9${other ? `, such as ${other.path}` : ''}.`
    : `It was found first in the PATH. Set fogu.path to a fogu 0.9${other ? `, such as ${other.path}` : ' (usually ~/.fogu/bin/fogu)'}, or put the folder of that one before ${dirname(fogu)} in the PATH and restart VS Code.`
  const message = `Fôgu: ${fogu} cannot be used (${why}). Errors while typing, types, completion and signatures need Fôgu 0.9. ${fix}`
  log(message)
  const use = other && `Use ${other.version.text}`
  const choice = await vscode.window.showWarningMessage(message, ...[use, 'Open Settings', 'Show Output'].filter((c): c is string => !!c))
  if (choice === use && other) await settings().update('path', other.path, vscode.ConfigurationTarget.Global)
  else if (choice === 'Open Settings') void vscode.commands.executeCommand('workbench.action.openSettings', 'fogu.path')
  else if (choice === 'Show Output') output.show()
}

/** `folder\0spec` -> the file of a package import that the compiler resolved, or null if it did not. */
const resolved = new Map<string, string | null>()
const asking = new Map<string, Promise<void>>()
const packageKey = (from: string, spec: string) => `${dirname(from)}\0${spec}`

/**
 * The file of a package import, as `fogu` resolves it (fogu_modules/, fogu.lock, libs/, the global packages):
 * a check of `import * as m from "spec"` from the same file lists the modules it loaded, the imported one right
 * before the file itself. Until it answers, there is none.
 */
function resolvePackage(from: string, spec: string): string | undefined {
  const key = packageKey(from, spec)
  if (resolved.has(key)) return resolved.get(key) ?? undefined
  if (!asking.has(key) && core.isPackageImport(spec) && compiler?.ok) {
    const fogu = compiler.path
    asking.set(key, (async () => {
      try {
        const r = await run(fogu, ['check', '--json', '--types', '--stdin', '--lib', from], dirname(from), `import * as m from "${spec}"\n`)
        const modules = types.parseInfo(r.stdout)?.modules ?? []
        const self = modules.findIndex((m) => core.samePath(m, from))
        const found = !core.parseReport(r.stdout) && self > 0 ? modules[self - 1] : undefined
        resolved.set(key, found && !found.startsWith('fogu:') ? openPath(found) : null)
      } catch (e) {
        log(`fogu: the package "${spec}" of ${from}: ${e}`)
        resolved.set(key, null)
      } finally {
        asking.delete(key)
      }
    })())
  }
  return undefined
}

/** The packages that `text` imports, and those of its local modules and packages, resolved before they are needed. */
async function resolveImports(file: string, text: string, depth = 0): Promise<void> {
  if (depth > 3) return
  for (const i of core.imports(text)) {
    const local = core.moduleFile(file, i.path)
    if (!local && !core.isPackageImport(i.path)) continue
    if (!local) {
      resolvePackage(file, i.path)
      await asking.get(packageKey(file, i.path))
    }
    const next = local ?? resolved.get(packageKey(file, i.path))
    if (!next) continue
    try {
      await resolveImports(next, readFileSync(next, 'utf8'), depth + 1)
    } catch {
      // gone meanwhile
    }
  }
}

/** The path of the open document that is this file, if one is: the compiler gives real paths. */
function openPath(path: string): string {
  if (path.startsWith('fogu:')) return path
  return vscode.workspace.textDocuments.find((d) => d.uri.scheme === 'file' && core.samePath(d.uri.fsPath, path))?.uri.fsPath ?? path
}

/** `fogu:net/tcp` <-> fogu-std:/fogu/net/tcp.fg */
const standardUri = (module: string) => vscode.Uri.from({ scheme: STANDARD, path: `/${module.replace(':', '/')}.fg` })
const standardName = (uri: vscode.Uri) => uri.path.slice(1).replace('/', ':').replace(/\.fg$/, '')

function world(doc: vscode.TextDocument): types.World {
  const file = doc.uri.scheme === STANDARD ? standardName(doc.uri) : doc.uri.fsPath
  return {
    file,
    text: doc.getText(),
    info: known.get(doc.uri.toString()) ?? { types: [], modules: [] },
    standard,
    resolve: resolvePackage,
    read: (path) => {
      const open = vscode.workspace.textDocuments.find((d) => d.uri.scheme === 'file' && core.samePath(d.uri.fsPath, path))
      if (open) return open.getText()
      try {
        return readFileSync(path, 'utf8')
      } catch {
        return undefined
      }
    },
  }
}

/** A declaration, and the comment above it. */
function show(m: types.Member): vscode.MarkdownString {
  const text = new vscode.MarkdownString().appendCodeblock(m.detail, LANGUAGE)
  return m.doc ? text.appendMarkdown(`\n${m.doc}`) : text
}

function executable(): string | undefined {
  const fogu = core.findFogu(settings().get('path', ''))
  if (!fogu && !warned) {
    warned = true
    void vscode.window.showWarningMessage('Fôgu: the "fogu" executable was not found. Install it, or set its path.', 'Open Settings').then((choice) => {
      if (choice) void vscode.commands.executeCommand('workbench.action.openSettings', 'fogu.path')
    })
  }
  return fogu
}

/** Shows the first error of each file, also before it is saved. */
class Checker implements vscode.Disposable {
  private errors = vscode.languages.createDiagnosticCollection(LANGUAGE)
  private timers = new Map<string, NodeJS.Timeout>()
  /** Checked file -> file that has its error: it may be an imported one. */
  private shown = new Map<string, vscode.Uri>()

  schedule(doc: vscode.TextDocument, delay: number): void {
    if (!isFogu(doc) || doc.uri.scheme !== 'file' || !vscode.workspace.isTrusted) return
    const key = doc.uri.toString()
    clearTimeout(this.timers.get(key))
    this.timers.set(key, setTimeout(() => void this.check(doc), delay))
  }

  private async check(doc: vscode.TextDocument): Promise<void> {
    // a fogu that cannot answer `check --json --types` is not asked: loadStandard has said why
    const fogu = compiler?.ok ? compiler.path : undefined
    if (!fogu || doc.isClosed) return
    const { version } = doc
    const typed = Object.keys(standard).length > 0
    const text = doc.getText()
    const file = doc.uri.fsPath
    const args = ['check', '--json', ...(typed ? ['--types'] : []), '--stdin', ...(core.hasMain(text) ? [] : ['--lib']), file]
    let report: core.Report | undefined
    let info: types.Info | undefined
    try {
      const r = await run(fogu, args, dirname(file), text)
      report = core.parseReport(r.stdout)
      info = types.parseInfo(r.stdout)
      if (!report && r.status !== 0) log(`fogu ${args.join(' ')}: exit ${r.status}\n${r.stderr}`)
    } catch (e) {
      log(`fogu check: ${e}`)
      return
    }
    // the text changed meanwhile: another check is on its way
    if (doc.isClosed || doc.version !== version) return
    this.clear(doc)
    if (info) {
      // the compiler gives real paths; the open files are known by the paths that VS Code gives them
      info.modules = info.modules.map((m) => (core.samePath(m, file) ? file : openPath(m)))
      // a check that stopped at an error has the types of what it saw before it: the others are of the last one
      known.set(doc.uri.toString(), report ? types.merge(known.get(doc.uri.toString()), info) : info)
    }
    void resolveImports(file, text)
    if (!report) return
    const where = vscode.Uri.file(isAbsolute(report.file) ? report.file : resolve(dirname(file), report.file))
    const range = new vscode.Range(report.line - 1, report.column - 1, report.endLine - 1, report.endColumn - 1)
    const error = new vscode.Diagnostic(range, report.note ? `${report.message}\n${report.note}` : report.message)
    error.source = 'fogu'
    this.errors.set(where, [error])
    this.shown.set(doc.uri.toString(), where)
  }

  clear(doc: vscode.TextDocument): void {
    const key = doc.uri.toString()
    this.errors.delete(doc.uri)
    const other = this.shown.get(key)
    if (other) this.errors.delete(other)
    this.shown.delete(key)
  }

  close(doc: vscode.TextDocument): void {
    clearTimeout(this.timers.get(doc.uri.toString()))
    this.timers.delete(doc.uri.toString())
    known.delete(doc.uri.toString())
    this.clear(doc)
  }

  dispose(): void {
    this.timers.forEach((t) => clearTimeout(t))
    this.errors.dispose()
  }
}

function run(fogu: string, args: string[], cwd: string, input = ''): Promise<{ status: number | null; stdout: string; stderr: string }> {
  return new Promise((done, fail) => {
    const child = spawn(fogu, args, { cwd, timeout: 30_000 })
    let stdout = ''
    let stderr = ''
    child.stdout.setEncoding('utf8').on('data', (d: string) => (stdout += d))
    child.stderr.setEncoding('utf8').on('data', (d: string) => (stderr += d))
    child.on('error', fail)
    child.on('close', (status) => done({ status, stdout, stderr }))
    child.stdin.on('error', () => {})
    child.stdin.end(input)
  })
}

/** Runs `fogu` in a terminal, without a shell that could interpret the names of files. */
async function terminal(name: string, args: string[], cwd: string): Promise<void> {
  const fogu = executable()
  if (!fogu) return
  const task = new vscode.Task({ type: LANGUAGE, args }, vscode.TaskScope.Workspace, name, 'Fôgu', new vscode.ProcessExecution(fogu, args, { cwd }))
  task.presentationOptions = { clear: true, focus: false, panel: vscode.TaskPanelKind.Shared, showReuseMessage: false }
  await vscode.tasks.executeTask(task)
}

/** `fogu test`, for one test, a file or the whole project. */
async function runTests(uri?: vscode.Uri, name?: string): Promise<void> {
  await vscode.workspace.saveAll(false)
  const root = uri ? (core.projectOf(uri.fsPath) ?? dirname(uri.fsPath)) : currentProject()
  if (root) await terminal('test', ['test', ...(uri ? [uri.fsPath] : []), ...(name ? ['-t', name] : [])], root)
}

/** The project when the file is its entry or one of its modules; a file with its own main runs alone. */
async function program(command: 'run' | 'build' | 'build run', uri?: vscode.Uri): Promise<void> {
  const file = (uri ?? vscode.window.activeTextEditor?.document.uri)?.fsPath
  if (!file) return
  await vscode.workspace.saveAll(false)
  const root = core.projectOf(file)
  const alone = !root || (core.entryOf(root) !== file && core.hasMain(readFileSync(file, 'utf8')))
  await terminal(command, [...command.split(' '), ...(alone ? [file] : [])], alone ? dirname(file) : root)
}

function currentProject(): string | undefined {
  const active = vscode.window.activeTextEditor?.document.uri
  const from = active?.scheme === 'file' ? active.fsPath : join(vscode.workspace.workspaceFolders?.[0]?.uri.fsPath ?? '', 'x')
  const root = isAbsolute(from) ? core.projectOf(from) : undefined
  if (!root) void vscode.window.showErrorMessage('Fôgu: this is not a project (no fogu.json).')
  return root
}

async function newProject(): Promise<void> {
  const fogu = executable()
  if (!fogu) return
  const kind = await vscode.window.showQuickPick([{ label: 'Program', description: 'with fn main' }, { label: 'Library', description: 'a package for other projects' }], { title: 'New Fôgu project' })
  const name = kind && (await vscode.window.showInputBox({
    title: 'Name of the project',
    validateInput: (v) => (/^[A-Za-z][A-Za-z0-9_-]*$/.test(v) ? undefined : 'Letters, digits, - and _, starting with a letter'),
  }))
  const folder = name && (await vscode.window.showOpenDialog({ canSelectFiles: false, canSelectFolders: true, openLabel: 'Create here' }))?.[0]
  if (!kind || !name || !folder) return
  const r = await run(fogu, ['new', name, ...(kind.label === 'Library' ? ['--lib'] : [])], folder.fsPath)
  if (r.status !== 0) void vscode.window.showErrorMessage(`Fôgu: ${r.stderr}`)
  else await vscode.commands.executeCommand('vscode.openFolder', vscode.Uri.joinPath(folder, name), { forceNewWindow: !!vscode.workspace.workspaceFolders })
}

async function addPackage(): Promise<void> {
  const root = currentProject()
  const source = root && (await vscode.window.showInputBox({ title: 'Add a package', prompt: 'user/repo, user/repo@^1.2.0, a git URL or ./folder' }))
  if (root && source) await terminal('add', ['add', ...source.trim().split(/\s+/)], root)
}

const KINDS: Record<core.Kind, [vscode.SymbolKind, vscode.CompletionItemKind]> = {
  function: [vscode.SymbolKind.Function, vscode.CompletionItemKind.Function],
  struct: [vscode.SymbolKind.Struct, vscode.CompletionItemKind.Struct],
  method: [vscode.SymbolKind.Method, vscode.CompletionItemKind.Method],
  field: [vscode.SymbolKind.Field, vscode.CompletionItemKind.Field],
  variable: [vscode.SymbolKind.Variable, vscode.CompletionItemKind.Variable],
  constant: [vscode.SymbolKind.Constant, vscode.CompletionItemKind.Constant],
}

function outline(doc: vscode.TextDocument): vscode.DocumentSymbol[] {
  const top: vscode.DocumentSymbol[] = []
  for (const d of core.declarations(doc.getText())) {
    const name = new vscode.Range(doc.positionAt(d.start), doc.positionAt(d.end))
    const whole = new vscode.Range(doc.lineAt(name.start.line).range.start, doc.positionAt(d.stop))
    const symbol = new vscode.DocumentSymbol(d.name, '', KINDS[d.kind][0], whole, name)
    if (d.parent) top.at(-1)?.children.push(symbol)
    else top.push(symbol)
  }
  return top
}

type Found = { doc: vscode.TextDocument; declaration: core.Declaration }

/** Where the name at a position is declared: here, or in the module it is imported from. */
async function find(doc: vscode.TextDocument, at: vscode.Position): Promise<Found[]> {
  const range = doc.getWordRangeAtPosition(at)
  if (!range) return []
  const text = doc.getText()
  const member = types.describe(world(doc), doc.offsetAt(range.start))
  if (member?.module || member?.target) {
    const uri = member.module in standard ? standardUri(member.module) : vscode.Uri.file(member.module)
    const target = await vscode.workspace.openTextDocument(member.module === world(doc).file ? doc.uri : uri)
    const { detail, kind } = member
    const name = member.target ? '' : (/^(?:fn|struct|let|const)?\s*([\p{L}_][\p{L}\p{N}_]*)/u.exec(detail)?.[1] ?? member.name)
    const declaration: core.Declaration = { name, kind: kind === 'module' ? 'constant' : kind, detail, start: member.start, end: member.start + name.length, stop: member.start }
    return [{ doc: target, declaration }]
  }
  if (core.code(text)[doc.offsetAt(range.start)] === ' ') return []
  const word = doc.getText(range)
  const owner = /([\p{L}_][\p{L}\p{N}_]*)\s*\.\s*$/u.exec(doc.lineAt(range.start.line).text.slice(0, range.start.character))?.[1]
  for (const i of core.imports(text)) {
    const name = owner ? (i.modules.includes(owner) ? word : undefined) : i.names.get(word)
    const file = name && (core.moduleFile(doc.uri.fsPath, i.path) ?? resolvePackage(doc.uri.fsPath, i.path))
    if (!file) continue
    const module = await vscode.workspace.openTextDocument(file)
    return core.declarations(module.getText()).filter((d) => d.name === name && !d.parent).map((declaration) => ({ doc: module, declaration }))
  }
  // without the type of `x`, `x.name` is not looked for: it could be a member of any struct
  return owner ? [] : core.declarations(text).filter((d) => d.name === word && !d.parent).map((declaration) => ({ doc, declaration }))
}

function complete(doc: vscode.TextDocument, at: vscode.Position): vscode.CompletionItem[] {
  const text = doc.getText()
  const item = (name: string, kind: vscode.CompletionItemKind, detail?: string) => Object.assign(new vscode.CompletionItem(name, kind), { detail })
  const of = (d: core.Declaration) => item(d.name, KINDS[d.kind][1], d.detail)
  const { CompletionItemKind: K } = vscode
  const line = doc.lineAt(at.line).text.slice(0, at.character)
  // the names of the modules, in `from "..."`
  if (/\bfrom\s*["'][^"']*$/.test(line)) {
    const start = at.translate(0, -/[^"']*$/.exec(line)![0].length)
    return Object.keys(standard).filter((m) => m !== 'fogu:prelude').map((m) =>
      Object.assign(item(m, K.Module), { range: new vscode.Range(start, at), filterText: m }))
  }
  const w = world(doc)
  const members = types.completions(w, doc.offsetAt(at))
  // after a dot: what the type has, from the compiler and the sources; nothing if the type is not known
  if (members) {
    return members.map((m) => {
      const kind = m.kind === 'module' ? K.Module : /^(extern\s+)?fn\b/.test(m.detail) ? K.Function : KINDS[m.kind][1]
      return Object.assign(item(m.name, kind, m.detail), { documentation: show(m) })
    })
  }
  const all = core.imports(text)
  return [
    ...types.localsAt(w, doc.offsetAt(at)).map((l) => Object.assign(item(l.name, K.Variable, l.type && `${l.name}: ${l.type}`), { sortText: `0${l.name}` })),
    ...core.declarations(text).filter((d) => !d.parent && d.name !== 'main').map(of),
    ...all.flatMap((i) => [...[...i.names.keys()].map((n) => item(n, K.Reference, i.path)), ...i.modules.map((n) => item(n, K.Module, i.path))]),
    ...Object.entries(core.builtins).filter(([n]) => n !== 'fg').map(([n, detail]) => item(n, K.Function, detail)),
    ...core.keywords.map((n) => item(n, K.Keyword)),
    ...core.types.map((n) => item(n, K.TypeParameter)),
  ]
}

/** What the tests can ask the extension. */
export type Api = { compiler(): typeof compiler; ready(): Promise<void>; log(): string }

export function activate(context: vscode.ExtensionContext): Api {
  // fogu.json and fogu.lock are the languages fogu-json and fogu-lock, for their icons; the JSON
  // extension serves them (jsonLanguageParticipants) but only starts on a json or jsonc file.
  vscode.extensions.getExtension('vscode.json-language-features')?.activate().then(undefined, () => undefined)
  output = vscode.window.createOutputChannel('Fôgu')
  status = vscode.window.createStatusBarItem('fogu.version', vscode.StatusBarAlignment.Right, 100)
  status.name = 'Fôgu'
  status.command = 'fogu.showOutput'
  const checker = new Checker()
  const mode = () => settings().get('check', 'type')
  const checkAll = () => vscode.workspace.textDocuments.forEach((d) => mode() !== 'off' && checker.schedule(d, 0))
  const reload = () => void (loading = loadStandard().then(checkAll))
  const inFiles: vscode.DocumentSelector = [{ language: LANGUAGE }, { language: TEST_LANGUAGE }]
  // a module that changes outside the editor changes what the open files that import it are
  const modules = vscode.workspace.createFileSystemWatcher('**/*.fg')
  const recheck = (uri: vscode.Uri) => vscode.workspace.textDocuments.forEach((d) => d.uri.toString() !== uri.toString() && mode() !== 'off' && checker.schedule(d, 500))
  // and so do fogu.json, fogu.lock and the packages of libs/ and fogu_modules/
  const manifests = vscode.workspace.createFileSystemWatcher('**/{fogu.json,fogu.lock}')
  const repackage = () => {
    resolved.clear()
    checkAll()
  }
  const inPackage = (uri: vscode.Uri) => /[\\/](libs|fogu_modules)[\\/]/.test(uri.fsPath)
  context.subscriptions.push(
    output,
    status,
    checker,
    modules,
    manifests,
    modules.onDidChange(recheck),
    modules.onDidCreate((uri) => (inPackage(uri) ? repackage() : recheck(uri))),
    modules.onDidDelete((uri) => (inPackage(uri) ? repackage() : recheck(uri))),
    manifests.onDidChange(repackage),
    manifests.onDidCreate(repackage),
    manifests.onDidDelete(repackage),
    vscode.commands.registerCommand('fogu.showOutput', () => output.show()),
    vscode.workspace.onDidOpenTextDocument((d) => mode() !== 'off' && checker.schedule(d, 0)),
    // saving a module may correct, or break, the open files that import it
    vscode.workspace.onDidSaveTextDocument((d) => isFogu(d) && checkAll()),
    vscode.workspace.onDidChangeTextDocument((e) => e.contentChanges.length && mode() === 'type' && checker.schedule(e.document, 300)),
    vscode.workspace.onDidCloseTextDocument((d) => checker.close(d)),
    vscode.workspace.onDidGrantWorkspaceTrust(reload),
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (!e.affectsConfiguration('fogu')) return
      warned = false
      if (mode() === 'off') vscode.workspace.textDocuments.forEach((d) => checker.close(d))
      reload()
    }),
    vscode.commands.registerCommand('fogu.run', (uri?: vscode.Uri) => program('run', uri)),
    vscode.commands.registerCommand('fogu.buildRun', (uri?: vscode.Uri) => program('build run', uri)),
    vscode.commands.registerCommand('fogu.build', (uri?: vscode.Uri) => program('build', uri)),
    vscode.commands.registerCommand('fogu.test', () => runTests()),
    vscode.commands.registerCommand('fogu.testOne', runTests),
    vscode.commands.registerCommand('fogu.newProject', newProject),
    vscode.commands.registerCommand('fogu.addPackage', addPackage),
    vscode.commands.registerCommand('fogu.installPackages', async () => {
      const root = currentProject()
      if (root) await terminal('install', ['install'], root)
    }),
    vscode.languages.registerDocumentSymbolProvider(inFiles, { provideDocumentSymbols: outline }),
    vscode.languages.registerDefinitionProvider(inFiles, {
      provideDefinition: async (doc, at) => (await find(doc, at)).map((f) => new vscode.Location(f.doc.uri, f.doc.positionAt(f.declaration.start))),
    }),
    vscode.languages.registerHoverProvider(inFiles, {
      provideHover: async (doc, at) => {
        const at0 = doc.getWordRangeAtPosition(at)
        const member = at0 && types.describe(world(doc), doc.offsetAt(at0.start))
        if (member) return new vscode.Hover(show(member), at0)
        const found = await find(doc, at)
        if (found.length) return new vscode.Hover(found.map((f) => new vscode.MarkdownString().appendCodeblock(f.declaration.detail, LANGUAGE)))
        const range = doc.getWordRangeAtPosition(at)
        const word = doc.getText(range)
        const known = range && core.code(doc.getText())[doc.offsetAt(range.start)] !== ' ' && Object.hasOwn(core.builtins, word)
        return known ? new vscode.Hover(core.builtins[word]!, range) : undefined
      },
    }),
    vscode.languages.registerCompletionItemProvider(inFiles, { provideCompletionItems: complete }, '.'),
    vscode.languages.registerSignatureHelpProvider(inFiles, {
      provideSignatureHelp: (doc, at) => {
        const call = types.callAt(world(doc), doc.offsetAt(at))
        if (!call) return undefined
        const { member, argument } = call
        const help = new vscode.SignatureHelp()
        const signature = new vscode.SignatureInformation(member.detail, member.doc)
        signature.parameters = types.signature(member.detail)!.params.map((p) => new vscode.ParameterInformation(p))
        help.signatures = [signature]
        help.activeParameter = argument
        return help
      },
    }, '(', ','),
    vscode.workspace.registerTextDocumentContentProvider(STANDARD, { provideTextDocumentContent: (uri) => standard[standardName(uri)] }),
    vscode.languages.registerCodeLensProvider(inFiles, {
      provideCodeLenses: (doc) =>
        core.declarations(doc.getText()).filter((d) => d.kind === 'function').flatMap((d) => {
          const at = doc.positionAt(d.start)
          const lens = (title: string, command: string, args: unknown[]) => [new vscode.CodeLens(new vscode.Range(at, at), { title, command, arguments: args })]
          if (d.name === 'main') return lens('$(play) Run', 'fogu.run', [doc.uri])
          if (core.isTest(doc.fileName) && d.name.startsWith('test_')) return lens('$(beaker) Run Test', 'fogu.testOne', [doc.uri, d.name])
          return []
        }),
    }),
  )
  reload()
  return { compiler: () => compiler, ready: () => loading, log: () => logged }
}
