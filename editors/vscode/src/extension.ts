import * as vscode from 'vscode'
import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, isAbsolute, join, resolve, sep } from 'node:path'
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
/** The last lines written to the output channel, for the e2e tests (run.sh sets FOGU_E2E). */
let logged = ''
const log = (line: string) => {
  if (process.env.FOGU_E2E) logged = `${logged}${line}\n`.slice(-20_000)
  output.appendLine(line)
}
/** The last types that the compiler gave for each file, with the text they are of: what is being written may not be a program. */
const known = new Map<string, types.Known>()
/** `fogu:fs` -> its source, of the installed compiler. */
let standard: Record<string, string> = {}
const STANDARD = 'fogu-std'
/** The processes of fogu that are running, to stop them when the extension stops. */
const children = new Set<ReturnType<typeof spawn>>()

/** Asks the fogu that was found what it is, and for its standard modules; says so if it cannot be used. */
async function loadStandard(): Promise<void> {
  standard = {}
  compiler = undefined
  forgetPackages()
  const fogu = vscode.workspace.isTrusted ? executable() : undefined
  if (!fogu) {
    showStatus()
    return
  }
  let version: core.Version | undefined
  let why = ''
  let broken = false
  try {
    const r = await run(fogu, ['--version'], process.cwd())
    version = core.parseVersion(`${r.stdout}\n${r.stderr}`)
    if (r.status === null) why = '`fogu --version` did not answer in 30 s'
    else if (!version) why = `\`fogu --version\` printed: ${(r.stdout + r.stderr).trim().slice(0, 200)}`
  } catch (e) {
    why = String(e)
  }
  if (core.supported(version)) {
    try {
      const r = await run(fogu, ['modules'], process.cwd())
      if (r.status === 0) standard = JSON.parse(r.stdout) as Record<string, string>
      else why = `\`fogu modules\` failed: ${r.stderr.trim().slice(0, 200)}`
    } catch (e) {
      why = `\`fogu modules\` failed: ${e}`
    }
    broken = !!why
  } else if (version) why = `it is ${version.text}; the extension needs 0.9 or later, for \`fogu check --json --types\` and \`fogu modules\``
  compiler = { path: fogu, version, ok: !why }
  log(`fogu: ${fogu}${version ? ` (${version.text})` : ''}${why ? ` cannot be used: ${why}` : ''}`)
  showStatus()
  if (why) void warnOld(fogu, why, broken)
}

function showStatus(): void {
  status.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground')
  if (!vscode.workspace.isTrusted) {
    status.text = '$(shield) Fôgu: restricted'
    status.tooltip = 'This workspace is not trusted: fogu is not run, so there are no errors, types or completion. Trust the workspace to use them.'
  } else if (!compiler) {
    status.text = '$(warning) Fôgu: no fogu'
    status.tooltip = 'The fogu executable was not found: install it, or set fogu.path. Click for the output.'
  } else {
    status.text = `${compiler.ok ? '$(flame)' : '$(warning)'} Fôgu ${compiler.version?.text ?? '?'}`
    status.tooltip = `${compiler.path}${compiler.ok ? '' : '\nThis fogu cannot check files while you type: click for what to do.'}`
    if (compiler.ok) status.backgroundColor = undefined
  }
  status.show()
}

/** Where fogu.path is set: the new value goes to the same place. */
function pathTarget(): vscode.ConfigurationTarget {
  const set = settings().inspect<string>('path')
  if (set?.workspaceFolderValue !== undefined) return vscode.ConfigurationTarget.WorkspaceFolder
  if (set?.workspaceValue !== undefined) return vscode.ConfigurationTarget.Workspace
  return vscode.ConfigurationTarget.Global
}

