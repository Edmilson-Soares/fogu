//! A change that is lost: a copy that is changed and then ends without being read.
//!
//! `let l = self.items` copies the field (its type is written), where Fogu 0.8 had the field itself. If `l` is
//! then changed (`l.push(x)`, `l[0] = 1`, `l.f = 2`, a method that changes it, `&mut l`) and nothing reads it
//! after the change, on any path, the change goes nowhere, and a program of 0.8 expected it in the field. It is
//! refused, with what to write instead.
//!
//! Over the typed tree after `own`, where the copies are made (`Copied::Part`): a backward pass finds the
//! changes after which the variable is not read on any path (liveness over the real control flow: branches,
//! loops, nested blocks, `break`, `continue`, `return`), and a forward pass keeps which variables surely hold
//! such a copy (from a `let`, an assignment, or a call of a function that returns one). Both passes are linear
//! in the size of the function; inside a loop, what the loop reads anywhere counts as read after each of its
//! statements, which can only miss a lost change, never find one that is not.

use super::check::*;
use super::own::children;
use crate::diag::{Diagnostic, Span};
use std::collections::{HashMap, HashSet};

pub fn check(p: &TProgram) -> Result<(), Diagnostic> {
    let all: Vec<&TFunction> = p.functions.iter().chain(std::iter::once(&p.main)).collect();
    // the functions that may return a copy of a part (a getter: `fn all(): list<int> { return self.items }`)
    let getters: HashSet<usize> = (0..p.functions.len()).filter(|&i| returns_copy(&p.functions[i].body)).collect();
    for f in all {
        let mut back = Back { lost: HashMap::new(), loops: Vec::new(), locals: &f.locals };
        back.stmts(&f.body, HashSet::new());
        if back.lost.is_empty() {
            continue;
        }
        let mut fwd = Forward { lost: &back.lost, getters: &getters, p, f };
        fwd.stmts(&f.body, &mut HashMap::new())?;
    }
    Ok(())
}

fn returns_copy(body: &[TStmt]) -> bool {
    body.iter().any(|s| match s {
        TStmt::Return(Some(e), _) | TStmt::ReturnPair(Some(e), _, _) => matches!(peel(e).kind, TKind::Copy(_, Copied::Part)),
        TStmt::If(_, a, b) => returns_copy(a) || returns_copy(b),
        TStmt::Loop { body, step, .. } => returns_copy(body) || returns_copy(step),
        TStmt::Select { cases, default } => cases.iter().any(|c| returns_copy(&c.body)) || default.as_ref().is_some_and(|d| returns_copy(d)),
        _ => false,
    })
}

fn peel(e: &TExpr) -> &TExpr {
    match &e.kind {
        TKind::Some(a) => peel(a),
        _ => e,
    }
}

fn compound(t: Type) -> bool {
    matches!(t, Type::List(_) | Type::Map(..) | Type::Struct(..))
}

/// The local that a place to change is in (`l`, `l[0]`, `p.items`, `&mut l`), not through a reference.
fn root(e: &TExpr) -> Option<usize> {
    match &e.kind {
        TKind::Load(Place::Local(x)) | TKind::AddrOf(Place::Local(x)) => Some(*x),
        TKind::Field(o, _) | TKind::FieldAddr(o, _) | TKind::Index(o, _) | TKind::IndexAddr(o, _) => root(o),
        _ => None,
    }
}

/// What a statement changes and reads.
#[derive(Default)]
struct Effects {
    /// The locals changed, and where.
    changes: Vec<(usize, Span)>,
    reads: HashSet<usize>,
}

impl Effects {
    fn read(&mut self, e: &TExpr) {
        match &e.kind {
            TKind::Load(Place::Local(x)) | TKind::Move(Place::Local(x)) | TKind::AddrOf(Place::Local(x)) => {
                self.reads.insert(*x);
            }
            // `l.push(x)`: a change of `l`; what is pushed is read
            TKind::Push(o, v) => {
                self.change(o, e.span);
                self.read(v);
                return;
            }
            // a method that changes the struct, or `&mut l`
            TKind::Call(_, args) => {
                for a in args {
                    if matches!(a.ty, Type::Ref(true, _)) && matches!(a.kind, TKind::AddrOf(_) | TKind::FieldAddr(..) | TKind::IndexAddr(..)) {
                        self.change(a, a.span);
                    } else {
                        self.read(a);
                    }
                }
                return;
            }
            _ => {}
        }
        children(e).into_iter().for_each(|c| self.read(c));
    }

