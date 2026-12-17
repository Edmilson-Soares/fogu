import * as vscode from 'vscode'
import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { dirname, isAbsolute, join, resolve } from 'node:path'
import * as core from './core.ts'
import * as types from './types.ts'

const LANGUAGE = 'fogu'
const settings = () => vscode.workspace.getConfiguration('fogu')
let output: vscode.OutputChannel
let warned = false
/** The last types that the compiler gave for each file: the text being written may not be a program. */
const known = new Map<string, types.Info>()
/** `fogu:fs` -> its source, of the installed compiler. */
let standard: Record<string, string> = {}
const STANDARD = 'fogu-std'

async function loadStandard(): Promise<void> {
  const fogu = vscode.workspace.isTrusted ? executable() : undefined
  if (!fogu) return
  try {
    const r = await run(fogu, ['modules'], process.cwd())
    if (r.status === 0) standard = JSON.parse(r.stdout) as Record<string, string>
    else output.appendLine('This version of fogu does not describe its modules: install the latest one.')
  } catch (e) {
    output.appendLine(`fogu modules: ${e}`)
  }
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
    read: (path) => {
      const open = vscode.workspace.textDocuments.find((d) => d.uri.scheme === 'file' && d.uri.fsPath === path)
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

/** Shows the first error and the warnings of each file, also before it is saved. */
class Checker implements vscode.Disposable {
  private errors = vscode.languages.createDiagnosticCollection(LANGUAGE)
  private timers = new Map<string, NodeJS.Timeout>()
  /** Checked file -> the files that have its error and warnings: they may be imported ones. */
  private shown = new Map<string, vscode.Uri[]>()

  schedule(doc: vscode.TextDocument, delay: number): void {
    if (doc.languageId !== LANGUAGE || doc.uri.scheme !== 'file' || !vscode.workspace.isTrusted) return
    const key = doc.uri.toString()
    clearTimeout(this.timers.get(key))
    this.timers.set(key, setTimeout(() => void this.check(doc), delay))
  }

  private async check(doc: vscode.TextDocument): Promise<void> {
    const fogu = executable()
    if (!fogu || doc.isClosed) return
    const { version } = doc
    const typed = Object.keys(standard).length > 0
    const text = doc.getText()
    const file = doc.uri.fsPath
    const args = ['check', '--json', ...(typed ? ['--types'] : []), '--stdin', ...(core.hasMain(text) ? [] : ['--lib']), file]
    let report: core.Report | undefined
    let warnings: core.Report[] = []
    let info: types.Info | undefined
    try {
      const r = await run(fogu, args, dirname(file), text)
      report = core.parseReport(r.stdout)
      warnings = core.parseWarnings(r.stdout)
      info = types.parseInfo(r.stdout)
      if (!report && r.status !== 0) output.appendLine(`fogu ${args.join(' ')}: exit ${r.status}\n${r.stderr}`)
    } catch (e) {
      output.appendLine(`fogu check: ${e}`)
      return
    }
    // the text changed meanwhile: another check is on its way
    if (doc.isClosed || doc.version !== version) return
    this.clear(doc)
    // with an error in the syntax there are no types: the old ones are better than none
    if (info && (info.types.length || !report)) known.set(doc.uri.toString(), info)
    // each file with its own diagnostics: the error may be in an imported one
    const byFile = new Map<string, [vscode.Uri, vscode.Diagnostic[]]>()
    for (const r of [...(report ? [report] : []), ...warnings]) {
      const where = vscode.Uri.file(isAbsolute(r.file) ? r.file : resolve(dirname(file), r.file))
      const range = new vscode.Range(r.line - 1, r.column - 1, r.endLine - 1, r.endColumn - 1)
      const severity = r.severity === 'warning' ? vscode.DiagnosticSeverity.Warning : vscode.DiagnosticSeverity.Error
      const d = new vscode.Diagnostic(range, r.note ? `${r.message}\n${r.note}` : r.message, severity)
      d.source = 'fogu'
      const entry = byFile.get(where.toString()) ?? [where, []]
      entry[1].push(d)
      byFile.set(where.toString(), entry)
    }
    for (const [where, diagnostics] of byFile.values()) this.errors.set(where, diagnostics)
    this.shown.set(doc.uri.toString(), [...byFile.values()].map(([where]) => where))
  }

  clear(doc: vscode.TextDocument): void {
    const key = doc.uri.toString()
    this.errors.delete(doc.uri)
    for (const other of this.shown.get(key) ?? []) this.errors.delete(other)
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
    const file = name && core.moduleFile(doc.uri.fsPath, i.path)
    if (!file) continue
    const module = await vscode.workspace.openTextDocument(file)
    return core.declarations(module.getText()).filter((d) => d.name === name && !d.parent).map((declaration) => ({ doc: module, declaration }))
  }
  // without types, `x.name` may be the member of any struct of the file
  return core.declarations(text).filter((d) => d.name === word && !!d.parent === !!owner).map((declaration) => ({ doc, declaration }))
}

async function complete(doc: vscode.TextDocument, at: vscode.Position): Promise<vscode.CompletionItem[]> {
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
  const members = types.completions(world(doc), doc.offsetAt(at))
  if (members?.length) {
    return members.map((m) => {
      const kind = m.kind === 'module' ? K.Module : m.detail.startsWith('fn') ? K.Function : KINDS[m.kind][1]
      return Object.assign(item(m.name, kind, m.detail), { documentation: show(m) })
    })
  }
  const owner = /([\p{L}_][\p{L}\p{N}_]*)\s*\.\s*[\p{L}\p{N}_]*$/u.exec(line)?.[1]
  const all = core.imports(text)
  if (owner) {
    const path = all.find((i) => i.modules.includes(owner))?.path
    const file = path && core.moduleFile(doc.uri.fsPath, path)
    if (file) {
      const module = (await vscode.workspace.openTextDocument(file)).getText()
      return core.declarations(module).filter((d) => !d.parent && /\bexport\b/.test(module.slice(module.lastIndexOf('\n', d.start) + 1, d.start))).map(of)
    }
    const members = core.declarations(text).filter((d) => d.parent && d.name !== 'new').map(of)
    return [...members, ...Object.entries(core.methods).map(([name, detail]) => item(name, name === 'message' ? K.Field : K.Method, detail))]
  }
  return [
    ...core.declarations(text).filter((d) => !d.parent && d.name !== 'main').map(of),
    ...all.flatMap((i) => [...[...i.names.keys()].map((n) => item(n, K.Reference, i.path)), ...i.modules.map((n) => item(n, K.Module, i.path))]),
    ...Object.entries(core.builtins).filter(([n]) => n !== 'fg').map(([n, detail]) => item(n, K.Function, detail)),
    ...core.keywords.map((n) => item(n, K.Keyword)),
    ...core.types.map((n) => item(n, K.TypeParameter)),
  ]
}

export function activate(context: vscode.ExtensionContext): void {
  output = vscode.window.createOutputChannel('Fôgu')
  const checker = new Checker()
  const mode = () => settings().get('check', 'type')
  const checkAll = () => vscode.workspace.textDocuments.forEach((d) => mode() !== 'off' && checker.schedule(d, 0))
  const inFiles: vscode.DocumentSelector = { language: LANGUAGE }
  context.subscriptions.push(
    output,
    checker,
    vscode.workspace.onDidOpenTextDocument((d) => mode() !== 'off' && checker.schedule(d, 0)),
    // saving a module may correct, or break, the open files that import it
    vscode.workspace.onDidSaveTextDocument((d) => d.languageId === LANGUAGE && checkAll()),
    vscode.workspace.onDidChangeTextDocument((e) => e.contentChanges.length && mode() === 'type' && checker.schedule(e.document, 300)),
    vscode.workspace.onDidCloseTextDocument((d) => checker.close(d)),
    vscode.workspace.onDidGrantWorkspaceTrust(() => void loadStandard().then(checkAll)),
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (!e.affectsConfiguration('fogu')) return
      warned = false
      if (mode() === 'off') vscode.workspace.textDocuments.forEach((d) => checker.close(d))
      void loadStandard().then(checkAll)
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
  void loadStandard().then(checkAll)
}