/** A fogu that cannot be used, such as a 0.8 first in the PATH: say which one it is, and how to use another. */
async function warnOld(fogu: string, why: string, broken: boolean): Promise<void> {
  let other: { path: string; version: core.Version } | undefined
  for (const path of core.allFogus('').filter((p) => !core.samePath(p, fogu))) {
    try {
      const r = await run(path, ['--version'], process.cwd())
      const v = core.parseVersion(`${r.stdout}\n${r.stderr}`)
      if (v && core.supported(v)) {
        other = { path, version: v }
        break
      }
    } catch {
      // not one that runs
    }
  }
  // never the same fogu again: the usual place is named only if this one is not there
  const usual = join(homedir(), '.fogu', 'bin', process.platform === 'win32' ? 'fogu.exe' : 'fogu')
  const setting = !!settings().get('path', '')
  const restart = 'in the PATH and restart VS Code'
  const fix = setting
    ? other
      ? `It is the one of the setting fogu.path: set it to another fogu 0.9, such as ${other.path}.`
      : core.samePath(fogu, usual)
        ? 'It is the one of the setting fogu.path. Install Fôgu 0.9 with install.sh, which replaces it, or set fogu.path to a fogu 0.9 elsewhere.'
        : `It is the one of the setting fogu.path: set it to another fogu 0.9, or install Fôgu 0.9 (install.sh puts it in ${usual}) and set it to that one.`
    : other
      ? `It was found first in the PATH. Set fogu.path to another fogu 0.9, such as ${other.path}, or put ${dirname(other.path)} before ${dirname(fogu)} ${restart}.`
      : core.samePath(fogu, usual)
        ? 'It was found first in the PATH. Install Fôgu 0.9 with install.sh, which replaces it, or set fogu.path to a fogu 0.9 elsewhere.'
        : `It was found first in the PATH. Install Fôgu 0.9 (install.sh puts it in ${usual}) and set fogu.path to it, or put ${dirname(usual)} before ${dirname(fogu)} ${restart}.`
  const message = broken
    ? `Fôgu: ${fogu} could not describe its standard modules (${why}): install it again. ${fix}`
    : `Fôgu: ${fogu} cannot be used (${why}). Errors while typing, types, completion and signatures need Fôgu 0.9. ${fix}`
  log(message)
  const use = other && `Use ${other.version.text}`
  const choice = await vscode.window.showWarningMessage(message, ...[use, 'Open Settings', 'Show Output'].filter((c): c is string => !!c))
  if (choice === use && other) await settings().update('path', other.path, pathTarget())
  else if (choice === 'Open Settings') void vscode.commands.executeCommand('workbench.action.openSettings', 'fogu.path')
  else if (choice === 'Show Output') output.show()
}

/**
 * `folder\0spec` -> the file of a package import that the compiler resolved, or null if it did not. All are
 * forgotten when what decides them changes (fogu.json, fogu.lock, a file under libs/ or fogu_modules/, the
 * settings); a package also when one of its files changes.
 */
const resolved = new Map<string, string | null>()
const asking = new Map<string, Promise<void>>()
const packageKey = (from: string, spec: string) => `${dirname(from)}\0${spec}`
/** The folders of resolved packages outside the workspace, which are watched. */
const watched = new Map<string, vscode.Disposable>()

/** Counts the times all were forgotten: an answer to an older question is not kept. */
let packagesAsked = 0
/** Set by activate: a file of a package outside the workspace changed. */
let packageChanged: (uri: vscode.Uri) => void = () => {}

function forgetPackages(): void {
  stale()
  packagesAsked++
  resolved.clear()
  asking.clear()
  watched.forEach((w) => w.dispose())
  watched.clear()
}

/**
 * A file changed: the packages that have it are asked again; with `misses`, a file of a package, also the imports
 * that were not found, as the change may have fixed the package (a syntax error gives no modules at all).
 */
function forgetPackagesOf(uri: vscode.Uri, misses = false): void {
  for (const [key, file] of resolved) {
    if (file === null ? misses : core.samePath(dirname(file), dirname(uri.fsPath)) || uri.fsPath.startsWith(dirname(file) + sep)) resolved.delete(key)
  }
}

/** Files outside the workspace are not seen by its watchers: those of a global package are watched by themselves. */
function watchPackage(file: string): void {
  const folder = dirname(file)
  if (watched.has(folder) || vscode.workspace.getWorkspaceFolder(vscode.Uri.file(file))) return
  const w = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(vscode.Uri.file(folder), '**/*'))
  const forget = (uri: vscode.Uri) => {
    forgetPackagesOf(uri, true)
    packageChanged(uri)
  }
  watched.set(folder, vscode.Disposable.from(w, w.onDidChange(forget), w.onDidCreate(forget), w.onDidDelete(forget)))
}

/**
 * The file of a package import, as `fogu` resolves it (fogu_modules/, fogu.lock, libs/, the global packages):
 * a check of `import * as m from "spec"` from the same file lists the modules it loaded, the imported one right
 * before the file itself, also when the package has an error. Until it answers, there is none.
 */
