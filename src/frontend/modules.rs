//! Modules (M5): reads the imported files, resolves names and joins everything in a single `Program`.
//!
//! Whole-program compilation. Each file is lexed with its own offset, so a `Span`
//! also identifies the file. If the entry uses `import`/`export`, the top-level symbols
//! of each module become `name$mK` (`extern`s stay as they are: they are C names).

use super::ast::*;
use super::{check, lexer, parser, stdlib};
use crate::diag::{Diagnostic, Span};
use crate::driver::canonicalize;
use crate::driver::embedded::{Archive, Place};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

type R<T> = Result<T, Diagnostic>;

fn fail<T>(message: impl Into<String>, span: Span) -> R<T> {
    Err(Diagnostic::new(message, span))
}

/// A file that was read: the `Span`s from `base` to `base + src.len()` belong to it.
pub struct Source {
    pub path: String,
    pub src: String,
    pub base: usize,
}

/// An error as an editor wants it: lines and columns start at 1, and a column counts UTF-16 units.
#[derive(Debug, PartialEq)]
pub struct Report {
    pub file: String,
    pub start: (usize, usize),
    pub end: (usize, usize),
    pub message: String,
    pub note: Option<String>,
}

/// A text in JSON.
pub fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c < ' ' => out += &format!("\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out + "\""
}

impl Report {
    pub fn json(&self) -> String {
        let text = quoted;
        format!(
            "{{\"file\":{},\"line\":{},\"column\":{},\"endLine\":{},\"endColumn\":{},\"message\":{},\"note\":{}}}",
            text(&self.file),
            self.start.0,
            self.start.1,
            self.end.0,
            self.end.1,
            text(&self.message),
            self.note.as_deref().map_or("null".to_string(), text)
        )
    }
}

/// The files that were read, to report each error in its own file.
#[derive(Default)]
pub struct Sources(Vec<Source>, RefCell<Archive>);

impl Sources {
    /// What `fogu:embedded` was asked for.
    pub fn embedded(&self) -> &RefCell<Archive> {
        &self.1
    }

    fn add(&mut self, path: String, src: String) -> usize {
        let base = self.0.last().map_or(0, |s| s.base + s.src.len() + 1);
        self.0.push(Source { path, src, base });
        self.0.len() - 1
    }

    /// The file of the error, and the error with positions in that file.
    fn localize(&self, d: &Diagnostic) -> (&Source, Diagnostic) {
        let s = self.0.iter().rev().find(|s| s.base <= d.span.start).unwrap_or(&self.0[0]);
        let mut local = d.clone();
        local.span = Span::new(d.span.start - s.base, d.span.end.saturating_sub(s.base));
        local.related = d.related.map(|r| Span::new(r.start.saturating_sub(s.base), r.end.saturating_sub(s.base)));
        local.message = demangle(&local.message);
        local.note = local.note.map(|n| demangle(&n));
        (s, local)
    }

    /// The names of the files, in the order in which they were read.
    pub fn paths(&self) -> Vec<&str> {
        self.0.iter().map(|s| &s.path[..]).collect()
    }

    /// Which of them has this place.
    pub fn file(&self, span: Span) -> usize {
        self.0.iter().rposition(|s| s.base <= span.start).unwrap_or(0)
    }

    /// The standard module that has this place, or nothing if it is one of the program or of a package.
    pub fn standard(&self, span: Span) -> Option<String> {
        let s = self.0.iter().rev().find(|s| s.base <= span.start)?;
        stdlib::find(&s.path).map(|m| m.name.to_string())
    }

    /// `file:line`.
    pub fn place(&self, span: Span) -> String {
        let i = self.0.iter().rposition(|s| s.base <= span.start).unwrap_or(0);
        let s = &self.0[i];
        let before = &s.src.as_bytes()[..(span.start - s.base).min(s.src.len())];
        format!("{}:{}", s.path, before.iter().filter(|b| **b == b'\n').count() + 1)
    }

    /// The same for who asks for many, with these names of the files: the lines of each file are counted once.
    pub fn places<'a>(&'a self, names: &'a [String]) -> impl Fn(Span) -> String + 'a {
        let ends = |s: &Source| s.src.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i).collect();
        let lines: Vec<Vec<usize>> = self.0.iter().map(ends).collect();
        move |span| {
            let i = self.0.iter().rposition(|s| s.base <= span.start).unwrap_or(0);
            let at = span.start - self.0[i].base.min(span.start);
            format!("{}:{}", names[i], lines[i].partition_point(|end| *end < at) + 1)
        }
    }

    /// The names of the files that go into the program, for the place of an error. They travel with the
    /// executable, so they do not have the folders of who compiled it, and are the same from any folder:
    /// from that of the project or, without one, of the first file. Of a file out of it, only its name.
    pub fn public_names(&self) -> Vec<String> {
        let real = |path: &str| std::fs::canonicalize(path).ok();
        let first = self.0.first().and_then(|s| real(&s.path));
        let folder = first.as_deref().and_then(|f| f.parent());
        let project = folder.and_then(|f| f.ancestors().find(|a| a.join(crate::driver::project::MANIFEST).is_file()));
        let base = project.or(folder);
        let name = |s: &Source| {
            // a module of the library, or a text that is not in a file
            let Some(file) = real(&s.path) else { return s.path.clone() };
            match base.and_then(|b| file.strip_prefix(b).ok()) {
                Some(inside) => inside.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("/"),
                None => file.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            }
        };
        self.0.iter().map(name).collect()
    }

    /// The types of the names in the first file, for editors: where each one is, and its type.
    pub fn types(&self, seen: &[(String, Span, String)], modules: &[String]) -> String {
        let own = &self.0[0];
        let mut lines = vec![0];
        lines.extend(own.src.match_indices('\n').map(|(i, _)| i + 1));
        // a function is checked for each use: the last one stays
        let found: std::collections::BTreeMap<usize, (&str, &str)> =
            seen.iter().filter(|s| s.1.start <= own.src.len()).map(|(name, span, ty)| (span.start, (name.as_str(), ty.as_str()))).collect();
        let names: Vec<String> = found
            .into_iter()
            .map(|(at, (name, ty))| {
                let line = lines.partition_point(|l| *l <= at);
                let before = own.src.get(lines[line - 1]..at).unwrap_or_default();
                format!("[{},{},{},{}]", quoted(&demangle(name)), line, before.encode_utf16().count() + 1, quoted(ty))
            })
            .collect();
        let modules: Vec<String> = modules.iter().map(|m| quoted(m)).collect();
        format!("{{\"types\":[{}],\"modules\":[{}]}}", names.join(","), modules.join(","))
    }

    pub fn render(&self, found: &[Diagnostic]) -> String {
        let one = |d| {
            let (s, local) = self.localize(d);
            local.render(&s.path, &s.src) + "\n"
        };
        let errors = if found.len() == 1 { "error" } else { "errors" };
        found.iter().map(one).collect::<String>() + &format!("aborting due to {} {errors}\n", found.len())
    }

    pub fn report(&self, d: &Diagnostic) -> Report {
        let (s, local) = self.localize(d);
        let position = |offset: usize| {
            let before = &s.src[..s.src.floor_char_boundary(offset)];
            let line = before.rfind('\n').map_or(0, |i| i + 1);
            (before.matches('\n').count() + 1, before[line..].encode_utf16().count() + 1)
        };
        let related = local.related.map(|r| position(r.start).0);
        let note = local.note.map(|n| related.map_or(n.clone(), |line| n.replace("{line}", &line.to_string())));
        Report { file: s.path.clone(), start: position(local.span.start), end: position(local.span.end), message: local.message, note }
    }
}

