//! Implicit declaration by assignment (docs/SPECIFICATION.md, "Implicit declaration").
//!
//! With `"compiler": { "implicit_variables": true }` in `fogu.json`, `x = v` and `x: T = v` in the body of a function
//! declare `x` when no variable `x` is visible: the statement becomes `let x = v` (or `let x: T = v`), so the program
//! is the same as the one written with `let`, and the checker sees nothing new. A visible `x` is assigned as before,
//! except a top-level variable from a function other than `main`, which is an error (see `assign`).
//!
//! It runs on each file after the parser, before the names of the modules are resolved: what is visible is what the
//! text says, the scopes of the function and the top-level variables of the file.

use super::ast::*;
use crate::diag::{Diagnostic, Span};
use std::collections::{HashMap, HashSet};

type R<T> = Result<T, Diagnostic>;

/// The options of the project of a file.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    /// A warning for each variable declared by an assignment, and "did you mean" for those close to another name.
    pub warn: bool,
    /// The project says whether they are on.
    pub configured: bool,
}

impl Settings {
    pub fn of(options: crate::driver::project::Compiler) -> Settings {
        let enabled = options.implicit_variables.unwrap_or(false);
        Settings { enabled, warn: enabled && options.warn_implicit_variables.unwrap_or(true), configured: options.implicit_variables.is_some() }
    }
}

/// A local variable while it is visible.
struct Local {
    name: String,
    /// How many scopes were open when it was declared: the innermost has the most.
    depth: usize,
    /// For one declared by an assignment, its index in `Pass::implicit`.
    implicit: Option<usize>,
}

/// A variable declared by an assignment.
struct Implicit {
    name: String,
    at: Span,
    read: bool,
    /// The visible variable that it may be a mistake for, when it was declared.
    similar: Option<String>,
}

#[derive(Default)]
struct Scope {
    /// The locals declared here, as indices in `Pass::locals`.
    locals: Vec<usize>,
}

struct Pass {
    settings: Settings,
    /// Names that are not variables and are never declared by an assignment: functions, structs, imports.
    taken: HashSet<String>,
    /// The top-level variables of the file, and whether each one is mutable (`let`, not `const`).
    globals: HashMap<String, bool>,
    /// The same names by length in characters, for `similar`.
    globals_by_len: HashMap<usize, Vec<String>>,
    scopes: Vec<Scope>,
    /// Every local declared in this file, in order; `visible` has those that are visible now.
    locals: Vec<Local>,
    /// Each visible name, with its locals, the innermost last.
    visible: HashMap<String, Vec<usize>>,
    /// The visible local names by length in characters, for `similar`: it only compares names of close lengths.
    by_len: HashMap<usize, HashSet<String>>,
    implicit: Vec<Implicit>,
    /// The variables declared by assignments in the blocks that ended, in this function, and whether that block was
    /// in a function without a name that ended.
    expired: Vec<(String, Span, bool)>,
    /// In the body of `main` (and its blocks), not in a function without a name inside it.
    in_main: bool,
    notes: HashMap<Span, (String, Option<Span>)>,
    warnings: Vec<Diagnostic>,
}

/// Turns the declarations by assignment of a file into `let`s, with their warnings and notes.
pub fn apply(program: &mut Program, settings: Settings) -> R<()> {
    let mut taken: HashSet<String> = HashSet::new();
    taken.extend(program.functions.iter().map(|f| f.name.clone()));
    taken.extend(program.structs.iter().map(|s| s.name.clone()));
    taken.extend(program.externs.iter().map(|f| f.name.clone()));
    for i in &program.imports {
        taken.extend(i.default.iter().chain(&i.namespace).map(|(n, _)| n.clone()));
        taken.extend(i.names.iter().map(|(_, alias, _)| alias.clone()));
    }
    let mut globals = HashMap::new();
    for s in &program.main {
        match &s.kind {
            StmtKind::Let { name, mutable, .. } => {
                globals.insert(name.clone(), *mutable);
            }
            StmtKind::LetPair { value, error, mutable, .. } => {
                for n in [value, error].into_iter().filter(|n| *n != "_") {
                    globals.insert(n.clone(), *mutable);
                }
            }
            _ => {}
        }
    }
    let mut globals_by_len: HashMap<usize, Vec<String>> = HashMap::new();
    for name in globals.keys() {
        globals_by_len.entry(name.chars().count()).or_default().push(name.clone());
    }
    let mut pass = Pass {
        settings,
        taken,
        globals,
        globals_by_len,
        scopes: Vec::new(),
        locals: Vec::new(),
        visible: HashMap::new(),
        by_len: HashMap::new(),
        implicit: Vec::new(),
        expired: Vec::new(),
        in_main: false,
        notes: HashMap::new(),
        warnings: Vec::new(),
    };
    for s in &mut program.main {
        // only declarations: their values may have functions
        pass.stmt(s)?;
    }
    for f in &mut program.functions {
        pass.in_main = f.name == "main";
        pass.function(f, &[])?;
        pass.in_main = false;
    }
    for st in &mut program.structs {
        for field in &mut st.fields {
            if let Some(d) = &mut field.default {
                pass.expr(d)?;
            }
        }
        for f in st.ctor.iter_mut().chain(st.methods.iter_mut()) {
            pass.function(f, &["self"])?;
        }
    }
    program.notes.extend(pass.notes);
    program.warnings.append(&mut pass.warnings);
    Ok(())
}