    /// `place` is changed: its root is, and the indexes are read.
    fn change(&mut self, place: &TExpr, at: Span) {
        match root(place) {
            Some(x) => {
                self.changes.push((x, at));
                self.indexes(place);
            }
            None => self.read(place),
        }
    }

    fn indexes(&mut self, place: &TExpr) {
        match &place.kind {
            TKind::Field(o, _) | TKind::FieldAddr(o, _) => self.indexes(o),
            TKind::Index(o, i) | TKind::IndexAddr(o, i) => {
                self.read(i);
                self.indexes(o)
            }
            _ => {}
        }
    }

    fn of(s: &TStmt) -> (Effects, Vec<usize>) {
        let mut x = Effects::default();
        let mut defs = Vec::new();
        match s {
            TStmt::Store(p, e) | TStmt::Assign(p, e) => {
                x.read(e);
                if let Place::Local(l) = p {
                    defs.push(*l);
                }
            }
            TStmt::SetField(o, _, v) => {
                x.change(o, v.span);
                x.read(v);
            }
            TStmt::SetIndex(o, i, v) => {
                x.change(o, v.span);
                x.read(i);
                x.read(v);
            }
            TStmt::Poke(p, v) => {
                x.read(p);
                x.read(v);
            }
            TStmt::Print(args) => args.iter().for_each(|a| x.read(a)),
            TStmt::Expr(e) | TStmt::Spawn(e) => x.read(e),
            TStmt::Send(c, v) => {
                x.read(c);
                x.read(v);
            }
            TStmt::StorePair(v, e, call) => {
                x.read(call);
                defs.extend(v.iter().chain(std::iter::once(e)).filter_map(|p| match p {
                    Place::Local(l) => Some(*l),
                    Place::Global(_) => None,
                }));
            }
            TStmt::Return(e, _) => e.iter().for_each(|e| x.read(e)),
            TStmt::ReturnPair(v, e, _) => {
                v.iter().for_each(|v| x.read(v));
                x.read(e);
            }
            TStmt::If(..) | TStmt::Loop { .. } | TStmt::Select { .. } | TStmt::Drop { .. } | TStmt::Break | TStmt::Continue => {}
        }
        // `l[0] += x`, `l.push(len(l))`: what the change reads of the variable is part of the change
        for (l, _) in &x.changes {
            x.reads.remove(l);
        }
        (x, defs)
    }
}

/// Everything that a list of statements reads, at any depth (for loops).
fn reads_all(v: &[TStmt], out: &mut HashSet<usize>) {
    for s in v {
        let (x, _) = Effects::of(s);
        out.extend(x.reads);
        match s {
            TStmt::If(c, a, b) => {
                let mut e = Effects::default();
                e.read(c);
                out.extend(e.reads);
                reads_all(a, out);
                reads_all(b, out);
            }
            TStmt::Loop { cond, body, step } => {
                if let Some(c) = cond {
                    let mut e = Effects::default();
                    e.read(c);
                    out.extend(e.reads);
                }
                reads_all(body, out);
                reads_all(step, out);
            }
            TStmt::Select { cases, default } => {
                for c in cases {
                    let mut e = Effects::default();
                    match &c.op {
                        TOp::Receive(ch, _) => e.read(ch),
                        TOp::Send(ch, v) => {
                            e.read(ch);
                            e.read(v);
                        }
                        TOp::Timeout(d) => e.read(d),
                    }
                    out.extend(e.reads);
                    reads_all(&c.body, out);
                }
                if let Some(d) = default {
                    reads_all(d, out);
                }
            }
            _ => {}
        }
    }
}

/// The backward pass: the changes after which the local is not read on any path.
struct Back<'a> {
    /// By the address of the statement: the locals whose change there is never read, and where.
    lost: HashMap<*const TStmt, Vec<(usize, Span)>>,
    /// What is read at the head of each loop being walked (what the loop reads, and what is read after it).
    loops: Vec<HashSet<usize>>,
    locals: &'a [(String, Type)],
}