/// Strips the `$mK` suffixes from names, for messages and `typeof`.
pub fn demangle(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("$m") {
        let digits = rest[i + 2..].bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            out.push_str(&rest[..i + 2]);
            rest = &rest[i + 2..];
        } else {
            out.push_str(&rest[..i]);
            rest = &rest[i + 2 + digits..];
        }
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Interface,
    Fn,
    Struct,
    /// A `shared struct`.
    Shared,
    Const,
    Let,
    Extern,
}

#[derive(Debug, Clone, PartialEq)]
struct Symbol {
    target: String,
    kind: Kind,
}

/// What an imported name refers to.
#[derive(Debug, Clone, PartialEq)]
enum Binding {
    Symbol(Symbol),
    Namespace(usize),
}

struct Module {
    /// Its place in `Sources`.
    source: usize,
    program: Program,
    /// Where it is, without links.
    file: PathBuf,
    standard: bool,
    path: String,
    exports: HashMap<String, Binding>,
}

/// An installed package: `import` finds it by name.
#[derive(Clone)]
pub struct Package {
    /// Its folder; with `files`, a path without links.
    pub root: PathBuf,
    /// The file that `import ... from "name"` reads.
    pub entry: PathBuf,
    /// The files of a package that was verified against `fogu.lock`: its code is read from here and never from
    /// the folder, so that what is compiled is what was verified. `None`: a folder of the user, read as it is.
    pub files: Option<Arc<dyn Files>>,
}

/// The files of a package in memory, by their names from its folder, with `/`.
pub trait Files: Send + Sync {
    fn has(&self, name: &str) -> bool;
    fn read(&self, name: &str) -> Result<String, String>;
    /// Any file.
    fn bytes(&self, name: &str) -> Result<Arc<Vec<u8>>, String>;
    fn names(&self) -> Vec<String>;
    /// A file that is not `name` and looks like it: the same letters with other capitals, or with the accents
    /// written in the other way. Only for the message of a file that was not found.
    fn like(&self, name: &str) -> Option<String>;
}

/// The folder of a package in use.
struct Root {
    path: PathBuf,
    files: Option<Arc<dyn Files>>,
}

/// `file` without `.` and `..`, which the names of the files of a package never are. No link is followed: a
/// verified package has none.
fn plain(file: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in file.components() {
        match part {
            std::path::Component::CurDir => {}
            // above the root there is nothing: it stays outside of every folder
            std::path::Component::ParentDir if !out.pop() => out.push(".."),
            std::path::Component::ParentDir => {}
            part => out.push(part),
        }
    }
    out
}

/// The name of `file` in the package of `root`.
fn name_in(root: &Path, file: &Path) -> Option<String> {
    let parts: Option<Vec<&str>> = file.strip_prefix(root).ok()?.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

/// Where a file starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Start<'a> {
    /// A program.
    Main,
    /// Nowhere: it only has declarations.
    Library,
    /// This function takes the place of `main`.
    Test(&'a str),
    /// The same for all the tests, one after the other: to check a test file.
    Tests,
    /// The tests that the top level of a test file registers, `test("name", fn)`: after it, the
    /// function `RUN` of `fogu:test` runs them.
    Suite,
}

/// What runs the tests of `Start::Suite`, in `fogu:test`.
pub const RUN: &str = "runRegistered";

/// The functions that `fogu test` runs.
pub const TEST_PREFIX: &str = "test_";
pub const TEST_FILE: &str = ".test.fg";

/// Finds a package by its name.
pub type Locate<'a> = &'a dyn Fn(&str) -> Result<Package, String>;

struct Loader<'a> {
    locate: Locate<'a>,
    /// What `locate` answered: a package is looked for, and its files verified, once in a compilation.
    located: HashMap<String, Package>,
    /// The folders of the packages in use: the files of a package do not import anything outside it by path.
    roots: Vec<Root>,
    sources: &'a mut Sources,
    modules: Vec<Module>,
    /// Canonical path -> module; `None` while it is being loaded (cycle).
    seen: HashMap<PathBuf, Option<usize>>,
    /// For each module, the module of each `from "..."` in source order.
    targets: Vec<HashMap<String, usize>>,
    /// Some module uses the methods of `fogu:prelude`.
    methods: bool,
}

/// Reads the entry and everything it imports.
pub fn load(src: &str, file: &str, start: Start, locate: Locate, sources: &mut Sources) -> R<Program> {
    let canonical = canonicalize(Path::new(file)).unwrap_or_else(|_| PathBuf::from(file));
    // `fogu <package>/<file.fg>`: the program is a file of a package that was verified, and so is its text
    let stored = crate::driver::packages::snapshot_of(&canonical);
    let verified = match &stored {
        Some((root, files)) => {
            let text = name_in(root, &canonical).ok_or("its name is not text".to_string()).and_then(|name| files.read(&name));
            Some(text.map_err(|e| Diagnostic::new(format!("cannot read '{file}': {e}"), Span { start: 0, end: 0 }))?)
        }
        None => None,
    };
    let src = verified.as_deref().unwrap_or(src);
    let entry = sources.add(file.to_string(), src.to_string());
    let mut program = parse(sources, entry)?;
    if start != Start::Main {
        if let Some(f) = program.functions.iter().find(|f| f.name == "main") {
            return fail("a library has no 'main' function, and neither does a test file", f.span);
        }
    }
    // the editor asks for a library when it finds no `main`: with statements, the file is a program
    let start = if start == Start::Library && program.script.is_some() { Start::Main } else { start };
    if let (Some(at), Some(f)) = (program.script, program.functions.iter().find(|f| f.name == "main")) {
        return Err(Diagnostic::new("statements go inside a function: this file has a 'main', where the program starts", at)
            .with_note_at("'main' is at line {line}: move this into it", f.span));
    }
    let first: Vec<String> = match start {
        // without `main`, the statements of the file are the program
        Start::Main if program.script.is_some() => Vec::new(),
        Start::Main => vec!["main".into()],
        Start::Library => Vec::new(),
        Start::Test(name) => vec![name.into()],
        Start::Tests => program.functions.iter().map(|f| f.name.clone()).filter(|n| n.starts_with(TEST_PREFIX)).collect(),
        Start::Suite => Vec::new(),
    };
    let base = sources.0[entry].base;
    // also for the second time that the file is read, if it is (`constant_arms`)
    let begin = |program: &mut Program| -> R<()> {
        let mut tests = HashSet::new();
        for name in &first {
            // a repeated name is an error of the first one
            if !tests.insert(name.clone()) {
                continue;
            }
            let body = take_main(program, name, base)?;
            // last of all: the top-level variables come first
            program.main.push(body);
        }
        if let Start::Test(_) | Start::Suite = start {
            // the others are like other programs: they may use `?`, which only `main` can
            program.functions.retain(|f| !f.name.starts_with(TEST_PREFIX));
        }
        if start == Start::Suite {
            // a name that no program can write
            let (alias, span) = (format!("{RUN}$suite"), Span { start: base, end: base });
            program.imports.push(Import { path: stdlib::TEST.into(), span, default: None, namespace: None, names: vec![(RUN.into(), alias.clone(), span)] });
            program.main.push(Stmt { kind: StmtKind::Expr(Expr { kind: ExprKind::Call(alias, Vec::new()), span }), span });
        }
        Ok(())
    };
    begin(&mut program)?;
    let methods = uses_methods(src, sources.0[entry].base);
    if program.imports.is_empty() && program.exports.is_empty() && !methods {
        return Ok(program);
    }
    let roots = stored.into_iter().map(|(path, files)| Root { path, files: Some(files) }).collect();
    let mut loader = Loader { locate, located: HashMap::new(), roots, sources, modules: Vec::new(), seen: HashMap::new(), targets: Vec::new(), methods };
    loader.seen.insert(canonical.clone(), None);
    let main = loader.module(program, entry, &canonical)?;
    let mut prelude = None;
    if loader.methods {
        let module = stdlib::find(stdlib::PRELUDE).expect("it is in the list");
        let source = loader.sources.add(module.name.into(), module.source.into());
        let parsed = parse(loader.sources, source)?;
        prelude = Some(loader.module(parsed, source, Path::new(module.name))?);
    }
    link(loader.modules, loader.targets, &loader.roots, loader.sources, main, prelude, &begin)
}