/// The edit distance between two names, in characters, where swapping two neighbours is one edit (optimal string
/// alignment): `totla` is 1 from `total`.
#[cfg(test)]
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    within(&a, &b, usize::MAX - 1, &mut Rows::default())
}

/// The three rows of `within`, kept between calls so that comparing names allocates nothing.
#[derive(Default)]
struct Rows([Vec<usize>; 3]);

/// The distance of `distance`, or `limit + 1` as soon as it is known to be more than `limit`.
fn within<T: PartialEq>(a: &[T], b: &[T], limit: usize, rows: &mut Rows) -> usize {
    let [before, previous, row] = &mut rows.0;
    for r in [&mut *before, &mut *previous, &mut *row] {
        r.clear();
        r.resize(b.len() + 1, 0);
    }
    for (j, cell) in previous.iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        row[0] = i;
        let mut least = row[0];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut d = (previous[j] + 1).min(row[j - 1] + 1).min(previous[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(before[j - 2] + 1);
            }
            row[j] = d;
            least = least.min(d);
        }
        if least > limit {
            // every later row is at least as far
            return limit + 1;
        }
        std::mem::swap(before, previous);
        std::mem::swap(previous, row);
    }
    previous[b.len()]
}

/// Names that are often both in the same code, and never a mistake for each other: they differ only by a final `s`
/// (`line`, `lines`) or only in the digits at the end (`row1`, `row2`, `row`).
fn ordinary_pair(a: &str, b: &str) -> bool {
    let digits = |s: &str| s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (stem_a, stem_b) = (&a[..digits(a)], &b[..digits(b)]);
    a.strip_suffix('s') == Some(b) || b.strip_suffix('s') == Some(a) || (!stem_a.is_empty() && stem_a == stem_b)
}

/// How far two names of these lengths may be to be close: 1 for names of 3 to 5 characters, 2 from 6; none for
/// shorter ones, where everything is close.
fn limit(a: usize, b: usize) -> usize {
    (a.max(b) / 3).min(2)
}

impl Pass {
    /// A local variable `name` is visible.
    fn local(&self, name: &str) -> bool {
        self.visible.get(name).is_some_and(|l| !l.is_empty())
    }

    fn visible(&self, name: &str) -> bool {
        self.local(name) || self.globals.contains_key(name)
    }

    /// Visible, or a name that is not that of a variable: an assignment to it is never a declaration.
    fn known(&self, name: &str) -> bool {
        name == "_" || self.visible(name) || self.taken.contains(name) || super::check::is_builtin(name)
    }

    fn declare(&mut self, name: &str, implicit: Option<usize>) {
        if self.scopes.is_empty() {
            // a top-level variable: `globals` has it
            return;
        }
        let index = self.locals.len();
        self.locals.push(Local { name: name.to_string(), depth: self.scopes.len(), implicit });
        let stack = self.visible.entry(name.to_string()).or_default();
        if stack.is_empty() {
            self.by_len.entry(name.chars().count()).or_default().insert(name.to_string());
        }
        stack.push(index);
        self.scopes.last_mut().expect("not empty").locals.push(index);
    }

    /// A read of the variable `name`: the one declared by an assignment, if it is that one, is used.
    fn read(&mut self, name: &str) {
        if let Some(&index) = self.visible.get(name).and_then(|l| l.last()) {
            if let Some(i) = self.locals[index].implicit {
                self.implicit[i].read = true;
            }
        }
    }