impl Back<'_> {
    /// `live` is what is read after the statements; returns what is read before them.
    fn stmts(&mut self, v: &[TStmt], mut live: HashSet<usize>) -> HashSet<usize> {
        for s in v.iter().rev() {
            live = self.stmt(s, live);
        }
        live
    }

    fn stmt(&mut self, s: &TStmt, live: HashSet<usize>) -> HashSet<usize> {
        match s {
            TStmt::If(c, a, b) => {
                let mut l = self.stmts(a, live.clone());
                l.extend(self.stmts(b, live));
                let mut e = Effects::default();
                e.read(c);
                l.extend(e.reads);
                l
            }
            TStmt::Loop { cond, body, step } => {
                let mut head = live;
                reads_all(body, &mut head);
                reads_all(step, &mut head);
                if let Some(c) = cond {
                    let mut e = Effects::default();
                    e.read(c);
                    head.extend(e.reads);
                }
                self.loops.push(head.clone());
                self.stmts(step, head.clone());
                self.stmts(body, head.clone());
                self.loops.pop();
                head
            }
            TStmt::Break | TStmt::Continue => self.loops.last().cloned().unwrap_or_default(),
            TStmt::Select { cases, default } => {
                let mut l = HashSet::new();
                for c in cases {
                    l.extend(self.stmts(&c.body, live.clone()));
                    let mut e = Effects::default();
                    match &c.op {
                        TOp::Receive(ch, _) => e.read(ch),
                        TOp::Send(ch, v) => {
                            e.read(ch);
                            e.read(v);
                        }
                        TOp::Timeout(d) => e.read(d),
                    }
                    l.extend(e.reads);
                }
                match default {
                    Some(d) => l.extend(self.stmts(d, live)),
                    None => l.extend(live),
                }
                l
            }
            _ => {
                let (x, defs) = Effects::of(s);
                let after = if matches!(s, TStmt::Return(..) | TStmt::ReturnPair(..)) { HashSet::new() } else { live };
                let lost: Vec<(usize, Span)> = x
                    .changes
                    .iter()
                    .filter(|(l, _)| compound(self.locals[*l].1) && !after.contains(l) && !x.reads.contains(l))
                    .copied()
                    .collect();
                if !lost.is_empty() {
                    self.lost.insert(s as *const TStmt, lost);
                }
                let mut before = after;
                for d in defs {
                    before.remove(&d);
                }
                before.extend(x.reads);
                before
            }
        }
    }
}

/// The forward pass: which locals surely hold a copy of a part here, and what it is a copy of.
struct Forward<'a> {
    lost: &'a HashMap<*const TStmt, Vec<(usize, Span)>>,
    getters: &'a HashSet<usize>,
    p: &'a TProgram,
    f: &'a TFunction,
}