/// Does the text have a call to a method of `fogu:prelude`?
fn uses_methods(src: &str, base: usize) -> bool {
    use lexer::{Part, Tok};
    fn any(tokens: &[lexer::Token]) -> bool {
        let template = |t: &lexer::Token| match &t.tok {
            Tok::Template(parts) => parts.iter().any(|p| matches!(p, Part::Code(inner) if any(inner))),
            _ => false,
        };
        // `l[1..3]` is a call to `slice`
        let mut open = Vec::new();
        let part = tokens.iter().any(|t| match t.tok {
            Tok::Punct(p @ ("[" | "(" | "{")) => {
                open.push(p);
                false
            }
            Tok::Punct("]" | ")" | "}") => {
                open.pop();
                false
            }
            Tok::Punct("..") => open.last() == Some(&"["),
            _ => false,
        });
        part || tokens.iter().any(template)
            || tokens.windows(2).any(|w| match &w[1].tok {
                Tok::Ident(name) => w[0].tok == Tok::Punct(".") && stdlib::METHODS.contains(&stdlib::method(name)),
                // `bytes(text, "hex")`, `parseInt(text)`
                Tok::Punct("(") => matches!(&w[0].tok, Tok::Ident(name) if matches!(name.as_str(), "bytes" | "parseInt" | "parseFloat")),
                _ => false,
            })
    }
    lexer::lex_at(src, base).is_ok_and(|tokens| any(&tokens))
}

/// The program starts in `fn main()`: its body becomes the last block of the entry file.
fn take_main(p: &mut Program, name: &str, base: usize) -> R<Stmt> {
    let Some(i) = p.functions.iter().position(|f| f.name == name) else {
        return Err(Diagnostic::new(format!("this program has no '{name}' function"), Span { start: base, end: base })
            .with_note("a program starts in 'fn main() { ... }'"));
    };
    let f = p.functions.remove(i);
    if let Some(again) = p.functions.iter().find(|f| f.name == name) {
        return fail(format!("'{name}' is already declared"), again.span);
    }
    if let Some(p) = f.params.first() {
        return fail(format!("'{name}' takes no parameters"), p.span);
    }
    if let Some((_, span)) = f.ret {
        return fail(format!("'{name}' returns no value"), span);
    }
    Ok(Stmt { kind: StmtKind::Block(f.body), span: f.span })
}

fn parse(sources: &Sources, i: usize) -> R<Program> {
    let s = &sources.0[i];
    let program = parser::parse(lexer::lex_at(&s.src, s.base)?)?;
    let standard = stdlib::find(&s.path).is_some();
    match program.externs.iter().find(|f| f.name.starts_with("fogu_") && !standard) {
        Some(f) => fail(format!("'{}' is already declared or reserved", f.name), f.span),
        None => match program.structs.iter().find(|s| s.shared.is_some() && !standard) {
            Some(s) => fail("'shared struct' is only for the standard library", s.span),
            None => Ok(program),
        },
    }
}

/// The text of a type, from its symbol: `Channel<int>`, of `fogu:sync`, is a `chan<int>`. A struct of a program may have the same name.
fn type_text(s: &Symbol) -> &str {
    if s.kind == Kind::Shared && s.target.starts_with(CHANNEL) { "chan" } else { &s.target }
}

/// `Channel`, of `fogu:sync`.
const CHANNEL: &str = "Channel$m";

impl Loader<'_> {
    /// Loads the dependencies first: the order of `modules` is the order in which top-level variables are initialized.
    fn module(&mut self, program: Program, source: usize, path: &Path) -> R<usize> {
        let wanted: Vec<(String, Span)> = program
            .imports
            .iter()
            .map(|i| (i.path.clone(), i.span))
            .chain(program.exports.iter().filter_map(|e| match e {
                Export::From { path, span, .. } => Some((path.clone(), *span)),
                Export::Local { .. } => None,
            }))
            .collect();
        let mut targets = HashMap::new();
        let mut ordered = wanted;
        ordered.sort_by_key(|w| w.1.start);
        for (spec, span) in ordered {
            if targets.contains_key(&spec) {
                continue;
            }
            let file = self.resolve(path, &spec, span)?;
            let index = match self.seen.get(&file) {
                Some(Some(i)) => *i,
                Some(None) => return fail(format!("cyclic import: '{spec}' is already being loaded"), span),
                None => {
                    let text = match stdlib::find(&spec) {
                        Some(module) => module.source.to_string(),
                        None => self.read(&file).map_err(|e| Diagnostic::new(format!("cannot read '{spec}': {e}"), span))?,
                    };
                    let shown = if is_path(&spec) { display_path(&self.sources.0[source].path, &spec) } else { file.display().to_string() };
                    let next = self.sources.add(shown, text);
                    let parsed = parse(self.sources, next)?;
                    if let Some(at) = parsed.script {
                        return Err(Diagnostic::new("statements go inside a function: the top level of an imported file only has declarations", at)
                            .with_note("only the file that is run may have statements outside functions"));
                    }
                    let s = &self.sources.0[next];
                    self.methods |= uses_methods(&s.src, s.base);
                    if let Some(f) = parsed.functions.iter().find(|f| f.name == "main") {
                        return fail("only the program has a 'main' function: an imported module only has declarations", f.span);
                    }
                    self.seen.insert(file.clone(), None);
                    self.module(parsed, next, &file)?
                }
            };
            targets.insert(spec, index);
        }
        let index = self.modules.len();
        let shown = self.sources.0[source].path.clone();
        let standard = stdlib::find(&shown).is_some();
        self.modules.push(Module { source, program, file: path.to_path_buf(), standard, path: shown, exports: HashMap::new() });
        self.targets.push(targets);
        self.seen.insert(path.to_path_buf(), Some(index));
        Ok(index)
    }

    /// The file of `from "spec"`: `./file`, or `package`, or `package/file`.
    fn resolve(&mut self, from: &Path, spec: &str, span: Span) -> R<PathBuf> {
        if let Some(module) = stdlib::find(spec) {
            return Ok(PathBuf::from(module.name));
        }
        if spec.starts_with("fogu:") {
            return fail(format!("the standard module '{spec}' is not available yet"), span);
        }
        let (file, package, entry_of) = if is_path(spec) {
            (from.parent().unwrap_or(Path::new(".")).join(spec), None, None)
        } else {
            let (name, inner) = crate::driver::project::split_package(spec);
            if !crate::driver::project::is_package_name(name) {
                return Err(Diagnostic::new(format!("'{spec}': a module path starts with './' or '../'"), span)
                    .with_note("without them it is the name of a package"));
            }
            let package = match self.located.get(name) {
                Some(package) => package.clone(),
                None => {
                    let package = (self.locate)(name).map_err(|e| Diagnostic::new(e, span))?;
                    self.located.insert(name.to_string(), package.clone());
                    package
                }
            };
            // the folder of verified files is already a path without links
            let root = if package.files.is_some() { Some(package.root.clone()) } else { canonicalize(&package.root).ok() };
            if let Some(root) = &root {
                if !self.roots.iter().any(|r| r.path == *root) {
                    self.roots.push(Root { path: root.clone(), files: package.files.clone() });
                }
            }
            // without a file after the name, it is the entry that `fogu.json` of the package says
            let entry_of = inner.is_none().then_some(name);
            (inner.map_or(package.entry, |inner| package.root.join(inner)), root.filter(|_| package.files.is_some()), entry_of)
        };
        let outside = || fail(format!("'{spec}' is outside the package"), span);
        let missing = || Diagnostic::new(format!("module '{spec}' not found"), span);
        // a file of a verified package asks for another one of the same package, or a name asks for the package
        let verified = match package {
            Some(root) => self.roots.iter().find(|r| r.path == root),
            None => self.root_of(from).filter(|r| r.files.is_some()),
        };
        if let Some(Root { path: root, files: Some(files) }) = verified {
            // nothing is asked to the disk: the names and the texts are those that were verified
            let file = plain(&file);
            let Some(name) = name_in(root, &file) else { return outside() };
            let name = if files.has(&name) || file.extension().is_some() { name } else { format!("{name}.fg") };
            if files.has(&name) {
                return Ok(root.join(name));
            }
            // the names of the files of a package are those of its checksum, in every system: one that only this
            // system would take for the same is not the file, and the message says which one there is
            let error = match entry_of {
                Some(package) => Diagnostic::new(format!("package '{package}': its fogu.json says that its entry is '{name}', and the package has no file with this name"), span),
                None => missing(),
            };
            return Err(match files.like(&name) {
                Some(other) => error.with_note(format!("the package has '{other}': the names of its files are compared exactly, with their capitals and accents")),
                None => error,
            });
        }
        let found = if file.is_file() || file.extension().is_some() { file } else { file.with_extension("fg") };
        let found = canonicalize(&found).map_err(|_| missing())?;
        let root = if is_path(spec) { self.root_of(from) } else { self.root_of(&found) };
        if root.is_some_and(|r| !found.starts_with(&r.path)) || (root.is_none() && !is_path(spec)) {
            return outside();
        }
        // the files of the store are only reached by the name of their package, which verifies them
        if is_path(spec) {
            let store = crate::driver::packages::store_folder;
            if let Some(folder) = store(&found).filter(|folder| store(from).as_ref() != Some(folder)) {
                return Err(Diagnostic::new(format!("'{spec}' is a file of the store of packages ({})", folder.display()), span)
                    .with_note("import the package by its name: its files are compared with fogu.lock"));
            }
        }
        Ok(found)
    }

    /// The folder of the package that has `path`.
    fn root_of(&self, path: &Path) -> Option<&Root> {
        self.roots.iter().filter(|r| path.starts_with(&r.path)).max_by_key(|r| r.path.as_os_str().len())
    }

    /// The text of a module: of a verified package, what was verified.
    fn read(&self, file: &Path) -> Result<String, String> {
        match self.root_of(file) {
            Some(Root { path, files: Some(files) }) => files.read(&name_in(path, file).ok_or("its name is not text")?),
            _ => std::fs::read_to_string(file).map_err(|e| e.to_string()),
        }
    }
}