    /// The visible variable that `name` may be a mistake for: the closest one, then the innermost, then the first in
    /// alphabetical order. Only names whose length is within the limit are compared.
    fn similar(&self, name: &str) -> Option<String> {
        let len = name.chars().count();
        let ascii = name.is_ascii();
        let chars: Vec<char> = if ascii { Vec::new() } else { name.chars().collect() };
        let mut rows = Rows::default();
        let mut other_chars: Vec<char> = Vec::new();
        let mut far = |n: &str, cap: usize| -> usize {
            if ascii && n.is_ascii() {
                return within(name.as_bytes(), n.as_bytes(), cap, &mut rows);
            }
            other_chars.clear();
            other_chars.extend(n.chars());
            let mine: Vec<char> = if ascii { name.chars().collect() } else { chars.clone() };
            within(&mine, &other_chars, cap, &mut rows)
        };
        // (distance, how far out, name): the smallest wins; a top-level variable is the farthest out
        let mut best: Option<(usize, usize, String)> = None;
        for other in len.saturating_sub(2)..=len + 2 {
            let cap = limit(len, other);
            if len.abs_diff(other) > cap || cap == 0 {
                continue;
            }
            let locals = self.by_len.get(&other).into_iter().flatten().map(|n| (n, true));
            let globals = self.globals_by_len.get(&other).into_iter().flatten().map(|n| (n, false));
            for (n, local) in locals.chain(globals) {
                if (!local && self.local(n)) || ordinary_pair(name, n) {
                    continue;
                }
                let d = far(n, best.as_ref().map_or(cap, |b| b.0.min(cap)));
                if d == 0 || d > cap {
                    continue;
                }
                let depth = if local { self.visible[n].last().map_or(0, |&i| self.locals[i].depth) } else { 0 };
                let key = (d, usize::MAX - depth, n.clone());
                if best.as_ref().is_none_or(|b| key < *b) {
                    best = Some(key);
                }
            }
        }
        best.map(|(_, _, n)| n.to_string())
    }

    /// A use of a name that no variable has: if a block declared it by an assignment, the note says so.
    fn missing(&mut self, name: &str, span: Span) {
        if self.known(name) {
            return;
        }
        if let Some((_, at, closure)) = self.expired.iter().rev().find(|(n, ..)| n == name) {
            let note = if *closure {
                // declaring it before would not help: the function keeps a copy of what is around it
                format!(
                    "'{name}' was declared at line {{line}}, inside a function without a name: it is a local of that function, which cannot change the variables around it; return its value from the function"
                )
            } else {
                format!("'{name}' was declared inside a block at line {{line}}; declare it before the block")
            };
            self.notes.insert(span, (note, Some(*at)));
        }
    }

    fn function(&mut self, f: &mut Function, extra: &[&str]) -> R<()> {
        let outer = std::mem::take(&mut self.expired);
        let mut names: Vec<String> = extra.iter().map(|n| n.to_string()).collect();
        names.extend(f.params.iter().map(|p| p.name.clone()));
        self.block(&mut f.body, names)?;
        self.expired = outer;
        Ok(())
    }

    /// A function without a name: it also sees the variables around it.
    fn lambda(&mut self, f: &mut Function) -> R<()> {
        let in_main = std::mem::replace(&mut self.in_main, false);
        let first = self.expired.len();
        let result = self.block(&mut f.body, f.params.iter().map(|p| p.name.clone()).collect());
        self.in_main = in_main;
        for e in &mut self.expired[first..] {
            e.2 = true;
        }
        result
    }

    fn block(&mut self, stmts: &mut [Stmt], bound: Vec<String>) -> R<()> {
        self.scopes.push(Scope::default());
        for name in bound {
            self.declare(&name, None);
        }
        let mut result = Ok(());
        for s in stmts {
            result = self.stmt(s);
            if result.is_err() {
                break;
            }
        }
        let scope = self.scopes.pop().expect("pushed above");
        for &index in scope.locals.iter().rev() {
            let local = &self.locals[index];
            let stack = self.visible.get_mut(&local.name).expect("declared");
            stack.pop();
            if stack.is_empty() {
                let len = local.name.chars().count();
                self.by_len.get_mut(&len).expect("declared").remove(&local.name);
            }
            if let Some(i) = local.implicit {
                self.ended(i);
            }
        }
        result
    }