impl Forward<'_> {
    fn stmts(&mut self, v: &[TStmt], copies: &mut HashMap<usize, String>) -> Result<(), Diagnostic> {
        for s in v {
            self.stmt(s, copies)?;
        }
        Ok(())
    }

    fn stmt(&mut self, s: &TStmt, copies: &mut HashMap<usize, String>) -> Result<(), Diagnostic> {
        if let Some(lost) = self.lost.get(&(s as *const TStmt)) {
            if let Some((l, at)) = lost.iter().find(|(l, _)| copies.contains_key(l)) {
                let name = &self.f.locals[*l].0;
                return Err(Diagnostic::new(message(name, &copies[l]), *at));
            }
        }
        match s {
            TStmt::Store(Place::Local(l), e) | TStmt::Assign(Place::Local(l), e) => {
                match self.copy_of(e) {
                    Some(what) if compound(self.f.locals[*l].1) => copies.insert(*l, what),
                    _ => copies.remove(l),
                };
            }
            TStmt::StorePair(v, e, _) => {
                for p in v.iter().chain(std::iter::once(e)) {
                    if let Place::Local(l) = p {
                        copies.remove(l);
                    }
                }
            }
            TStmt::If(_, a, b) => {
                let mut other = copies.clone();
                self.stmts(a, copies)?;
                self.stmts(b, &mut other)?;
                copies.retain(|k, v| other.get(k) == Some(v));
            }
            TStmt::Loop { body, step, .. } => {
                // at the head of the loop, what the loop assigns may hold something else
                let mut assigned = HashSet::new();
                assigns(body, &mut assigned);
                assigns(step, &mut assigned);
                copies.retain(|k, _| !assigned.contains(k));
                let mut inner = copies.clone();
                self.stmts(body, &mut inner)?;
                self.stmts(step, &mut inner)?;
            }
            TStmt::Select { cases, default } => {
                let mut all: Vec<HashMap<usize, String>> = Vec::new();
                for c in cases {
                    let mut inner = copies.clone();
                    if let TOp::Receive(_, Place::Local(l)) = c.op {
                        inner.remove(&l);
                    }
                    self.stmts(&c.body, &mut inner)?;
                    all.push(inner);
                }
                if let Some(d) = default {
                    let mut inner = copies.clone();
                    self.stmts(d, &mut inner)?;
                    all.push(inner);
                }
                copies.retain(|k, v| all.iter().all(|m| m.get(k) == Some(v)));
            }
            _ => {}
        }
        Ok(())
    }

    /// What `e` is a copy of: a part, or what a function returns that may be a copy of a part.
    fn copy_of(&self, e: &TExpr) -> Option<String> {
        match &e.kind {
            TKind::Copy(part, Copied::Part) => Some(self.text(part)),
            TKind::Call(id, _) if self.getters.contains(id) => {
                Some(format!("what {}() returns (a copy of a field or element, where Fogu 0.8 returns the field itself)", self.p.functions[*id].name))
            }
            _ => None,
        }
    }

    fn text(&self, x: &TExpr) -> String {
        match &x.kind {
            TKind::Load(Place::Local(l)) | TKind::AddrOf(Place::Local(l)) | TKind::Move(Place::Local(l)) => self.f.locals[*l].0.clone(),
            TKind::Deref(o) | TKind::TempRef(o) => self.text(o),
            TKind::Field(o, k) | TKind::FieldAddr(o, k) => match o.ty.inner() {
                Type::Struct(i, _) => format!("{}.{}", self.text(o), self.p.field_names[i as usize][*k]),
                _ => self.text(o),
            },
            TKind::Index(o, i) | TKind::IndexAddr(o, i) => {
                let at = match &i.kind {
                    TKind::Int(n) => n.to_string(),
                    TKind::Str(t) => format!("{t:?}"),
                    TKind::Load(Place::Local(l)) => self.f.locals[*l].0.clone(),
                    _ => "...".to_string(),
                };
                format!("{}[{at}]", self.text(o))
            }
            _ => "a field or element".to_string(),
        }
    }
}

fn assigns(v: &[TStmt], out: &mut HashSet<usize>) {
    for s in v {
        match s {
            TStmt::Store(Place::Local(l), _) | TStmt::Assign(Place::Local(l), _) => {
                out.insert(*l);
            }
            TStmt::StorePair(v, e, _) => out.extend(v.iter().chain(std::iter::once(e)).filter_map(|p| match p {
                Place::Local(l) => Some(*l),
                Place::Global(_) => None,
            })),
            TStmt::If(_, a, b) => {
                assigns(a, out);
                assigns(b, out);
            }
            TStmt::Loop { body, step, .. } => {
                assigns(body, out);
                assigns(step, out);
            }
            TStmt::Select { cases, default } => {
                for c in cases {
                    if let TOp::Receive(_, Place::Local(l)) = c.op {
                        out.insert(l);
                    }
                    assigns(&c.body, out);
                }
                if let Some(d) = default {
                    assigns(d, out);
                }
            }
            _ => {}
        }
    }
}

fn message(name: &str, place: &str) -> String {
    if place.starts_with("what ") {
        return format!("'{name}' is a copy of {place}, so this change is lost: change it in a method of the struct, or write .clone() on the copy if you want one");
    }
    format!("'{name}' is a copy of {place}, so this change is lost: change {place} directly, or write {place}.clone() if you want a copy")
}
