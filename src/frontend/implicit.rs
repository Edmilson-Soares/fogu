//! Implicit declaration by assignment (docs/SPECIFICATION.md, "Implicit declaration").
//!
//! With `"compiler": { "implicit_variables": true }` in `fogu.json`, `x = v` and `x: T = v` in the body of a function
//! declare `x` when no variable `x` is visible: the statement becomes `let x = v` (or `let x: T = v`), so the program
//! is the same as the one written with `let`, and the checker sees nothing new. A visible `x` is assigned as before.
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
    /// A warning for each variable declared by an assignment.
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

#[derive(Default)]
struct Scope {
    names: Vec<String>,
    /// The variables that assignments declared here, with where.
    implicit: Vec<(String, Span)>,
}

struct Pass {
    settings: Settings,
    /// Names that are not variables and are never declared by an assignment: functions, structs, imports.
    taken: HashSet<String>,
    /// The top-level variables of the file, in order.
    globals: Vec<String>,
    scopes: Vec<Scope>,
    /// The variables declared by assignments in the blocks that ended, in this function.
    expired: Vec<(String, Span)>,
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
    let mut globals = Vec::new();
    for s in &program.main {
        match &s.kind {
            StmtKind::Let { name, .. } => globals.push(name.clone()),
            StmtKind::LetPair { value, error, .. } => globals.extend([value, error].into_iter().filter(|n| *n != "_").cloned()),
            _ => {}
        }
    }
    let mut pass = Pass { settings, taken, globals, scopes: Vec::new(), expired: Vec::new(), notes: HashMap::new(), warnings: Vec::new() };
    for s in &mut program.main {
        // only declarations: their values may have functions
        pass.stmt(s)?;
    }
    for f in &mut program.functions {
        pass.function(f, &[])?;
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

/// The edit distance between two names, in characters.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (row[j + 1] + 1).min(row[j] + 1).min(diagonal + usize::from(ca != *cb));
            diagonal = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

impl Pass {
    fn visible(&self, name: &str) -> bool {
        self.scopes.iter().any(|s| s.names.iter().any(|n| n == name)) || self.globals.iter().any(|n| n == name)
    }

    /// Visible, or a name that is not that of a variable: an assignment to it is never a declaration.
    fn known(&self, name: &str) -> bool {
        name == "_" || self.visible(name) || self.taken.contains(name) || super::check::is_builtin(name)
    }

    fn declare(&mut self, name: &str) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.names.push(name.to_string());
        }
    }

    /// The visible variable that `name` may be a mistake for: the closest one, the innermost first.
    fn similar(&self, name: &str) -> Option<String> {
        let len = name.chars().count();
        let scopes = self.scopes.iter().rev().map(|s| s.names.clone()).chain([self.globals.clone()]);
        let mut best: Option<(usize, String)> = None;
        for mut names in scopes {
            names.sort();
            for n in names {
                let d = distance(name, &n);
                // 1 for names of 3 to 5 characters, 2 from 6; none for shorter ones, where everything is close
                let limit = (len.max(n.chars().count()) / 3).min(2);
                if d > 0 && d <= limit && best.as_ref().is_none_or(|(b, _)| d < *b) {
                    best = Some((d, n));
                }
            }
        }
        best.map(|(_, n)| n)
    }

    /// A use of a name that no variable has: if a block declared it by an assignment, the note says so.
    fn missing(&mut self, name: &str, span: Span) {
        if self.known(name) {
            return;
        }
        if let Some((_, at)) = self.expired.iter().rev().find(|(n, _)| n == name) {
            let note = format!("'{name}' was declared inside a block at line {{line}}; declare it before the block");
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
        self.block(&mut f.body, f.params.iter().map(|p| p.name.clone()).collect())
    }

    fn block(&mut self, stmts: &mut [Stmt], bound: Vec<String>) -> R<()> {
        self.scopes.push(Scope { names: bound, implicit: Vec::new() });
        let mut result = Ok(());
        for s in stmts {
            result = self.stmt(s);
            if result.is_err() {
                break;
            }
        }
        let scope = self.scopes.pop().expect("pushed above");
        self.expired.extend(scope.implicit);
        result
    }

    fn assign(&mut self, s: &mut Stmt) -> R<()> {
        let StmtKind::Assign { name, op, ty, value } = &mut s.kind else { unreachable!() };
        self.expr(value)?;
        let at = Span::new(s.span.start, s.span.start + name.len());
        if ty.is_some() && !self.settings.enabled {
            // what the parser said before `x: T = v` existed
            return Err(Diagnostic::new("this expression does nothing: its value is not used", at)
                .with_note("an operator at the start of a line does not continue the line above"));
        }
        if op.is_some() || self.known(name) || self.scopes.is_empty() {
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
        let note = format!("assigning to a name that does not exist declares it; write `let {name} = ...` to declare it on purpose");
        match similar {
            Some(other) => self.warnings.push(Diagnostic::new(format!("'{name}' is a new variable: did you mean '{other}'?"), at).with_note(note)),
            None if self.settings.warn => self.warnings.push(Diagnostic::new(format!("'{name}' is a new variable"), at).with_note(note)),
            None => {}
        }
        let StmtKind::Assign { ty, value, .. } = std::mem::replace(&mut s.kind, StmtKind::Break) else { unreachable!() };
        s.kind = StmtKind::Let { name: name.clone(), mutable: true, ty, init: value };
        self.declare(&name);
        self.scopes.last_mut().expect("inside a function").implicit.push((name, at));
        Ok(())
    }

    fn stmt(&mut self, s: &mut Stmt) -> R<()> {
        match &mut s.kind {
            StmtKind::Assign { .. } => return self.assign(s),
            StmtKind::Let { name, init, .. } => {
                self.expr(init)?;
                let name = name.clone();
                self.declare(&name);
            }
            StmtKind::LetPair { value, error, init, .. } => {
                self.expr(init)?;
                let names = [value.clone(), error.clone()];
                for n in names {
                    self.declare(&n);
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
            ExprKind::Call(_, args) | ExprKind::New(_, args) => self.exprs(args)?,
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
        assert_eq!(distance("total", "totla"), 2);
    }
}