    /// A variable declared by an assignment is no longer visible: if it was never read, it is probably a mistake.
    fn ended(&mut self, i: usize) {
        let Implicit { name, at, read, similar } = &self.implicit[i];
        let (name, at, read, similar) = (name.clone(), *at, *read, similar.clone());
        self.expired.push((name.clone(), at, false));
        let note = format!("assigning to a name that does not exist declares it; write `let {name} = ...` to declare it on purpose");
        // always, even with the warnings off: a variable that nobody reads is a mistake or is not needed
        let warning = if !read && !name.starts_with('_') {
            let message = match &similar {
                Some(other) => format!("'{name}' is assigned but never read: did you mean '{other}'?"),
                None => format!("'{name}' is assigned but never read"),
            };
            Some(Diagnostic::new(message, at).with_note(note))
        } else if !self.settings.warn {
            None
        } else {
            let message = match &similar {
                Some(other) => format!("'{name}' is a new variable: did you mean '{other}'?"),
                None => format!("'{name}' is a new variable"),
            };
            Some(Diagnostic::new(message, at).with_note(note))
        };
        self.warnings.extend(warning);
    }

    fn assign(&mut self, s: &mut Stmt) -> R<()> {
        let StmtKind::Assign { name, op, ty, value } = &mut s.kind else { unreachable!() };
        self.expr(value)?;
        let at = Span::new(s.span.start, s.span.start + name.len());
        if let (Some((t, _)), false) = (ty.as_ref(), self.settings.enabled) {
            // `x: T = v` only exists with the option; without it, say how to write what it means
            let mut error = Diagnostic::new(format!("to declare '{name}' with a type write `let {name}: {t} = ...`"), at);
            if self.visible(name) {
                error = error.with_note(format!("'{name}' already exists: to assign to it write `{name} = ...`"));
            } else if !self.settings.configured {
                error = error.with_note("`x: T = v` declares a variable only with \"implicit_variables\": true in the \"compiler\" object of fogu.json");
            }
            return Err(error);
        }
        if op.is_some() {
            // `x += v` reads `x`
            self.missing(&name.clone(), s.span);
            return Ok(());
        }
        if self.settings.enabled && !self.scopes.is_empty() && !self.in_main && !self.local(name) && self.globals.get(name.as_str()) == Some(&true) {
            // a top-level variable added later would take the place of a local that the function declares this way
            return Err(Diagnostic::new(
                format!(
                    "'{name}' is a top-level variable: with implicit_variables a function does not change it by assignment; write `let {name} = ...` for a new local"
                ),
                at,
            ));
        }
        if self.known(name) || self.scopes.is_empty() {
            self.missing(&name.clone(), s.span);
            return Ok(());
        }
        if !self.settings.enabled {
            if !self.settings.configured {
                let note = format!(
                    "declare it with `let {name} = ...`; an assignment only declares a variable with \"implicit_variables\": true in the \"compiler\" object of fogu.json"
                );
                self.notes.insert(s.span, (note, None));
            }
            return Ok(());
        }
        let name = name.clone();
        let similar = self.similar(&name);
        let StmtKind::Assign { ty, value, .. } = std::mem::replace(&mut s.kind, StmtKind::Break) else { unreachable!() };
        s.kind = StmtKind::Let { name: name.clone(), mutable: true, ty, init: value };
        self.implicit.push(Implicit { name: name.clone(), at, read: false, similar });
        self.declare(&name, Some(self.implicit.len() - 1));
        Ok(())
    }