/// `Atomic<int>`: the name and the type.
fn split_argument(name: &str) -> (&str, Option<&str>) {
    match name.strip_suffix('>').and_then(|n| n.split_once('<')) {
        Some((name, argument)) => (name, Some(argument)),
        None => (name, None),
    }
}

fn is_path(spec: &str) -> bool {
    spec.starts_with("./") || spec.starts_with("../")
}

/// Path shown in errors, relative to that of the importing file.
fn display_path(importer: &str, spec: &str) -> String {
    let dir = Path::new(importer).parent().unwrap_or(Path::new(""));
    let mut p = dir.join(spec.strip_prefix("./").unwrap_or(spec));
    if p.extension().is_none() {
        p.set_extension("fg");
    }
    p.display().to_string()
}

/// The symbols declared at the top level of a module.
fn declared(p: &Program, m: usize) -> R<HashMap<String, Symbol>> {
    let mut out: HashMap<String, Symbol> = HashMap::new();
    let mut add = |name: &str, kind: Kind, span: Span| -> R<()> {
        if check::is_builtin(name) || name == "bool" || name == "String" {
            return fail(format!("'{name}' is already declared"), span);
        }
        let target = if kind == Kind::Extern { name.to_string() } else { format!("{name}$m{m}") };
        if out.insert(name.to_string(), Symbol { target, kind }).is_some() {
            return fail(format!("'{name}' is already declared"), span);
        }
        Ok(())
    };
    for s in &p.structs {
        add(&s.name, if s.shared.is_some() { Kind::Shared } else { Kind::Struct }, s.span)?;
    }
    for s in &p.interfaces {
        add(&s.name, Kind::Interface, s.span)?;
    }
    for f in &p.functions {
        add(&f.name, Kind::Fn, f.span)?;
    }
    for f in &p.externs {
        add(&f.name, Kind::Extern, f.span)?;
    }
    for s in &p.main {
        match &s.kind {
            StmtKind::Let { name, mutable, .. } => add(name, if *mutable { Kind::Let } else { Kind::Const }, s.span)?,
            StmtKind::LetPair { value, error, mutable, .. } => {
                for name in [value, error].into_iter().filter(|n| *n != "_") {
                    add(name, if *mutable { Kind::Let } else { Kind::Const }, s.span)?;
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn link(mut modules: Vec<Module>, targets: Vec<HashMap<String, usize>>, folders: &[Root], sources: &Sources, entry: usize, prelude: Option<usize>, begin: &dyn Fn(&mut Program) -> R<()>) -> R<Program> {
    let mut all = Program {
        structs: Vec::new(),
        interfaces: Vec::new(),
        externs: Vec::new(),
        functions: Vec::new(),
        for_c: Vec::new(),
        main: Vec::new(),
        script: None,
        imports: Vec::new(),
        exports: Vec::new(),
        standard: sources.0.iter().filter(|s| stdlib::find(&s.path).is_some()).map(|s| Span::new(s.base, s.base + s.src.len())).collect(),
        prelude,
        modules: modules.iter().map(|m| m.path.clone()).collect(),
        list_braces: HashSet::new(),
        inner_names: HashSet::new(),
        constants: HashSet::new(),
        exported_vars: HashSet::new(),
        arms: HashSet::new(),
    };
    let mut externs: HashMap<String, String> = HashMap::new();
    let mut mains: Vec<Vec<Stmt>> = Vec::new();
    let (mut roots, mut inner) = (HashSet::new(), HashMap::<String, HashSet<String>>::new());
    // dependencies are always resolved before whoever imports them
    for m in 0..modules.len() {
        let own = declared(&modules[m].program, m)?;
        let mut imports: HashMap<String, Binding> = HashMap::new();
        for import in &modules[m].program.imports {
            let from = targets[m][&import.path];
            let exports = &modules[from].exports;
            let mut bind = |name: &str, b: Binding, span: Span| -> R<()> {
                if own.contains_key(name) || check::is_builtin(name) || imports.insert(name.to_string(), b).is_some() {
                    return fail(format!("'{name}' is already declared"), span);
                }
                Ok(())
            };
            if let Some((name, span)) = &import.default {
                // as in Fogu 0.8: the `export default`, or the whole module if there is none
                let b = match exports.get("default") {
                    Some(b) => b.clone(),
                    None => Binding::Namespace(from),
                };
                bind(name, b, *span)?;
            }
            if let Some((name, span)) = &import.namespace {
                bind(name, Binding::Namespace(from), *span)?;
            }
            for (name, alias, span) in &import.names {
                let Some(b) = exports.get(name) else {
                    return Err(missing(format!("'{name}' is not exported by '{}'", import.path), name, &modules, from, *span));
                };
                if matches!(b, Binding::Symbol(s) if s.kind == Kind::Let) {
                    return Err(Diagnostic::new(format!("'{name}' is a 'let' in '{}': it cannot be imported by name", import.path), *span)
                        .with_note(format!("import the module and read it as m.{name}")));
                }
                bind(alias, b.clone(), *span)?;
            }
        }
        if let Some(mut again) = constant_arms(&modules[m], &imports, sources)? {
            if m == entry {
                begin(&mut again)?;
            }
            modules[m].program = again;
        }
        modules[m].exports = exports_of(&modules, &targets, m, &own, &imports)?;
        all.exported_vars.extend(modules[m].exports.values().filter_map(|b| match b {
            Binding::Symbol(s) if matches!(s.kind, Kind::Const | Kind::Let) => Some(s.target.clone()),
            _ => None,
        }));
        let mut r = Resolver {
            own: &own,
            imports: &imports,
            modules: &modules,
            test: targets[m].get(stdlib::TEST).copied(),
            embedded: targets[m].get(stdlib::EMBEDDED).copied(),
            file: &modules[m].file,
            folders,
            sources,
            scopes: Vec::new(),
            uses: RefCell::default(),
            inner_names: RefCell::default(),
        };
        let mut p = modules[m].program.clone();
        let uses = r.program(&mut p)?;
        all.inner_names.extend(r.inner_names.take());
        if m != entry {
            all.constants.extend(p.main.iter().filter_map(|s| match &s.kind {
                StmtKind::Let { name, mutable: false, .. } => Some(name.clone()),
                _ => None,
            }));
        }
        // of the standard modules, only what is used goes into the program; the checker looks for the
        // functions of the prelude by itself
        if modules[m].standard && prelude != Some(m) {
            for (name, names) in uses {
                inner.entry(name).or_default().extend(names);
            }
        } else {
            roots.extend(uses.into_iter().flat_map(|(name, names)| names.into_iter().chain([name])));
        }
        for e in p.externs {
            // the same `extern` in two modules is the same C function
            let signature = format!(
                "{} {:?} {:?}",
                e.blocking,
                e.params.iter().map(|p| p.ty.as_ref().map(|t| &t.0)).collect::<Vec<_>>(),
                e.ret.as_ref().map(|t| &t.0)
            );
            match externs.get(&e.name) {
                Some(s) if *s == signature => {}
                Some(_) => return fail(format!("'{}' is declared twice with different signatures", e.name), e.span),
                None => {
                    externs.insert(e.name.clone(), signature);
                    all.externs.push(e);
                }
            }
        }
        all.structs.extend(p.structs);
        all.interfaces.extend(p.interfaces);
        all.functions.extend(p.functions);
        all.for_c.extend(p.for_c);
        mains.push(p.main);
    }
    splice(entry, &modules, &targets, &mut mains, &mut vec![false; modules.len()], &mut all.main);
    let standard: HashSet<String> = inner.keys().cloned().collect();
    let reached = reachable(roots, inner);
    let keep = |name: &str| reached.contains(name) || !standard.contains(name);
    all.structs.retain(|s| keep(&s.name));
    all.interfaces.retain(|s| keep(&s.name));
    all.functions.retain(|f| keep(&f.name));
    all.externs.retain(|f| keep(&f.name));
    all.main.retain(|s| {
        let names = variables(s);
        names.is_empty() || names.into_iter().any(keep)
    });
    Ok(all)
}

/// The top-level variables of a module exist before those of whoever imports it.
fn splice(m: usize, modules: &[Module], targets: &[HashMap<String, usize>], mains: &mut [Vec<Stmt>], done: &mut [bool], out: &mut Vec<Stmt>) {
    done[m] = true;
    let program = &modules[m].program;
    let mut requests: Vec<(usize, &String)> = program
        .imports
        .iter()
        .map(|i| (i.span.start, &i.path))
        .chain(program.exports.iter().filter_map(|e| match e {
            Export::From { path, span, .. } => Some((span.start, path)),
            Export::Local { .. } => None,
        }))
        .collect();
    requests.sort();
    for (_, path) in requests {
        let dependency = targets[m][path];
        if !done[dependency] {
            splice(dependency, modules, targets, mains, done, out);
        }
    }
    out.append(&mut mains[m]);
}

/// The module read again, if an arm of `match` has the name of a constant that it imports: the arm is for the value of
/// the constant, which only the module that exports it says that it is one.
fn constant_arms(m: &Module, imports: &HashMap<String, Binding>, sources: &Sources) -> R<Option<Program>> {
    let constant = |name: &&String| matches!(imports.get(*name), Some(Binding::Symbol(s)) if s.kind == Kind::Const);
    if !m.program.arms.iter().any(|n| constant(&n)) {
        return Ok(None);
    }
    let s = &sources.0[m.source];
    parser::parse_with(lexer::lex_at(&s.src, s.base)?, imports.keys().filter(constant).cloned().collect()).map(Some)
}

fn exports_of(
    modules: &[Module],
    targets: &[HashMap<String, usize>],
    m: usize,
    own: &HashMap<String, Symbol>,
    imports: &HashMap<String, Binding>,
) -> R<HashMap<String, Binding>> {
    let mut out: HashMap<String, Binding> = HashMap::new();
    let mut star = Vec::new();
    for e in &modules[m].program.exports {
        match e {
            Export::Local { name, exported, span } => {
                let symbol = match (own.get(name), imports.get(name)) {
                    (Some(s), _) => Binding::Symbol(s.clone()),
                    // a whole module too: then `m.name.x`
                    (None, Some(b)) => b.clone(),
                    (None, None) => return fail(format!("cannot export '{name}': it is not defined"), *span),
                };
                if out.insert(exported.clone(), symbol).is_some() {
                    return fail(format!("'{exported}' is exported twice"), *span);
                }
            }
            Export::From { path, names: Some(names), span } => {
                let from = &modules[targets[m][path]].exports;
                for (name, exported) in names {
                    let Some(s) = from.get(name) else {
                        return fail(format!("'{name}' is not exported by '{path}'"), *span);
                    };
                    if out.insert(exported.clone(), s.clone()).is_some() {
                        return fail(format!("'{exported}' is exported twice"), *span);
                    }
                }
            }
            Export::From { path, names: None, span } => star.push((path, *span)),
        }
    }
    // `export *`: never the `default`; what the module exports by name takes priority
    let explicit: HashSet<String> = out.keys().cloned().collect();
    for (path, span) in star {
        for (name, s) in &modules[targets[m][path]].exports {
            if name == "default" || explicit.contains(name) {
                continue;
            }
            if out.insert(name.clone(), s.clone()).is_some_and(|old| old != *s) {
                return fail(format!("'{name}' is exported by two 'export * from'"), span);
            }
        }
    }
    Ok(out)
}

/// The error of a name that a module does not export, with where it is if one of its modules has it.
fn missing(message: String, name: &str, modules: &[Module], m: usize, span: Span) -> Diagnostic {
    let inside = |b: &Binding| matches!(b, Binding::Namespace(inner) if modules[*inner].exports.contains_key(name));
    let mut places: Vec<_> = modules[m].exports.iter().filter(|(_, b)| inside(b)).map(|(ns, _)| format!("'{ns}.{name}'")).collect();
    places.sort();
    let error = Diagnostic::new(message, span);
    if places.is_empty() { error } else { error.with_note(format!("it has {}", places.join(" and "))) }
}

/// What each declaration refers to; the statements that declare nothing have no name.
type Uses = Vec<(String, HashSet<String>)>;

/// The top-level variables that a statement declares.
fn variables(s: &Stmt) -> Vec<&str> {
    match &s.kind {
        StmtKind::Let { name, .. } => vec![name],
        StmtKind::LetPair { value, error, .. } => vec![value, error],
        _ => Vec::new(),
    }
}

/// Everything that the program reaches from `roots`.
fn reachable(roots: HashSet<String>, uses: HashMap<String, HashSet<String>>) -> HashSet<String> {
    let mut pending: Vec<String> = roots.into_iter().collect();
    let mut found = HashSet::new();
    while let Some(name) = pending.pop() {
        if let Some(more) = uses.get(&name) {
            pending.extend(more.iter().filter(|n| !found.contains(*n)).cloned());
        }
        found.insert(name);
    }
    found
}

/// Rewrites the names of a module, respecting the local variables that shadow them.
struct Resolver<'a> {
    own: &'a HashMap<String, Symbol>,
    imports: &'a HashMap<String, Binding>,
    modules: &'a [Module],
    /// The module `fogu:test`, if this one imports it.
    test: Option<usize>,
    /// The module `fogu:embedded`, if this one imports it.
    embedded: Option<usize>,
    file: &'a Path,
    folders: &'a [Root],
    sources: &'a Sources,
    /// Empty at the top level of the module: there a `let` declares a symbol, not a local.
    scopes: Vec<HashSet<String>>,
    /// The symbols that the declaration being resolved refers to.
    uses: RefCell<HashSet<String>>,
    inner_names: RefCell<HashSet<String>>,
}

impl Resolver<'_> {
    fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().any(|s| s.contains(name))
    }

    fn declare(&mut self, name: &mut String) {
        match self.scopes.last_mut() {
            Some(s) => {
                s.insert(name.clone());
            }
            None => {
                if let Some(s) = self.own.get(name.as_str()) {
                    *name = s.target.clone();
                }
            }
        }
    }

    /// The symbol a bare name refers to; `None` if it is local, builtin or unknown.
    fn symbol(&self, name: &str) -> Option<Binding> {
        if self.is_local(name) {
            return None;
        }
        self.global(name)
    }

    /// The same, where there are no local names.
    fn global(&self, name: &str) -> Option<Binding> {
        let found = self.own.get(name).map(|s| Binding::Symbol(s.clone())).or_else(|| self.imports.get(name).cloned());
        if let Some(Binding::Symbol(s)) = &found {
            self.uses.borrow_mut().insert(s.target.clone());
        }
        found
    }

    fn name(&self, name: &mut String, span: Span) -> R<()> {
        match self.symbol(name) {
            Some(Binding::Symbol(s)) => *name = s.target,
            Some(Binding::Namespace(_)) => return fail(format!("'{name}' is a module: use '{name}.name'"), span),
            None => {}
        }
        Ok(())
    }

    /// `embedded.text("a.txt")`: the file is read now, and the function receives its number.
    fn embed(&self, name: &str, args: &mut Vec<Expr>, span: Span) -> R<()> {
        // `bytes` is a name of the language, and the module exports `content` with it
        let name = if name == "content" { "bytes" } else { name };
        const TAKES_A_PATH: [&str; 4] = ["text", "bytes", "folder", "asset"];
        let number = |n: usize| Expr { kind: ExprKind::Int(n as u64), span };
        let folder = self.file.parent().unwrap_or(Path::new("."));
        let mut archive = self.sources.embedded().borrow_mut();
        if name == "project" {
            if !args.is_empty() {
                return fail("'project' takes no arguments: \"embed\" in fogu.json says which files", span);
            }
            args.push(number(archive.project(folder).map_err(|e| Diagnostic::new(e, span))?));
            return Ok(());
        }
        if !TAKES_A_PATH.contains(&name) {
            return Ok(());
        }
        let [Expr { kind: ExprKind::Str(path), .. }] = &args[..] else {
            return Err(Diagnostic::new(format!("'{name}' takes one path, written between quotes: the compiler reads the file"), span)
                .with_note("for a path that the program works out, take the folder: embedded.folder(\"public\").readText(path)"));
        };
        let package = self.folders.iter().filter(|r| self.file.starts_with(&r.path)).max_by_key(|r| r.path.as_os_str().len());
        let project = crate::driver::project::root_of(folder).unwrap_or(folder.to_path_buf());
        let place = Place { folder, root: package.map_or(&project, |r| &r.path), files: package.and_then(|r| r.files.as_deref()) };
        let (path, mut last) = (path.clone(), None);
        let n = match name {
            "text" | "bytes" => archive.file(&place, &path, name == "text"),
            "folder" => archive.folder(&place, &path),
            _ => archive.asset(&place, &path).map(|(n, file)| {
                last = Some(Expr { kind: ExprKind::Str(file), span });
                n
            }),
        };
        *args = vec![number(n.map_err(|e| Diagnostic::new(e, span))?)];
        args.extend(last);
        Ok(())
    }

    /// The functions of `fogu:test` also receive the place of the call, which their messages show.
    fn add_place(&self, target: &str, args: &mut Vec<Expr>, span: Span) -> R<()> {
        if let Some(name) = self.embedded.and_then(|m| target.strip_suffix(&format!("$m{m}"))) {
            return self.embed(name, args, span);
        }
        let Some(name) = self.test.and_then(|m| target.strip_suffix(&format!("$m{m}"))) else { return Ok(()) };
        let Some(f) = self.modules[self.test.unwrap_or(0)].program.functions.iter().find(|f| f.name == name) else { return Ok(()) };
        // those whose last parameter is `at`: `test(name, fn)` has none
        if f.params.last().is_none_or(|p| p.name != "at") {
            return Ok(());
        }
        if args.len() + 1 != f.params.len() {
            return fail(format!("'{name}' takes {} argument(s), got {}", f.params.len() - 1, args.len()), span);
        }
        args.push(Expr { kind: ExprKind::Str(self.sources.place(span)), span });
        Ok(())
    }

    /// Is this `expect(x)` of `fogu:test`, or `expect(x).not`...?
    fn is_expectation(&self, e: &Expr) -> bool {
        let Some(m) = self.test else { return false };
        match &e.kind {
            ExprKind::Call(name, _) => matches!(self.symbol(name), Some(Binding::Symbol(s)) if s.target == format!("expect$m{m}")),
            ExprKind::MethodCall(object, method, _) => method == "expect" && self.module(object).is_some_and(|(n, _)| n == m),
            ExprKind::Field(inner, field) => field == "not" && self.is_expectation(inner),
            _ => false,
        }
    }

    /// `test.skip`, `describe.each`, `t.test.skip`...: the function of `fogu:test` that they are, `testSkip`.
    fn variant(&self, object: &Expr, method: &str) -> Option<String> {
        const VARIANTS: [(&str, &[&str]); 3] =
            [("test", &["skip", "only", "todo", "each", "skipIf", "if"]), ("it", &["skip", "only", "todo", "each", "skipIf", "if"]), ("describe", &["skip", "only", "each"])];
        let m = self.test?;
        let target = match &object.kind {
            ExprKind::Var(name) => match self.symbol(name) {
                Some(Binding::Symbol(s)) => s.target,
                _ => return None,
            },
            // through `import * as t from "fogu:test"`
            ExprKind::Field(module, name) if self.module(module).is_some_and(|(n, _)| n == m) => match self.modules[m].exports.get(name) {
                Some(Binding::Symbol(s)) => s.target.clone(),
                _ => return None,
            },
            _ => return None,
        };
        let (_, methods) = VARIANTS.iter().find(|(f, _)| target == format!("{f}$m{m}"))?;
        if !methods.contains(&method) {
            return None;
        }
        let group = if target.starts_with("describe$") { "describe" } else { "test" };
        let mut chars = method.chars();
        let function = format!("{group}{}{}", chars.next()?.to_ascii_uppercase(), chars.as_str());
        let target = format!("{function}$m{m}");
        self.uses.borrow_mut().insert(target.clone());
        Some(target)
    }

    /// The module that `object` is, as `io` or `io.fs`, and how it is written.
    fn module(&self, object: &Expr) -> Option<(usize, String)> {
        match &object.kind {
            ExprKind::Var(name) => match self.symbol(name) {
                Some(Binding::Namespace(m)) => Some((m, name.clone())),
                _ => None,
            },
            ExprKind::Field(outer, name) => {
                let (m, path) = self.module(outer)?;
                match self.modules[m].exports.get(name) {
                    Some(Binding::Namespace(inner)) => Some((*inner, format!("{path}.{name}"))),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `ns.name`, if `object` is a module.
    fn member(&self, object: &Expr, name: &str, span: Span) -> R<Option<Symbol>> {
        let Some((m, ns)) = self.module(object) else { return Ok(None) };
        match self.modules[m].exports.get(name) {
            Some(Binding::Symbol(s)) => {
                self.uses.borrow_mut().insert(s.target.clone());
                Ok(Some(s.clone()))
            }
            Some(Binding::Namespace(_)) => fail(format!("'{ns}.{name}' is a module: use '{ns}.{name}.name'"), span),
            None => Err(missing(format!("'{name}' is not exported by the module '{ns}'"), name, self.modules, m, span)),
        }
    }

    /// Replaces the struct names in a written type (`list<m.P>?`, `map<str,P>`...).
    fn ty(&self, t: &mut (String, Span)) -> R<()> {
        let (text, span) = (t.0.clone(), t.1);
        let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
        let mut out = String::new();
        let mut rest = text.as_str();
        while let Some(c) = rest.chars().next() {
            if !(c.is_alphabetic() || c == '_') {
                out.push(c);
                rest = &rest[c.len_utf8()..];
                continue;
            }
            let n = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
            let word = &rest[..n];
            rest = &rest[n..];
            if let Some((ns, name)) = word.rsplit_once('.') {
                let mut parts = ns.split('.').map(str::to_string);
                let first = Expr { kind: ExprKind::Var(parts.next().unwrap_or_default()), span };
                let object = parts.fold(first, |object, part| Expr { kind: ExprKind::Field(Box::new(object), part), span });
                match self.member(&object, name, span)? {
                    Some(s) if matches!(s.kind, Kind::Struct | Kind::Shared | Kind::Interface) => out.push_str(type_text(&s)),
                    Some(_) => return fail(format!("'{word}' is not a type"), span),
                    None => return fail(format!("'{ns}' is not an imported module"), span),
                }
            } else {
                match self.global(word) {
                    Some(Binding::Symbol(s)) if matches!(s.kind, Kind::Struct | Kind::Shared | Kind::Interface) => out.push_str(type_text(&s)),
                    _ => out.push_str(word),
                }
            }
        }
        t.0 = out;
        Ok(())
    }

    /// Also says what each declaration refers to: the name of the declaration, and those names.
    fn program(&mut self, p: &mut Program) -> R<Uses> {
        let mut all = Uses::new();
        for s in p.structs.iter_mut().chain(&mut p.interfaces) {
            s.name = self.own[&s.name].target.clone();
            for e in &mut s.embeds {
                self.ty(e)?;
            }
            for f in &mut s.fields {
                if let Some(t) = &mut f.ty {
                    self.ty(t)?;
                }
                if let Some(d) = &mut f.default {
                    self.expr(d)?;
                }
            }
            for f in s.ctor.iter_mut().chain(&mut s.methods) {
                self.function(f, true)?;
            }
            all.push((s.name.clone(), self.uses.take()));
        }
        for f in &mut p.functions {
            f.name = self.own[&f.name].target.clone();
            self.function(f, false)?;
            all.push((f.name.clone(), self.uses.take()));
        }
        for (f, ..) in &mut p.for_c {
            *f = self.own[f.as_str()].target.clone();
        }
        for f in &mut p.externs {
            for param in &mut f.params {
                if let Some(t) = &mut param.ty {
                    self.ty(t)?;
                }
            }
            if let Some(t) = &mut f.ret {
                self.ty(t)?;
            }
            all.push((f.name.clone(), self.uses.take()));
        }
        for s in &mut p.main {
            self.stmt(s)?;
            let uses = self.uses.take();
            let names = variables(s);
            if names.is_empty() {
                all.push((String::new(), uses.clone()));
            }
            all.extend(names.into_iter().map(|n| (n.to_string(), uses.clone())));
        }
        Ok(all)
    }

    fn function(&mut self, f: &mut Function, method: bool) -> R<()> {
        let mut locals = HashSet::new();
        if method {
            locals.insert("self".to_string());
        }
        for p in &mut f.params {
            if let Some(t) = &mut p.ty {
                self.ty(t)?;
            }
        }
        if let Some(t) = &mut f.ret {
            self.ty(t)?;
        }
        self.scopes.push(locals);
        // the value of a parameter sees those before it
        for p in &mut f.params {
            if let Some(e) = &mut p.default {
                self.expr(e)?;
            }
            self.declare(&mut p.name);
        }
        self.inner_functions(&mut f.body);
        for s in &mut f.body {
            self.stmt(s)?;
        }
        self.scopes.pop();
        Ok(())
    }

    /// The functions of a block can be called in all of it, also before where they are.
    fn inner_functions(&mut self, stmts: &mut [Stmt]) {
        for s in stmts {
            if let StmtKind::Fn(f) = &mut s.kind {
                self.declare(&mut f.name);
            }
        }
    }

    /// A block: a new scope, with the variables that it introduces itself.
    fn block(&mut self, stmts: &mut [Stmt], bound: &[&str]) -> R<()> {
        self.scopes.push(bound.iter().map(|s| s.to_string()).collect());
        self.inner_functions(stmts);
        for s in stmts {
            self.stmt(s)?;
        }
        self.scopes.pop();
        Ok(())
    }

    fn assignable(&self, name: &mut String, span: Span) -> R<()> {
        if !self.is_local(name) && !self.own.contains_key(name.as_str()) && self.imports.contains_key(name.as_str()) {
            return fail(format!("cannot assign to '{name}': it is imported"), span);
        }
        self.name(name, span)
    }

    fn stmt(&mut self, s: &mut Stmt) -> R<()> {
        let span = s.span;
        match &mut s.kind {
            StmtKind::Fn(f) => {
                self.function(f, false)?;
                check::names_of(f, &HashSet::new(), &mut self.inner_names.borrow_mut());
            }
            StmtKind::Let { name, ty, init, .. } => {
                self.expr(init)?;
                if let Some(t) = ty {
                    self.ty(t)?;
                }
                self.declare(name);
            }
            StmtKind::LetPair { value, error, init, .. } => {
                self.expr(init)?;
                self.declare(value);
                self.declare(error);
            }
            StmtKind::Assign { name, value, .. } => {
                self.expr(value)?;
                self.assignable(name, span)?;
            }
            StmtKind::AssignField { object, field, value, .. } => {
                if self.member(object, field, span)?.is_some() {
                    return fail(format!("cannot assign to '{field}': it is imported"), span);
                }
                self.expr(object)?;
                self.expr(value)?;
            }
            StmtKind::AssignIndex { object, index, value, .. } => {
                self.expr(object)?;
                self.expr(index)?;
                self.expr(value)?;
            }
            StmtKind::AssignThrough { target, value, .. } => {
                self.expr(target)?;
                self.expr(value)?;
            }
            StmtKind::Expr(e) | StmtKind::Spawn(e) | StmtKind::Give(e) => self.expr(e)?,
            StmtKind::If { cond, then, els } => {
                self.expr(cond)?;
                self.block(then, &[])?;
                self.block(els, &[])?;
            }
            StmtKind::While { cond, body } => {
                self.expr(cond)?;
                self.block(body, &[])?;
            }
            StmtKind::Loop { body } | StmtKind::Block(body) | StmtKind::Unsafe(body) | StmtKind::Defer { body, .. } => self.block(body, &[])?,
            StmtKind::For { var, start, end, body } => {
                self.expr(start)?;
                self.expr(end)?;
                self.block(body, &[var])?;
            }
            StmtKind::ForIn { index, var, list, body } => {
                self.expr(list)?;
                let mut bound = vec![var.as_str()];
                bound.extend(index.as_deref());
                self.block(body, &bound)?;
            }
            StmtKind::Break | StmtKind::Continue => {}
            StmtKind::Return(e) => {
                if let Some(e) = e {
                    self.expr(e)?;
                }
            }
            StmtKind::ReturnPair(a, b) => {
                self.expr(a)?;
                self.expr(b)?;
            }
            StmtKind::Send { channel, value } => {
                self.expr(channel)?;
                self.expr(value)?;
            }
            StmtKind::Select { cases, default } => {
                for c in cases {
                    let mut bound = Vec::new();
                    match &mut c.op {
                        SelectOp::Receive { var, error, channel } => {
                            self.expr(channel)?;
                            bound.extend(var.iter().chain(error.iter()).cloned());
                        }
                        SelectOp::Send { channel, value } => {
                            self.expr(channel)?;
                            self.expr(value)?;
                        }
                        SelectOp::Timeout(d) => self.expr(d)?,
                    }
                    let bound: Vec<&str> = bound.iter().map(String::as_str).collect();
                    self.block(&mut c.body, &bound)?;
                }
                if let Some(body) = default {
                    self.block(body, &[])?;
                }
            }
        }
        Ok(())
    }

    /// `Name<argument>(args)`, of a `shared struct`.
    fn shared(&mut self, target: &str, argument: Option<&str>, mut args: Vec<Expr>, span: Span) -> R<ExprKind> {
        let mut argument = argument.map(|t| (t.to_string(), span));
        if let Some(t) = &mut argument {
            self.ty(t)?;
        }
        for a in &mut args {
            self.expr(a)?;
        }
        if target.starts_with(CHANNEL) {
            if args.len() > 1 {
                return fail("'Channel' takes at most the buffer size", span);
            }
            return Ok(ExprKind::MakeChan(argument, args.pop().map(Box::new)));
        }
        Ok(ExprKind::New(argument.map_or(target.to_string(), |t| format!("{target}<{}>", t.0)), args))
    }

    fn expr(&mut self, e: &mut Expr) -> R<()> {
        let span = e.span;
        // `expect(x).not.not`: as in 0.8, two `not` cancel out
        if let ExprKind::Field(object, field) = &e.kind {
            if let ExprKind::Field(inner, inner_field) = &object.kind {
                if field == "not" && inner_field == "not" && self.is_expectation(inner) {
                    let ExprKind::Field(mut object, _) = std::mem::replace(&mut e.kind, ExprKind::Nil) else { unreachable!() };
                    let ExprKind::Field(inner, _) = std::mem::replace(&mut object.kind, ExprKind::Nil) else { unreachable!() };
                    *e = *inner;
                    return self.expr(e);
                }
            }
        }
        // `ns.x` and `ns.f(...)` now refer to the symbol of the other module
        match &mut e.kind {
            ExprKind::Field(object, field) => {
                if let Some(s) = self.member(object, field, span)? {
                    match s.kind {
                        Kind::Const | Kind::Let => e.kind = ExprKind::Var(s.target),
                        Kind::Interface => return fail(format!("'{field}' is an interface, which is only for types"), span),
                        Kind::Struct => return fail(format!("'{field}' is a struct: create it with 'new'"), span),
                        Kind::Shared => return fail(format!("'{field}' is a type: {field}() creates one"), span),
                        Kind::Fn | Kind::Extern => return fail(format!("'{field}' is a function: call it"), span),
                    }
                    return Ok(());
                }
            }
            ExprKind::MethodCall(object, method, args) => {
                if let Some(target) = self.variant(object, method) {
                    let mut args = std::mem::take(args);
                    for a in &mut args {
                        self.expr(a)?;
                    }
                    e.kind = ExprKind::Call(target, args);
                    return Ok(());
                }
                let (method, argument) = split_argument(method);
                if let Some(s) = self.member(object, method, span)? {
                    if s.kind == Kind::Shared {
                        let args = std::mem::take(args);
                        e.kind = self.shared(&s.target, argument, args, span)?;
                        return Ok(());
                    }
                    if !matches!(s.kind, Kind::Fn | Kind::Extern) {
                        return fail(format!("'{method}' is not a function"), span);
                    }
                    let mut args = std::mem::take(args);
                    for a in &mut args {
                        self.expr(a)?;
                    }
                    self.add_place(&s.target, &mut args, span)?;
                    e.kind = ExprKind::Call(s.target, args);
                    return Ok(());
                }
            }
            _ => {}
        }
        match &mut e.kind {
            ExprKind::Lambda(f) => {
                // it sees the variables around it
                self.function(f, false)?;
                check::names_of(f, &HashSet::new(), &mut self.inner_names.borrow_mut());
            }
            ExprKind::Var(name) => self.name(name, span)?,
            ExprKind::Call(name, args) => {
                let (bare, argument) = split_argument(name);
                if let Some(Binding::Symbol(s)) = self.symbol(bare).filter(|b| matches!(b, Binding::Symbol(s) if s.kind == Kind::Shared)) {
                    let args = std::mem::take(args);
                    e.kind = self.shared(&s.target, argument, args, span)?;
                    return Ok(());
                }
                self.name(name, span)?;
                for a in args.iter_mut() {
                    self.expr(a)?;
                }
                self.add_place(name, args, span)?;
            }
            ExprKind::New(name, args) => {
                let mut t = (std::mem::take(name), span);
                self.ty(&mut t)?;
                *name = t.0;
                for a in args {
                    self.expr(a)?;
                }
            }
            ExprKind::MakeChan(element, size) => {
                if let Some(t) = element {
                    self.ty(t)?;
                }
                if let Some(n) = size {
                    self.expr(n)?;
                }
            }
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bool(_) | ExprKind::Nil | ExprKind::Duration(_) => {}
            ExprKind::Template(parts) | ExprKind::List(parts) => {
                for p in parts {
                    self.expr(p)?;
                }
            }
            ExprKind::Neg(a) | ExprKind::Not(a) | ExprKind::Flip(a) | ExprKind::Look(a) | ExprKind::Ref(_, a) | ExprKind::Deref(a) | ExprKind::Field(a, _) | ExprKind::Try(a) | ExprKind::Recv(a) | ExprKind::Fg(a) | ExprKind::Work(a) => {
                self.expr(a)?
            }
            ExprKind::Block(body) => self.block(body, &[])?,
            ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => {
                self.expr(a)?;
                self.expr(b)?;
            }
            ExprKind::Ternary(a, b, c) => {
                self.expr(a)?;
                self.expr(b)?;
                self.expr(c)?;
            }
            ExprKind::MethodCall(object, _, args) | ExprKind::CallValue(object, args) => {
                self.expr(object)?;
                for a in args {
                    self.expr(a)?;
                }
            }
            ExprKind::Map(entries) => {
                for (k, v) in entries {
                    self.expr(k)?;
                    self.expr(v)?;
                }
            }
            ExprKind::Is(a, t) => {
                self.expr(a)?;
                self.ty(t)?;
            }
        }
        Ok(())
    }
}