function resolvePackage(from: string, spec: string): string | undefined {
  const key = packageKey(from, spec)
  if (resolved.has(key)) return resolved.get(key) ?? undefined
  if (!asking.has(key) && core.isPackageImport(spec) && compiler?.ok) {
    const fogu = compiler.path
    const asked = packagesAsked
    asking.set(key, (async () => {
      try {
        const r = await run(fogu, ['check', '--json', '--types', '--stdin', '--lib', from], dirname(from), `import * as m from "${spec}"\n`)
        const modules = types.parseInfo(r.stdout)?.modules ?? []
        const self = modules.findIndex((m) => core.samePath(m, from))
        const found = self > 0 ? modules[self - 1] : undefined
        const file = found && !found.startsWith('fogu:') ? openPath(found) : null
        // forgotten meanwhile: this answer may be an old one
        if (asked !== packagesAsked) return
        resolved.set(key, file)
        stale()
        if (file) watchPackage(file)
      } catch (e) {
        log(`fogu: the package "${spec}" of ${from}: ${e}`)
        if (asked === packagesAsked) resolved.set(key, null)
      } finally {
        if (asked === packagesAsked) asking.delete(key)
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

/** The types of the last check, for the text as it is now (see types.typesFor); kept for one version. */
const moved = new Map<string, { version: number; mode: string; from: types.Known | undefined; now: { info: types.Info; old: boolean } }>()
function typesNow(doc: vscode.TextDocument): { info: types.Info; old: boolean } {
  const key = doc.uri.toString()
  const last = known.get(key)
  const mode = settings().get('check', 'type')
  const kept = moved.get(key)
  if (kept?.version === doc.version && kept.mode === mode && kept.from === last) return kept.now
  const now = types.typesFor(last, doc.getText(), mode)
  moved.set(key, { version: doc.version, mode, from: last, now })
  return now
}

/** Is a check of this text on its way? Then VS Code is to ask for the completion again. */
const pending = (doc: vscode.TextDocument) =>
  types.checkPending(settings().get('check', 'type'), !!compiler?.ok && vscode.workspace.isTrusted, doc.uri.scheme === 'file' && !doc.isUntitled, known.get(doc.uri.toString()), doc.getText())

function world(doc: vscode.TextDocument): types.World {
  const file = doc.uri.scheme === STANDARD ? standardName(doc.uri) : doc.uri.fsPath
  return {
    file,
    text: doc.getText(),
    ...typesNow(doc),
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

/** `fogu fmt`, for "Format Document". A file with an error stays as it is: the error is already shown. */
async function layOut(doc: vscode.TextDocument): Promise<vscode.TextEdit[]> {
  const fogu = compiler?.ok ? compiler.path : undefined
  if (!fogu || !vscode.workspace.isTrusted) return []
  const text = doc.getText()
  const { version } = doc
  try {
    const r = await run(fogu, ['fmt', '--stdin', doc.uri.fsPath], dirname(doc.uri.fsPath), text, () => {})
    if (r.status !== 0) log(`fogu fmt: ${r.stderr}`)
    if (r.status !== 0 || doc.version !== version || r.stdout === text) return []
    return [vscode.TextEdit.replace(new vscode.Range(doc.positionAt(0), doc.positionAt(text.length)), r.stdout)]
  } catch (e) {
    log(`fogu fmt: ${e}`)
    return []
  }
}

/** Shows the first error of each file, also before it is saved, and its warnings. */
class Checker implements vscode.Disposable {
  private errors = vscode.languages.createDiagnosticCollection(LANGUAGE)
  private timers = new Map<string, NodeJS.Timeout>()
  /** Checked file -> files that have its error and warnings: they may be imported ones. */
  private shown = new Map<string, vscode.Uri[]>()
  /** The check that is running for each file: a newer one stops it, and only the newest one is shown. */
  private running = new Map<string, { seq: number; stop(): void }>()
  /** The number of the newest check of each file. */
  private newest = new Map<string, number>()
  private seq = 0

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
    const key = doc.uri.toString()
    this.running.get(key)?.stop()
    const seq = ++this.seq
    this.newest.set(key, seq)
    const { version } = doc
    const typed = Object.keys(standard).length > 0
    const text = doc.getText()
    const file = doc.uri.fsPath
    const args = ['check', '--json', ...(typed ? ['--types'] : []), '--stdin', ...(core.hasMain(text) ? [] : ['--lib']), file]
    core.forgetPaths()
    let r: Awaited<ReturnType<typeof run>>
    try {
      r = await run(fogu, args, dirname(file), text, (stop) => this.running.set(key, { seq, stop }))
    } catch (e) {
      if (this.running.get(key)?.seq === seq) log(`fogu check: ${e}`)
      return
    } finally {
      if (this.running.get(key)?.seq === seq) this.running.delete(key)
    }
    // a newer check started, or the text changed meanwhile: another check is on its way
    if (this.newest.get(key) !== seq) return
    if (doc.isClosed || doc.version !== version || r.status === null) return
    const report = core.parseReport(r.stdout)
    const warnings = core.parseWarnings(r.stdout)
    const info = types.parseInfo(r.stdout)
    if (!report && r.status !== 0) log(`fogu ${args.join(' ')}: exit ${r.status}\n${r.stderr}`)
    this.clear(doc)
    if (info) {
      // the compiler gives real paths; the open files are known by the paths that VS Code gives them
      info.modules = info.modules.map((m) => (core.samePath(m, file) ? file : openPath(m)))
      // a check that stopped at an error has the types of what it saw before it, and only those: an old type
      // could be stale, as what it came from may have changed
      known.set(key, { info, text })
      stale()
    }
    void resolveImports(file, text)
    const byFile = new Map<string, vscode.Diagnostic[]>()
    for (const [one, severity] of [...(report ? [[report, vscode.DiagnosticSeverity.Error] as const] : []), ...warnings.map((w) => [w, vscode.DiagnosticSeverity.Warning] as const)]) {
      const where = vscode.Uri.file(isAbsolute(one.file) ? one.file : resolve(dirname(file), one.file))
      const range = new vscode.Range(one.line - 1, one.column - 1, one.endLine - 1, one.endColumn - 1)
      const d = new vscode.Diagnostic(range, one.note ? `${one.message}\n${one.note}` : one.message, severity)
      d.source = 'fogu'
      byFile.set(where.toString(), [...(byFile.get(where.toString()) ?? []), d])
    }
    const uris: vscode.Uri[] = []
    for (const [where, list] of byFile) {
      const uri = vscode.Uri.parse(where)
      this.errors.set(uri, list)
      uris.push(uri)
    }
    this.shown.set(key, uris)
  }

  clear(doc: vscode.TextDocument): void {
    const key = doc.uri.toString()
    this.errors.delete(doc.uri)
    for (const other of this.shown.get(key) ?? []) this.errors.delete(other)
    this.shown.delete(key)
  }

  close(doc: vscode.TextDocument): void {
    const key = doc.uri.toString()
    clearTimeout(this.timers.get(key))
    this.timers.delete(key)
    this.running.get(key)?.stop()
    this.newest.delete(key)
    known.delete(key)
    moved.delete(key)
    this.clear(doc)
  }

  dispose(): void {
    this.timers.forEach((t) => clearTimeout(t))
    this.running.forEach((r) => r.stop())
    this.errors.dispose()
  }
}

/** Runs fogu; `started` gets what stops it. A stopped run ends with the status null. */
function run(fogu: string, args: string[], cwd: string, input = '', started?: (stop: () => void) => void): Promise<{ status: number | null; stdout: string; stderr: string }> {
  return new Promise((done, fail) => {
    const child = spawn(fogu, args, { cwd, timeout: 30_000 })
    children.add(child)
    started?.(() => child.kill())
    let stdout = ''
    let stderr = ''
    child.stdout.setEncoding('utf8').on('data', (d: string) => (stdout += d))
    child.stderr.setEncoding('utf8').on('data', (d: string) => (stderr += d))
    child.on('error', (e) => {
      children.delete(child)
      fail(e)
    })
    child.on('close', (status) => {
      children.delete(child)
      done({ status, stdout, stderr })
    })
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

/** The project when the file is its entry or one of its modules; a file that is a program itself runs alone. */
async function program(command: 'run' | 'build' | 'build run', uri?: vscode.Uri): Promise<void> {
  const file = (uri ?? vscode.window.activeTextEditor?.document.uri)?.fsPath
  if (!file) return
  await vscode.workspace.saveAll(false)
  const root = core.projectOf(file)
  const alone = !root || (core.entryOf(root) !== file && core.isProgram(readFileSync(file, 'utf8')))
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

/** The type of a local, worked out only for the items that VS Code shows (resolveCompletionItem). */
const later = new WeakMap<vscode.CompletionItem, () => string | undefined>()
/** The last completion without a dot, for one version of one file: VS Code asks again while a word is typed. */
let last: { key: string; items: vscode.CompletionItem[] } | undefined
/** Counts what changes a completion without a change of the file: a check, a file on disk, a package found. */
let generation = 0
const stale = () => void generation++

function complete(doc: vscode.TextDocument, at: vscode.Position): vscode.CompletionList {
  const key = `${doc.uri.toString()}\0${doc.version}\0${doc.offsetAt(at)}\0${generation}`
  const items = last?.key === key ? last.items : completeNow(doc, at)
  last = { key, items }
  // before the check of this text, the types of the compiler are not all there: VS Code is to ask again
  return new vscode.CompletionList(items, pending(doc))
}

function completeNow(doc: vscode.TextDocument, at: vscode.Position): vscode.CompletionItem[] {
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
  const offset = doc.offsetAt(at)
  return [
    // the locals first, the closest first
    ...types.localsAt(w, offset).map((l, i) => {
      const local = Object.assign(item(l.name, K.Variable, l.type && `${l.name}: ${l.type}`), { sortText: `0${String(i).padStart(4, '0')}` })
      if (!l.type) later.set(local, () => types.typeAt(w, l.name, offset))
      return local
    }),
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
  let repackaging: NodeJS.Timeout | undefined
  const repackage = () => {
    clearTimeout(repackaging)
    repackaging = setTimeout(() => {
      forgetPackages()
      checkAll()
    }, 300)
  }
  const inPackage = (uri: vscode.Uri) => /[\\/](libs|fogu_modules)[\\/]/.test(uri.fsPath)
  // a change of a file: the packages that have it are asked again, and, for a file of a package, the misses
  const changed = (uri: vscode.Uri) => {
    stale()
    core.forgetPaths()
    forgetPackagesOf(uri, inPackage(uri))
  }
  // a file of a package outside the workspace: the completions, and the open files that may import it
  packageChanged = (uri) => {
    stale()
    core.forgetPaths()
    recheck(uri)
  }
  context.subscriptions.push(
    output,
    status,
    checker,
    modules,
    manifests,
    { dispose: () => clearTimeout(repackaging) },
    modules.onDidChange((uri) => {
      changed(uri)
      recheck(uri)
    }),
    modules.onDidCreate((uri) => (inPackage(uri) ? repackage() : (changed(uri), recheck(uri)))),
    modules.onDidDelete((uri) => (inPackage(uri) ? repackage() : (changed(uri), recheck(uri)))),
    manifests.onDidChange(repackage),
    manifests.onDidCreate(repackage),
    manifests.onDidDelete(repackage),
    vscode.commands.registerCommand('fogu.showOutput', () => output.show()),
    vscode.workspace.onDidOpenTextDocument((d) => mode() !== 'off' && checker.schedule(d, 0)),
    // saving a module may correct, or break, the open files that import it
    vscode.workspace.onDidSaveTextDocument((d) => {
      if (!isFogu(d)) return
      changed(d.uri)
      checkAll()
    }),
    vscode.workspace.onDidChangeTextDocument((e) => {
      if (!e.contentChanges.length || !isFogu(e.document)) return
      // a completion of another file that imports this one may have changed; an edit of a package may fix it
      stale()
      if (inPackage(e.document.uri)) forgetPackagesOf(e.document.uri, true)
      if (mode() === 'type') checker.schedule(e.document, 300)
    }),
    vscode.workspace.onDidCloseTextDocument((d) => checker.close(d)),
    vscode.workspace.onDidGrantWorkspaceTrust(reload),
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration('fogu.path')) {
        // another fogu: asked again, and warned about again
        warned = false
        reload()
      } else if (e.affectsConfiguration('fogu.check')) {
        if (mode() === 'off') vscode.workspace.textDocuments.forEach((d) => checker.close(d))
        else checkAll()
      }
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
    vscode.languages.registerDocumentFormattingEditProvider(inFiles, { provideDocumentFormattingEdits: layOut }),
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
    vscode.languages.registerCompletionItemProvider(inFiles, {
      provideCompletionItems: complete,
      resolveCompletionItem: (item) => {
        const type = later.get(item)?.()
        if (type) item.detail = `${typeof item.label === 'string' ? item.label : item.label.label}: ${type}`
        return item
      },
    }, '.'),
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
  showStatus()
  reload()
  return { compiler: () => compiler, ready: () => loading, log: () => logged }
}

export function deactivate(): void {
  forgetPackages()
  for (const child of children) child.kill()
  children.clear()
}