    fn stmt(&mut self, s: &mut Stmt) -> R<()> {
        match &mut s.kind {
            StmtKind::Assign { .. } => return self.assign(s),
            StmtKind::Let { name, init, .. } => {
                self.expr(init)?;
                let name = name.clone();
                self.declare(&name, None);
            }
            StmtKind::LetPair { value, error, init, .. } => {
                self.expr(init)?;
                let names = [value.clone(), error.clone()];
                for n in names {
                    self.declare(&n, None);
                }
            }
            StmtKind::Expr(e) | StmtKind::Spawn(e) | StmtKind::Return(Some(e)) => self.expr(e)?,
            StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue => {}
            StmtKind::ReturnPair(a, b) => {
                self.expr(a)?;
                self.expr(b)?;
            }
            StmtKind::If { cond, then, els } => {
                self.expr(cond)?;
                self.block(then, Vec::new())?;
                self.block(els, Vec::new())?;
            }
            StmtKind::While { cond, body } => {
                self.expr(cond)?;
                self.block(body, Vec::new())?;
            }
            StmtKind::Loop { body } | StmtKind::Block(body) | StmtKind::Unsafe(body) => self.block(body, Vec::new())?,
            StmtKind::For { var, start, end, body } => {
                self.expr(start)?;
                self.expr(end)?;
                let bound = vec![var.clone()];
                self.block(body, bound)?;
            }
            StmtKind::ForIn { index, var, list, body } => {
                self.expr(list)?;
                let bound = [Some(var.clone()), index.clone()].into_iter().flatten().collect();
                self.block(body, bound)?;
            }
            StmtKind::AssignThrough { target, value, .. } => {
                self.expr(target)?;
                self.expr(value)?;
            }
            StmtKind::AssignField { object, value, .. } => {
                self.expr(object)?;
                self.expr(value)?;
            }
            StmtKind::AssignIndex { object, index, value, .. } => {
                self.expr(object)?;
                self.expr(index)?;
                self.expr(value)?;
            }
            StmtKind::Send { channel, value } => {
                self.expr(channel)?;
                self.expr(value)?;
            }
            StmtKind::Select { cases, default } => {
                for c in cases {
                    let mut bound = Vec::new();
                    match &mut c.op {
                        SelectOp::Receive { var, channel } => {
                            self.expr(channel)?;
                            bound.extend(var.clone());
                        }
                        SelectOp::Send { channel, value } => {
                            self.expr(channel)?;
                            self.expr(value)?;
                        }
                        SelectOp::Timeout(d) => self.expr(d)?,
                    }
                    self.block(&mut c.body, bound)?;
                }
                if let Some(body) = default {
                    self.block(body, Vec::new())?;
                }
            }
        }
        Ok(())
    }

    fn exprs(&mut self, all: &mut [Expr]) -> R<()> {
        all.iter_mut().try_for_each(|e| self.expr(e))
    }

    fn expr(&mut self, e: &mut Expr) -> R<()> {
        match &mut e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bool(_) | ExprKind::Nil | ExprKind::Duration(_) => {}
            ExprKind::Var(name) => {
                let name = name.clone();
                self.read(&name);
                self.missing(&name, e.span);
            }
            ExprKind::Template(parts) | ExprKind::List(parts) => self.exprs(parts)?,
            ExprKind::Neg(a) | ExprKind::Not(a) | ExprKind::Ref(_, a) | ExprKind::Deref(a) | ExprKind::Field(a, _) | ExprKind::Try(a) | ExprKind::Recv(a) => {
                self.expr(a)?
            }
            ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => {
                self.expr(a)?;
                self.expr(b)?;
            }
            ExprKind::Ternary(a, b, c) => {
                self.expr(a)?;
                self.expr(b)?;
                self.expr(c)?;
            }
            ExprKind::Call(name, args) => {
                // `f(x)` may call a variable that holds a function
                let name = name.clone();
                self.read(&name);
                self.exprs(args)?
            }
            ExprKind::New(_, args) => self.exprs(args)?,
            ExprKind::MethodCall(object, _, args) | ExprKind::CallValue(object, args) => {
                self.expr(object)?;
                self.exprs(args)?;
            }
            ExprKind::Map(pairs) => {
                for (k, v) in pairs {
                    self.expr(k)?;
                    self.expr(v)?;
                }
            }
            ExprKind::MakeChan(_, size) => {
                if let Some(n) = size {
                    self.expr(n)?;
                }
            }
            ExprKind::Lambda(f) => self.lambda(f)?,
        }
        Ok(())
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_distance() {
        assert_eq!(distance("couter", "counter"), 1);
        assert_eq!(distance("abc", "abc"), 0);
        assert_eq!(distance("", "ab"), 2);
        assert_eq!(distance("ab", ""), 2);
        // a transposition is one edit
        assert_eq!(distance("total", "totla"), 1);
        assert_eq!(distance("ab", "ba"), 1);
        assert_eq!(distance("kitten", "sitting"), 3);
    }

    #[test]
    fn ordinary_pairs() {
        for (a, b) in [("line", "lines"), ("rows", "row"), ("row1", "row2"), ("row", "row2"), ("v10", "v9")] {
            assert!(ordinary_pair(a, b), "{a} {b}");
        }
        for (a, b) in [("total", "totla"), ("couter", "counter"), ("1", "2"), ("lines", "liner"), ("as", "bs")] {
            assert!(!ordinary_pair(a, b), "{a} {b}");
        }
    }
}
