//! Ownership and text borrows, over the typed AST.
//!
//! Rules:
//! - a `String` has a single owner; assigning it, passing it to a `String` parameter or
//!   returning it moves it, and the source can no longer be used;
//! - a `str` is a view: static (literal) or borrowed from a `String`;
//! - while there is a view, the source `String` neither changes nor is moved;
//! - what is borrowed is a path: `&user.name` leaves `user.age` free, and nothing else in `user.name`. An element is
//!   its whole list or map: nobody knows whether `l[i]` and `l[j]` are the same;
//! - `&x` is shared (several, read-only); `&mut x` is exclusive (not even reads);
//! - a borrow lasts until the last use of the variable that holds it, on each branch of an `if`;
//! - `*T` pointers are not checked: they are only used in `unsafe`;
//! - there are no lifetime annotations: only static views can leave a function.
//!
//! The pass also rewrites the tree: transfers become `Move`.

use super::ast::BinOp;
use super::check::*;
use crate::diag::{Diagnostic, Span};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

type R<T> = Result<T, Diagnostic>;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    /// Only reads the text.
    Borrow,
    /// Becomes the owner of the text.
    Consume,
}

/// A variable, or a part of it: the fields that lead there. An element has the path of its list, and what is inside
/// it goes on from there: `users[i].name` and `users[j].age` are never the same place.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Path {
    root: usize,
    fields: Vec<usize>,
}

type Paths = HashSet<Path>;

impl Path {
    fn whole(root: usize) -> Path {
        Path { root, fields: Vec::new() }
    }

    /// Is one inside the other?
    fn meets(&self, other: &Path) -> bool {
        self.root == other.root && self.fields.iter().zip(&other.fields).all(|(a, b)| a == b)
    }
}

fn meets(all: &Paths, path: &Path) -> bool {
    all.iter().any(|p| p.meets(path))
}

fn field(of: Paths, index: usize) -> Paths {
    let inside = |mut p: Path| {
        p.fields.push(index);
        p
    };
    of.into_iter().map(inside).collect()
}

/// What a `str` may refer to.
#[derive(Debug, Clone)]
enum View {
    Static,
    /// Borrowed: the local source `String`s (empty if it comes from the caller).
    Of(Paths),
    /// Text that dies at the end of the statement.
    Temporary,
}

impl View {
    fn join(self, other: View) -> View {
        match (self, other) {
            (View::Temporary, _) | (_, View::Temporary) => View::Temporary,
            (View::Static, v) | (v, View::Static) => v,
            (View::Of(mut a), View::Of(b)) => {
                a.extend(b);
                View::Of(a)
            }
        }
    }
}

/// What a reference borrows (empty if it comes from the caller).
#[derive(Debug, Clone)]
struct Loan {
    owners: Paths,
    mutable: bool,
}

/// State at a point of the program.
#[derive(Debug, Clone, Default)]
struct State {
    /// `String`s already moved, with the place of the move.
    moved: HashMap<usize, Span>,
    /// After `return`, `break` or `continue`.
    dead: bool,
}

impl State {
    fn join(&mut self, other: &State) {
        if other.dead {
            return;
        }
        if self.dead {
            *self = other.clone();
            return;
        }
        for (k, v) in &other.moved {
            self.moved.entry(*k).or_insert(*v);
        }
    }
}

struct Loop {
    breaks: State,
    continues: State,
}

fn dead() -> State {
    State { dead: true, ..State::default() }
}

struct Func<'a> {
    locals: &'a [(String, Type)],
    signatures: &'a [Vec<Type>],
    /// Globals with the text of a `const` of an imported module.
    constants: &'a HashSet<usize>,
    /// `String` globals.
    volatile: &'a HashSet<usize>,
    globals: &'a [Type],
    ret: Type,
    /// View held in each `str` variable.
    views: HashMap<usize, View>,
    /// Targets of each `&`/`&mut` variable.
    refs: HashMap<usize, Loan>,
    /// Exclusively borrowed in the current statement.
    borrowed_mut: Paths,
    /// Borrowed in the current statement.
    borrowed: Paths,
    /// Borrows of the blocks around whose last statement is the `if` that is being looked at: each branch ends those
    /// that it does not use.
    ending: Vec<usize>,
    state: State,
    loops: Vec<Loop>,
}

/// The first error of each function.
pub fn check(p: &mut TProgram) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    let signatures: Vec<Vec<Type>> = p.functions.iter().map(|f| f.params.clone()).collect();
    // reading a global `String` always gives a copy: it is never borrowed
    let volatile: HashSet<usize> = (0..p.globals.len()).filter(|&g| p.globals[g] == Type::String).collect();
    let globals = p.globals.clone();
    let constants = p.constants.clone();
    for f in p.functions.iter_mut().chain(std::iter::once(&mut p.main)) {
        let refs = f
            .params
            .iter()
            .enumerate()
            .filter_map(|(i, t)| match t {
                Type::Ref(mutable, _) => Some((i, Loan { owners: HashSet::new(), mutable: *mutable })),
                _ => None,
            })
            .collect();
        let views = f
            .params
            .iter()
            .enumerate()
            .filter(|(_, t)| **t == Type::Str)
            .map(|(i, _)| (i, View::Of(HashSet::new())))
            .collect();
        let mut c = Func {
            locals: &f.locals,
            signatures: &signatures,
            volatile: &volatile,
            globals: &globals,
            constants: &constants,
            ret: match f.ret {
                Type::Fallible(t) => *t,
                t => t,
            },
            views,
            refs,
            borrowed: HashSet::new(),
            borrowed_mut: HashSet::new(),
            ending: Vec::new(),
            state: State::default(),
            loops: Vec::new(),
        };
        found.extend(c.stmts(&mut f.body).err());
    }
    found
}

impl Func<'_> {
    fn name(&self, local: usize) -> &str {
        self.locals.get(local).map_or("the expression around", |l| &l.0)
    }

    /// Variable (view or reference) that still borrows from `path`, or from a part of it.
    fn viewer(&self, path: &Path) -> Option<usize> {
        self.foreign(path, &HashSet::new(), false)
    }

    /// The variables through which `obj` is reached, if there is a reference, and what it borrows.
    /// Its own borrows do not prevent access made through it.
    fn through_ref(&self, obj: &TExpr) -> HashSet<usize> {
        match &obj.kind {
            TKind::Deref(r) => self.targets(r).unwrap_or_default().into_iter().map(|p| p.root).collect(),
            TKind::Field(o, _) | TKind::Index(o, _) => self.through_ref(o),
            _ => HashSet::new(),
        }
    }

    /// A borrow of `path` by a variable that is not in `own`; `only_mut` looks only at `&mut`.
    fn foreign(&self, path: &Path, own: &HashSet<usize>, only_mut: bool) -> Option<usize> {
        let views = self.views.iter().filter(|_| !only_mut);
        let views = views.filter(|(_, v)| matches!(v, View::Of(o) if meets(o, path))).map(|(k, _)| *k);
        let refs = self.refs.iter().filter(|(_, l)| (!only_mut || l.mutable) && meets(&l.owners, path)).map(|(k, _)| *k);
        views.chain(refs).find(|v| !own.contains(v))
    }

    /// `&mut` reference that still borrows from `path`.
    fn exclusive(&self, path: &Path) -> Option<usize> {
        self.foreign(path, &HashSet::new(), true)
    }

    /// Targets of an expression of reference type. What is not listed here is refused: without its
    /// targets, nothing would keep them alive.
    fn targets(&self, e: &TExpr) -> R<Paths> {
        Ok(match &e.kind {
            TKind::AddrOf(Place::Local(l)) => HashSet::from([Path::whole(*l)]),
            TKind::Load(Place::Local(r)) => {
                let mut o = self.refs.get(r).map(|l| l.owners.clone()).unwrap_or_default();
                o.insert(Path::whole(*r));
                o
            }
            TKind::FieldAddr(o, f) => field(self.roots(o)?, *f),
            TKind::IndexAddr(o, _) => self.roots(o)?,
            _ => return Err(unnamed(e.span)),
        })
    }

    /// The places that the object `e` may be.
    fn roots(&self, e: &TExpr) -> R<Paths> {
        Ok(match &e.kind {
            TKind::Load(Place::Local(l)) | TKind::Move(Place::Local(l)) => HashSet::from([Path::whole(*l)]),
            TKind::Load(Place::Global(_)) => HashSet::new(),
            TKind::Field(o, f) => field(self.roots(o)?, *f),
            TKind::Index(o, _) => self.roots(o)?,
            TKind::Deref(r) => self.targets(r)?,
            _ => return Err(unnamed(e.span)),
        })
    }

    /// Inside a global, structs and lists are neither replaced nor removed: a function
    /// called midway could free what is still being used.
    fn replaceable(&self, obj: &TExpr, part: Type, span: Span) -> R<()> {
        if part.is_compound() && global_root(obj) {
            return Err(Diagnostic::new("cannot replace or remove a struct or list inside a value that functions use", span));
        }
        Ok(())
    }

    /// The object `obj`, or only one of its fields, is about to change: nothing may be viewing it.
    fn change(&mut self, obj: &TExpr, only: Option<usize>, span: Span) -> R<()> {
        let roots = self.roots(obj)?;
        let places = match only {
            Some(f) => field(roots.clone(), f),
            None => roots.clone(),
        };
        let own = self.through_ref(obj);
        for p in &places {
            self.alive(p.root, span)?;
            if let Some(v) = self.foreign(p, &own, false) {
                return Err(Diagnostic::new(
                    format!("cannot change '{}' while '{}' borrows it", self.name(p.root), self.name(v)),
                    span,
                ));
            }
            if meets(&self.borrowed, p) || meets(&self.borrowed_mut, p) {
                return Err(self.conflict("change", p.root, span));
            }
        }
        // an inner object cannot be removed while it is being changed
        if !matches!(obj.kind, TKind::Load(_) | TKind::Deref(_)) {
            self.borrowed.extend(roots);
        }
        Ok(())
    }

    /// What was going to change was there before its new value was made: did making it move the object away, as in
    /// `n.next = n`, or into a closure that is the value?
    fn stays(&self, obj: &TExpr) -> R<()> {
        for p in self.roots(obj)? {
            if let Some(&at) = self.state.moved.get(&p.root) {
                let message = format!("cannot move '{}' while the same statement still uses it", self.name(p.root));
                return Err(Diagnostic::new(message, at));
            }
        }
        Ok(())
    }

    /// Read of `places`, which are a field or element of `obj`, or all of it.
    fn part(&mut self, obj: &TExpr, places: Paths, ty: Type, consume: bool, span: Span) -> R<()> {
        if consume && obj.ty.members().is_some() {
            return Err(Diagnostic::new("cannot move a value out of a union", span)
                .with_note("copy text with String(...), or give the whole union"));
        }
        if consume {
            return Err(Diagnostic::new("cannot move a value out of a field or element", span)
                .with_note("copy text with String(...), borrow it with '&' or 'str', or use pop()"));
        }
        let shared = ty.is_owned() || ty == Type::Str;
        let own = self.through_ref(obj);
        for p in places {
            self.alive(p.root, span)?;
            if let Some(r) = self.foreign(&p, &own, true) {
                return Err(Diagnostic::new(
                    format!("cannot use '{}' while '{}' holds a '&mut' to it", self.name(p.root), self.name(r)),
                    span,
                ));
            }
            if shared {
                if meets(&self.borrowed_mut, &p) {
                    return Err(self.conflict("use", p.root, span));
                }
                self.borrowed.insert(p);
            }
        }
        Ok(())
    }

    fn all(&mut self, obj: &TExpr, ty: Type, span: Span) -> R<()> {
        let places = self.roots(obj)?;
        self.part(obj, places, ty, false, span)
    }

    /// Address of `places`, a field or element of `obj`.
    fn part_address(&mut self, obj: &TExpr, places: Paths, ty: Type, span: Span) -> R<()> {
        let mutable = matches!(ty, Type::Ref(true, _));
        let own = self.through_ref(obj);
        for p in places {
            self.alive(p.root, span)?;
            if meets(&self.borrowed_mut, &p) || (mutable && meets(&self.borrowed, &p)) {
                return Err(self.conflict("borrow", p.root, span));
            }
            if self.foreign(&p, &own, !mutable).is_some() {
                return Err(self.conflict("borrow", p.root, span));
            }
            if mutable {
                self.borrowed_mut.insert(p);
            } else {
                self.borrowed.insert(p);
            }
        }
        Ok(())
    }

    /// Declared type of the destination (the value's may be `String` in a `str` destination).
    fn declared(&self, p: Place) -> Type {
        match p {
            Place::Local(l) => self.locals[l].1,
            Place::Global(g) => self.globals[g],
        }
    }

    fn stmts(&mut self, stmts: &mut [TStmt]) -> R<()> {
        // a borrow declared in this block ends after its last use: for each variable, the last statement that has it
        let last = RefCell::new(HashMap::new());
        for (i, s) in stmts.iter().enumerate() {
            mentions(s, &|l| {
                last.borrow_mut().insert(l, i);
                false
            });
        }
        let last = last.into_inner();
        let mut declared = std::mem::take(&mut self.ending);
        declared.retain(|l| last.contains_key(l) || !self.end(*l));
        for i in 0..stmts.len() {
            if let TStmt::Store(Place::Local(l), _) = &stmts[i] {
                declared.push(*l);
            }
            let used_after = |l: &usize| last.get(l).is_some_and(|at| *at > i);
            let ending = declared.iter().copied().filter(|l| !used_after(l)).collect();
            self.stmt(&mut stmts[i], ending)?;
            declared.retain(|l| used_after(l) || !self.end(*l));
        }
        Ok(())
    }

    /// What the variable borrowed is free. Always true.
    fn end(&mut self, borrow: usize) -> bool {
        self.views.remove(&borrow);
        self.refs.remove(&borrow);
        true
    }

    /// `ending`: the borrows that nothing after this statement uses.
    fn stmt(&mut self, s: &mut TStmt, ending: Vec<usize>) -> R<()> {
        self.borrowed.clear();
        self.borrowed_mut.clear();
        match s {
            TStmt::Store(place, e) => {
                if let (Type::Ref(mutable, _), Place::Local(l)) = (e.ty, *place) {
                    if let TKind::Load(Place::Local(r)) = e.kind {
                        if mutable && self.refs.get(&r).is_some_and(|x| x.mutable) {
                            return Err(Diagnostic::new(format!("cannot copy the '&mut' reference '{}'", self.name(r)), e.span)
                                .with_note("only one '&mut' may exist: use it directly"));
                        }
                    }
                    let owners = self.targets(e)?;
                    self.expr(e, Mode::Borrow)?;
                    self.refs.insert(l, Loan { owners, mutable });
                } else if e.ty.is_text() || e.ty.is_owned() {
                    let local = match place {
                        Place::Local(l) if self.locals[*l].1 == Type::Str => Some(*l),
                        _ => None,
                    };
                    if self.declared(*place).is_owned() {
                        self.expr(e, Mode::Consume)?;
                        if let Place::Local(l) = place {
                            self.state.moved.remove(l);
                        }
                    } else {
                        let view = self.view(e);
                        self.expr(e, Mode::Borrow)?;
                        match (local, view) {
                            (_, View::Temporary) => return Err(temporary(e.span)),
                            (Some(l), v) => {
                                self.views.insert(l, v);
                            }
                            (None, View::Static) => {}
                            (None, _) => {
                                return Err(Diagnostic::new("a global 'str' cannot borrow from a 'String'", e.span)
                                    .with_note("declare it as 'String' or copy with String(...)"))
                            }
                        }
                    }
                } else {
                    self.expr(e, Mode::Borrow)?;
                }
            }
            TStmt::Assign(place, e) => {
                let target = self.declared(*place);
                if let (Place::Local(l), false) = (*place, target.is_owned()) {
                    if let Some(v) = self.viewer(&Path::whole(l)) {
                        return Err(Diagnostic::new(
                            format!("cannot assign to '{}' while '{}' borrows it", self.name(l), self.name(v)),
                            e.span,
                        ));
                    }
                }
                if target.is_owned() {
                    self.expr(e, Mode::Consume)?;
                    if let Place::Local(l) = *place {
                        if let Some(v) = self.viewer(&Path::whole(l)) {
                            return Err(Diagnostic::new(
                                format!("cannot assign to '{}' while '{}' borrows it", self.name(l), self.name(v)),
                                e.span,
                            ));
                        }
                        self.state.moved.remove(&l);
                    }
                } else if target == Type::Str {
                    let view = self.view(e);
                    self.expr(e, Mode::Borrow)?;
                    let target_is_static = match place {
                        Place::Local(l) => matches!(self.views.get(l), Some(View::Static)),
                        Place::Global(_) => true,
                    };
                    if !target_is_static || !matches!(view, View::Static) {
                        return Err(Diagnostic::new("a borrowed 'str' cannot be reassigned or stored", e.span)
                            .with_note("use a 'String' variable: let name: String = ..."));
                    }
                } else {
                    self.expr(e, Mode::Borrow)?;
                }
            }
            TStmt::Poke(ptr, value) => {
                let to_string = matches!(ptr.ty, Type::Ref(_, t) if t.is_owned());
                self.expr(value, if to_string { Mode::Consume } else { Mode::Borrow })?;
                if let TKind::Load(Place::Local(r)) = ptr.kind {
                    if let Some(v) = self.viewer(&Path::whole(r)) {
                        return Err(Diagnostic::new(
                            format!("cannot assign through '{}' while '{}' borrows it", self.name(r), self.name(v)),
                            value.span,
                        ));
                    }
                }
                self.through(ptr)?;
            }
            TStmt::SetField(obj, index, value) => {
                self.replaceable(obj, value.ty, value.span)?;
                self.change(obj, Some(*index), value.span)?;
                let owned = value.ty.is_owned();
                self.expr(value, if owned { Mode::Consume } else { Mode::Borrow })?;
                self.stays(obj)?;
            }
            TStmt::SetIndex(obj, index, value) => {
                self.replaceable(obj, value.ty, value.span)?;
                self.change(obj, None, value.span)?;
                self.expr(index, Mode::Borrow)?;
                let owned = value.ty.is_owned();
                self.expr(value, if owned { Mode::Consume } else { Mode::Borrow })?;
                self.stays(obj)?;
            }
            TStmt::Print(args) => {
                for a in args {
                    self.expr(a, Mode::Borrow)?;
                }
            }
            TStmt::Expr(e) => self.expr(e, Mode::Borrow)?,
            TStmt::Drop { places, end } => {
                if *end {
                    for p in places {
                        if let Place::Local(l) = p {
                            self.views.remove(l);
                            self.refs.remove(l);
                        }
                    }
                }
            }
            TStmt::If(c, a, b) => {
                self.expr(c, Mode::Borrow)?;
                let before = self.state.clone();
                let (views, refs) = (self.views.clone(), self.refs.clone());
                self.ending = ending.clone();
                self.stmts(a)?;
                let after = std::mem::replace(&mut self.state, before);
                // what the first branch ended, the second one may use
                (self.views, self.refs) = (views, refs);
                self.ending = ending;
                self.stmts(b)?;
                self.state.join(&after);
            }
            TStmt::Loop { cond, body, step } => {
                // first pass over a copy: what is moved in one iteration
                // is still moved in the next
                let entry = self.state.clone();
                let (views, refs) = (self.views.clone(), self.refs.clone());
                let mut first = (cond.clone(), body.clone(), step.clone());
                let (again, exit) = self.iteration(&mut first.0, &mut first.1, &mut first.2)?;
                let mut next = entry.clone();
                next.join(&again);
                if next.dead == entry.dead && next.moved.len() == entry.moved.len() {
                    // nothing new: a second pass would say the same, and nested loops would double the work
                    (*cond, *body, *step) = first;
                    self.state = exit;
                    return Ok(());
                }
                self.state = next;
                self.views = views;
                self.refs = refs;
                let (_, exit) = self.iteration(cond, body, step)?;
                self.state = exit;
            }
            TStmt::Break | TStmt::Continue => {
                let now = std::mem::replace(&mut self.state, dead());
                let l = self.loops.last_mut().expect("checked: inside a loop");
                if matches!(s, TStmt::Break) {
                    l.breaks.join(&now);
                } else {
                    l.continues.join(&now);
                }
            }
            TStmt::ReturnPair(value, error, _) => {
                if let Some(e) = value {
                    self.result(e)?;
                }
                self.expr(error, Mode::Consume)?;
                self.state = dead();
            }
            TStmt::Spawn(call) => self.expr(call, Mode::Borrow)?,
            TStmt::Discard(task) => self.expr(task, Mode::Consume)?,
            TStmt::Send(channel, value) => {
                self.expr(channel, Mode::Borrow)?;
                self.expr(value, Mode::Consume)?;
            }
            TStmt::Select { cases, default } => {
                // the channels and the values to send are evaluated before waiting
                for case in cases.iter_mut() {
                    match &mut case.op {
                        TOp::Receive(c, _) | TOp::Task(c) => self.expr(c, Mode::Borrow)?,
                        TOp::Send(c, v) => {
                            self.expr(c, Mode::Borrow)?;
                            self.expr(v, Mode::Consume)?;
                        }
                        TOp::Timeout(d) => self.expr(d, Mode::Borrow)?,
                    }
                }
                let before = self.state.clone();
                let mut after = dead();
                for case in cases.iter_mut() {
                    self.state = before.clone();
                    if let TOp::Receive(_, Place::Local(l)) = case.op {
                        self.state.moved.remove(&l);
                    }
                    self.stmts(&mut case.body)?;
                    after.join(&self.state);
                }
                if let Some(body) = default {
                    self.state = before;
                    self.stmts(body)?;
                    after.join(&self.state);
                }
                self.state = after;
            }
            TStmt::StorePair(value, error, call) => {
                self.expr(call, Mode::Borrow)?;
                if let Some(Place::Local(l)) = *value {
                    self.state.moved.remove(&l);
                    if self.locals[l].1 == Type::Str {
                        self.views.insert(l, View::Static);
                    }
                }
                if let Place::Local(l) = *error {
                    self.state.moved.remove(&l);
                }
            }
            TStmt::Return(e, _) => {
                if let Some(e) = e {
                    self.result(e)?;
                }
                self.state = dead();
            }
        }
        Ok(())
    }

    /// The value that leaves the function.
    fn result(&mut self, e: &mut TExpr) -> R<()> {
        if self.ret.is_owned() {
            return self.expr(e, Mode::Consume);
        }
        if self.ret == Type::Str && !matches!(self.view(e), View::Static) {
            return Err(Diagnostic::new("cannot return a borrowed 'str'", e.span)
                .with_note("return an owned copy: String(...)"));
        }
        self.expr(e, Mode::Borrow)
    }

    /// One iteration: returns the state for the next iteration and the state on exit.
    fn iteration(&mut self, cond: &mut Option<TExpr>, body: &mut [TStmt], step: &mut [TStmt]) -> R<(State, State)> {
        let mut exit = dead();
        if let Some(c) = cond {
            self.borrowed.clear();
            self.borrowed_mut.clear();
            self.expr(c, Mode::Borrow)?;
            exit = self.state.clone();
        }
        self.loops.push(Loop { breaks: dead(), continues: dead() });
        self.stmts(body)?;
        let l = self.loops.pop().expect("pushed above");
        self.state.join(&l.continues);
        self.stmts(step)?;
        exit.join(&l.breaks);
        Ok((self.state.clone(), exit))
    }

    fn view(&self, e: &TExpr) -> View {
        match &e.kind {
            // the names that `typeof` gives
            TKind::AnyCall("typeof", _) | TKind::TypeName(_) => return View::Static,
            // what comes out of an `any` is a copy
            TKind::AnyCall(..) | TKind::FromAny(..) | TKind::ToAny(_) | TKind::Split(_) => return View::Temporary,
            _ => {}
        }
        if e.ty == Type::String && !is_place(e) {
            return View::Temporary;
        }
        let of = |owners: R<Paths>| owners.map_or(View::Temporary, View::Of);
        match &e.kind {
            TKind::ErrorMessage(o) | TKind::ErrorCode(o) if global_root(o) => View::Temporary,
            TKind::ErrorMessage(o) | TKind::ErrorCode(o) if is_place(o) => of(self.roots(o)),
            // view of the text behind a reference: borrows the reference and its targets
            TKind::Deref(r) => of(self.targets(r)),
            // inside a global, the text may be freed by a function
            TKind::Field(o, _) | TKind::Index(o, _) | TKind::KeyAt(o, _) if global_root(o) => View::Temporary,
            TKind::Field(..) => of(self.roots(e)),
            TKind::Index(o, _) | TKind::KeyAt(o, _) => of(self.roots(o)),
            TKind::Load(Place::Local(l)) => match self.locals[*l].1 {
                Type::Str => self.views.get(l).cloned().unwrap_or(View::Static),
                // a `String`, or a `String?` that was checked
                _ => View::Of(HashSet::from([Path::whole(*l)])),
            },
            TKind::Load(Place::Global(g)) if self.volatile.contains(g) => View::Temporary,
            TKind::Ternary(_, a, b) => self.view(a).join(self.view(b)),
            // a global `str` is static, and so is the `str` that a function returns (`result`)
            TKind::Load(Place::Global(_)) | TKind::Str(_) => View::Static,
            // checked where the block gives it: only text written in the program stays a `str`
            TKind::Block(..) if e.ty == Type::Str => View::Static,
            TKind::Call(..) | TKind::CallValue(..) | TKind::Extern(..) | TKind::Try(..) => View::Static,
            // what a task returned
            TKind::Recv(_) => View::Static,
            // a new kind of expression is refused until it is listed here
            _ => View::Temporary,
        }
    }

    /// A value that refers to nothing, such as a number: what it borrowed ends with it, but not what the statement
    /// borrowed before.
    fn plain(&mut self, e: &mut TExpr) -> R<()> {
        let before = (self.borrowed.clone(), self.borrowed_mut.clone());
        self.expr(e, Mode::Borrow)?;
        (self.borrowed, self.borrowed_mut) = before;
        Ok(())
    }

    /// The arguments of a call, from left to right. The address of a variable reads nothing until the call begins: in
    /// `self.add(self.name.len())`, `self` is only borrowed after the numbers that come after it.
    fn arguments(&mut self, args: &mut [TExpr], params: &[Type]) -> R<()> {
        let number = |t: Type| t.is_number() || t == Type::Bool;
        let mut waiting: Vec<usize> = Vec::new();
        for i in 0..args.len().min(params.len()) {
            let variable = matches!(args[i].kind, TKind::AddrOf(Place::Local(_)) | TKind::Load(Place::Local(_)));
            if variable && matches!(params[i], Type::Ref(true, _)) {
                waiting.push(i);
                continue;
            }
            if number(params[i]) && number(args[i].ty) {
                self.plain(&mut args[i])?;
                continue;
            }
            for w in waiting.drain(..) {
                self.expr(&mut args[w], Mode::Borrow)?;
            }
            self.expr(&mut args[i], if params[i].is_owned() { Mode::Consume } else { Mode::Borrow })?;
        }
        for w in waiting {
            self.expr(&mut args[w], Mode::Borrow)?;
        }
        Ok(())
    }

    /// Pointer or reference being followed: does not create a new borrow.
    fn through(&mut self, p: &mut TExpr) -> R<()> {
        match p.kind {
            TKind::Load(Place::Local(l)) => self.alive(l, p.span),
            _ => self.expr(p, Mode::Borrow),
        }
    }

    fn alive(&self, l: usize, span: Span) -> R<()> {
        match self.state.moved.get(&l) {
            None => Ok(()),
            Some(&at) => {
                // moved further down, or right here: only a loop and a `defer` get back to this point
                let when = match at.start >= span.start {
                    true if self.loops.is_empty() => ", before this 'defer' runs",
                    true => ", in an earlier iteration",
                    false => "",
                };
                let copy = if self.locals[l].1 == Type::String { "; copy it there with String(...)" } else { "" };
                Err(Diagnostic::new(format!("use of moved value '{}'", self.name(l)), span)
                    .with_note_at(format!("moved at line {{line}}{when}{copy}"), at))
            }
        }
    }

    fn conflict(&self, what: &str, l: usize, span: Span) -> Diagnostic {
        Diagnostic::new(format!("cannot {what} '{}' while it is borrowed", self.name(l)), span)
    }

    fn expr(&mut self, e: &mut TExpr, mode: Mode) -> R<()> {
        let span = e.span;
        let consume = mode == Mode::Consume && e.ty.is_owned();
        match &mut e.kind {
            TKind::Load(Place::Local(l)) | TKind::Move(Place::Local(l)) => {
                let l = *l;
                let whole = Path::whole(l);
                self.alive(l, span)?;
                if let Some(r) = self.exclusive(&whole) {
                    return Err(Diagnostic::new(
                        format!("cannot use '{}' while '{}' holds a '&mut' to it", self.name(l), self.name(r)),
                        span,
                    ));
                }
                // passing a reference on borrows it, and what it points to
                if let Type::Ref(mutable, _) = e.ty {
                    // whoever receives `&mut` may change the target: nothing may be viewing it through this one
                    if mutable && self.viewer(&whole).is_some() {
                        return Err(self.conflict("borrow as '&mut'", l, span));
                    }
                    let mut all = self.refs.get(&l).map(|x| x.owners.clone()).unwrap_or_default();
                    all.insert(whole);
                    for x in all {
                        if meets(&self.borrowed_mut, &x) || (mutable && meets(&self.borrowed, &x)) {
                            return Err(self.conflict("borrow", x.root, span));
                        }
                        if mutable {
                            self.borrowed_mut.insert(x);
                        } else {
                            self.borrowed.insert(x);
                        }
                    }
                    return Ok(());
                }
                if meets(&self.borrowed_mut, &whole) && self.locals[l].1.is_owned() {
                    return Err(self.conflict("use", l, span));
                }
                if consume {
                    if let Some(v) = self.viewer(&Path::whole(l)) {
                        return Err(Diagnostic::new(
                            format!("cannot move '{}' while '{}' borrows it", self.name(l), self.name(v)),
                            span,
                        ));
                    }
                    if meets(&self.borrowed, &whole) || meets(&self.borrowed_mut, &whole) {
                        return Err(Diagnostic::new(
                            format!("cannot move '{}' while the same statement still uses it", self.name(l)),
                            span,
                        ));
                    }
                    self.state.moved.insert(l, span);
                    e.kind = TKind::Move(Place::Local(l));
                } else if self.locals[l].1.is_owned() {
                    self.borrowed.insert(whole);
                } else if let Some(View::Of(owners)) = self.views.get(&l) {
                    self.borrowed.extend(owners.iter().cloned());
                }
            }
            TKind::Load(Place::Global(g)) => {
                if consume && self.constants.contains(g) {
                    // who reads it receives a copy
                    let read = TExpr { kind: TKind::Load(Place::Global(*g)), ty: e.ty, span };
                    e.kind = TKind::Convert(Box::new(read));
                    return Ok(());
                }
                if consume {
                    return Err(Diagnostic::new("cannot move out of a variable that functions use", span)
                        .with_note("copy it with String(...)"));
                }
                // a function may replace the global while we read it: use a copy
                if self.volatile.contains(g) && e.ty.is_text() {
                    let load = TExpr { kind: TKind::Load(Place::Global(*g)), ty: Type::String, span };
                    *e = TExpr { kind: TKind::Convert(Box::new(load)), ty: Type::String, span };
                }
            }
            TKind::Move(Place::Global(_)) => unreachable!("globals are never moved"),
            TKind::AddrOf(Place::Local(l)) => {
                let l = *l;
                let whole = Path::whole(l);
                self.alive(l, span)?;
                match e.ty {
                    Type::Ref(true, _) => {
                        if self.viewer(&whole).is_some() || meets(&self.borrowed, &whole) || meets(&self.borrowed_mut, &whole) {
                            return Err(self.conflict("borrow as '&mut'", l, span));
                        }
                        self.borrowed_mut.insert(whole);
                    }
                    Type::Ref(false, _) => {
                        if self.exclusive(&whole).is_some() || meets(&self.borrowed_mut, &whole) {
                            return Err(self.conflict("borrow", l, span));
                        }
                        self.borrowed.insert(whole);
                    }
                    // converted to a pointer: no longer checked
                    _ => {}
                }
            }
            TKind::AddrOf(Place::Global(_)) => unreachable!("globals are never referenced"),
            TKind::Deref(p) => {
                if consume {
                    return Err(Diagnostic::new("cannot move a 'String' out of a reference", span)
                        .with_note("copy it with String(*r)"));
                }
                if let (TKind::Load(Place::Local(r)), Type::String | Type::Str) = (&p.kind, e.ty) {
                    let whole = Path::whole(*r);
                    if meets(&self.borrowed_mut, &whole) {
                        return Err(self.conflict("use", whole.root, span));
                    }
                    self.borrowed.insert(whole);
                }
                self.through(p)?;
            }
            TKind::Field(o, f) => {
                let places = field(self.roots(o)?, *f);
                let o = o.clone();
                // text inside a global is read as a copy
                if global_root(&o) && e.ty.is_text() && !consume {
                    let ty = Type::String;
                    let part = TExpr { kind: std::mem::replace(&mut e.kind, TKind::Bool(false)), ty, span };
                    self.part(&o, places, ty, false, span)?;
                    e.kind = TKind::Convert(Box::new(part));
                    e.ty = ty;
                } else {
                    self.part(&o, places, e.ty, consume, span)?;
                }
            }
            TKind::Index(o, i) => {
                self.expr(i, Mode::Borrow)?;
                let places = self.roots(o)?;
                let o = o.clone();
                if global_root(&o) && e.ty.is_text() && !consume {
                    let ty = Type::String;
                    let part = TExpr { kind: std::mem::replace(&mut e.kind, TKind::Bool(false)), ty, span };
                    self.part(&o, places, ty, false, span)?;
                    e.kind = TKind::Convert(Box::new(part));
                    e.ty = ty;
                } else {
                    self.part(&o, places, e.ty, consume, span)?;
                }
            }
            TKind::FieldAddr(o, f) => {
                let places = field(self.roots(o)?, *f);
                self.part_address(o, places, e.ty, span)?
            }
            TKind::IndexAddr(o, i) => {
                self.expr(i, Mode::Borrow)?;
                let places = self.roots(o)?;
                self.part_address(o, places, e.ty, span)?;
            }
            TKind::TempRef(v) => self.expr(v, Mode::Borrow)?,
            TKind::Bind(local, v, body) => {
                self.expr(v, Mode::Consume)?;
                self.state.moved.remove(local);
                self.expr(body, mode)?;
                self.borrowed.retain(|p| p.root != *local);
                self.borrowed_mut.retain(|p| p.root != *local);
            }
            TKind::Block(body, value) => {
                // what the expression around it already borrows stays borrowed in its statements
                let outer = (std::mem::take(&mut self.borrowed), std::mem::take(&mut self.borrowed_mut));
                let keys = [usize::MAX - 2 * *value, usize::MAX - 2 * *value - 1];
                self.refs.insert(keys[0], Loan { owners: outer.0.clone(), mutable: false });
                self.refs.insert(keys[1], Loan { owners: outer.1.clone(), mutable: true });
                self.stmts(body)?;
                keys.iter().for_each(|k| drop(self.refs.remove(k)));
                (self.borrowed, self.borrowed_mut) = outer;
            }
            TKind::Nil => {}
            // a list, map or struct goes inside: it is moved as in any other place
            TKind::ToAny(a) => {
                let moves = a.ty.inner().is_compound();
                self.expr(a, if moves { Mode::Consume } else { Mode::Borrow })?;
            }
            TKind::FromAny(a, ..) | TKind::Split(a) => self.expr(a, Mode::Borrow)?,
            TKind::AnyCall(name, args) => {
                // the others only look at the value
                let keeps = matches!(*name, "set_field" | "set_index" | "pair");
                for a in args {
                    self.expr(a, if keeps && matches!(a.kind, TKind::ToAny(_)) { Mode::Consume } else { Mode::Borrow })?;
                }
            }
            TKind::Some(a) => self.expr(a, mode)?,
            // a channel goes on; a task is received once
            TKind::Recv(a) => self.expr(a, if matches!(a.ty, Type::Task(_)) { Mode::Consume } else { Mode::Borrow })?,
            TKind::Spawn(call, ..) => self.expr(call, Mode::Borrow)?,
            TKind::MakeChan(a) | TKind::Close(a) => self.expr(a, Mode::Borrow)?,
            TKind::Unwrap(a) | TKind::CloneOpt(a) | TKind::Copy(a) => self.expr(a, Mode::Borrow)?,
            TKind::Coalesce(a, b) => {
                // the result keeps whichever it chooses: both sides are moved
                let mode = if e.ty.is_compound() { Mode::Consume } else { mode };
                self.expr(a, mode)?;
                let before = self.state.clone();
                self.expr(b, mode)?;
                self.state.join(&before);
            }
            TKind::MakeError(a, code) => {
                self.expr(a, Mode::Borrow)?;
                if let Some(code) = code {
                    self.expr(code, Mode::Borrow)?;
                }
            }
            TKind::IsSome(a) | TKind::ErrorMessage(a) | TKind::ErrorCode(a) => self.expr(a, Mode::Borrow)?,
            TKind::Try(call, deferred, _) => {
                self.expr(call, Mode::Borrow)?;
                // the way out: what comes after does not see what it does
                let here = (self.state.clone(), self.views.clone(), self.refs.clone());
                let borrowed = (self.borrowed.clone(), self.borrowed_mut.clone());
                self.stmts(deferred)?;
                (self.state, self.views, self.refs) = here;
                (self.borrowed, self.borrowed_mut) = borrowed;
            }
            TKind::ListNew(items) => {
                for v in items {
                    let owned = v.ty.is_owned();
                    self.expr(v, if owned { Mode::Consume } else { Mode::Borrow })?;
                }
            }
            TKind::Push(o, v) => {
                self.change(o, None, span)?;
                let owned = v.ty.is_owned() && o.ty != Type::Bytes;
                self.expr(v, if owned { Mode::Consume } else { Mode::Borrow })?;
                self.stays(o)?;
            }
            TKind::Pop(o) => {
                self.replaceable(o, e.ty, span)?;
                self.change(o, None, span)?;
            }
            TKind::MapNew(items) => {
                for (k, v) in items {
                    self.expr(k, Mode::Borrow)?;
                    let owned = v.ty.is_owned();
                    self.expr(v, if owned { Mode::Consume } else { Mode::Borrow })?;
                }
            }
            TKind::MapGet(o, k, d) => {
                self.all(o, Type::String, span)?;
                self.expr(k, Mode::Borrow)?;
                self.expr(d, Mode::Borrow)?;
            }
            TKind::Remove(o, k) => {
                let value = match o.ty {
                    Type::Map(_, v) => *v,
                    _ => unreachable!("checked: a map"),
                };
                self.replaceable(o, value, span)?;
                self.expr(k, Mode::Borrow)?;
                self.change(o, None, span)?;
            }
            TKind::Keys(o) | TKind::Values(o) => self.all(o, Type::String, span)?,
            TKind::KeyAt(o, i) => {
                self.expr(i, Mode::Borrow)?;
                self.all(o, e.ty, span)?;
            }
            TKind::Contains(o, v) => {
                self.all(o, Type::String, span)?;
                self.expr(v, Mode::Borrow)?;
            }
            TKind::New(inits, ctor) => {
                for v in inits {
                    self.expr(v, Mode::Consume)?;
                }
                if let Some((f, args)) = ctor {
                    let params = self.signatures[*f].clone();
                    for (a, p) in args.iter_mut().zip(params.into_iter().skip(1)) {
                        self.expr(a, if p.is_owned() { Mode::Consume } else { Mode::Borrow })?;
                    }
                }
            }
            TKind::Offset(p, n) => {
                self.through(p)?;
                self.expr(n, Mode::Borrow)?;
            }
            TKind::Closure(_, kept) => {
                for v in kept {
                    let owned = v.ty.is_owned();
                    self.expr(v, if owned { Mode::Consume } else { Mode::Borrow })?;
                }
            }
            TKind::CallValue(f, args) => {
                let Type::Fn(t) = f.ty else { unreachable!("checked: a function") };
                self.expr(f, Mode::Borrow)?;
                self.arguments(args, &t.params)?;
            }
            TKind::Extern(_, args) => {
                for a in args {
                    self.expr(a, Mode::Borrow)?;
                }
            }
            TKind::Call(id, args) => {
                let params = self.signatures[*id].clone();
                let before = (self.borrowed.clone(), self.borrowed_mut.clone());
                self.arguments(args, &params)?;
                // the call is over, and its result refers to nothing that it received: what the arguments
                // borrowed ends here, but not what the statement borrowed before
                if !matches!(e.ty, Type::Ref(..) | Type::Any) {
                    (self.borrowed, self.borrowed_mut) = before;
                }
            }
            TKind::Ternary(c, a, b) => {
                // a `bool`: as with `&&`, what it borrowed is free again
                self.plain(c)?;
                // what it chooses has a single owner: whoever receives it
                let mode = if e.ty.is_compound() { Mode::Consume } else { mode };
                // borrowed on one side and temporary on the other: copy, so that the result
                // always has the same owner
                if mode == Mode::Borrow && e.ty == Type::String {
                    for side in [a.as_mut(), b.as_mut()] {
                        if is_place(side) {
                            let at = side.span;
                            let load = side.clone();
                            *side = TExpr { kind: TKind::Convert(Box::new(load)), ty: Type::String, span: at };
                        }
                    }
                }
                let before = self.state.clone();
                self.expr(a, mode)?;
                let after = std::mem::replace(&mut self.state, before);
                self.expr(b, mode)?;
                self.state.join(&after);
            }
            // each side gives a `bool`, and is over before the next begins: what it borrowed ends with it,
            // but not what the statement borrowed before
            TKind::Binary(BinOp::And | BinOp::Or, a, b) => {
                self.plain(a)?;
                self.plain(b)?;
            }
            TKind::Binary(_, a, b) | TKind::CaseEq(a, b) => {
                self.expr(a, Mode::Borrow)?;
                self.expr(b, Mode::Borrow)?;
            }
            // the cell owns the member
            TKind::Wrap(a) => {
                let owned = a.ty.is_owned();
                self.expr(a, if owned { Mode::Consume } else { Mode::Borrow })?
            }
            TKind::IsCase(a, ..) | TKind::TypeName(a) => self.expr(a, Mode::Borrow)?,
            TKind::Neg(a) | TKind::Not(a) | TKind::Convert(a) | TKind::Len(a) => self.expr(a, Mode::Borrow)?,
            TKind::Int(_) | TKind::Float(_) | TKind::Bool(_) | TKind::Str(_) | TKind::Callback(_) => {}
        }
        Ok(())
    }
}

/// Does the statement use the variable `l`?
fn mentions(s: &TStmt, l: &dyn Fn(usize) -> bool) -> bool {
    let is = |p: &Place| matches!(p, Place::Local(x) if l(*x));
    let any = |v: &[TStmt]| v.iter().any(|s| mentions(s, l));
    match s {
        TStmt::Store(p, e) | TStmt::Assign(p, e) => is(p) || uses(e, l),
        TStmt::Poke(p, v) | TStmt::SetField(p, _, v) => uses(p, l) || uses(v, l),
        TStmt::SetIndex(o, i, v) => uses(o, l) || uses(i, l) || uses(v, l),
        TStmt::Print(args) => args.iter().any(|e| uses(e, l)),
        TStmt::Expr(e) => uses(e, l),
        TStmt::If(c, a, b) => uses(c, l) || any(a) || any(b),
        TStmt::Loop { cond, body, step } => cond.iter().any(|c| uses(c, l)) || any(body) || any(step),
        TStmt::Return(e, _) => e.iter().any(|e| uses(e, l)),
        TStmt::ReturnPair(v, e, _) => v.iter().any(|v| uses(v, l)) || uses(e, l),
        TStmt::StorePair(v, e, call) => v.iter().any(is) || is(e) || uses(call, l),
        TStmt::Spawn(call) | TStmt::Discard(call) => uses(call, l),
        TStmt::Send(c, v) => uses(c, l) || uses(v, l),
        TStmt::Select { cases, default } => {
            cases.iter().any(|c| {
                let op = match &c.op {
                    TOp::Receive(ch, p) => is(p) || uses(ch, l),
                    TOp::Send(ch, v) => uses(ch, l) || uses(v, l),
                    TOp::Timeout(d) | TOp::Task(d) => uses(d, l),
                };
                op || any(&c.body)
            }) || default.as_ref().is_some_and(|b| any(b))
        }
        TStmt::Drop { .. } | TStmt::Break | TStmt::Continue => false,
    }
}

fn uses(e: &TExpr, l: &dyn Fn(usize) -> bool) -> bool {
    contains(e, &|k| matches!(k, TKind::Load(Place::Local(x)) | TKind::Move(Place::Local(x)) | TKind::AddrOf(Place::Local(x)) if l(*x)))
}

/// Is there a part of `e` that satisfies `hit`?
pub fn contains(e: &TExpr, hit: &dyn Fn(&TKind) -> bool) -> bool {
    if let TKind::Block(body, _) | TKind::Try(_, body, _) = &e.kind {
        if within(body, hit) {
            return true;
        }
    }
    hit(&e.kind) || children(e).into_iter().any(|c| contains(c, hit))
}

/// The same, in what the statements do.
fn within(body: &[TStmt], hit: &dyn Fn(&TKind) -> bool) -> bool {
    let mut found = false;
    super::cores::statements(body, &mut |part| found |= matches!(part, super::cores::Part::Expr(e) if hit(&e.kind)));
    found
}

/// The expressions directly inside this one; not those of the statements of a block.
pub fn children(e: &TExpr) -> Vec<&TExpr> {
    match &e.kind {
        TKind::Neg(a) | TKind::Not(a) | TKind::Convert(a) | TKind::Len(a) | TKind::Deref(a) => vec![a],
        TKind::ToAny(a) | TKind::FromAny(a, ..) | TKind::Split(a) => vec![a],
        TKind::Field(a, _) | TKind::FieldAddr(a, _) | TKind::Pop(a) | TKind::TempRef(a) => vec![a],
        TKind::Index(a, b) | TKind::IndexAddr(a, b) | TKind::Push(a, b) | TKind::Contains(a, b) | TKind::Bind(_, a, b) => vec![a, b],
        TKind::ListNew(v) => v.iter().collect(),
        TKind::MapNew(v) => v.iter().flat_map(|(k, a)| [k, a]).collect(),
        TKind::MapGet(a, b, c) | TKind::Ternary(a, b, c) => vec![a, b, c],
        TKind::Keys(a) | TKind::Values(a) => vec![a],
        TKind::Remove(a, b) | TKind::KeyAt(a, b) => vec![a, b],
        TKind::New(v, c) => v.iter().chain(c.iter().flat_map(|c| &c.1)).collect(),
        TKind::Binary(_, a, b) | TKind::Offset(a, b) | TKind::Coalesce(a, b) => vec![a, b],
        TKind::CallValue(f, args) => std::iter::once(&**f).chain(args).collect(),
        TKind::Call(_, args) | TKind::Extern(_, args) | TKind::Closure(_, args) | TKind::AnyCall(_, args) => args.iter().collect(),
        TKind::MakeError(a, code) => std::iter::once(a).chain(code).map(|a| a.as_ref()).collect(),
        TKind::IsSome(a) | TKind::ErrorMessage(a) | TKind::ErrorCode(a) | TKind::Try(a, ..) => vec![a],
        TKind::Some(a) | TKind::Unwrap(a) | TKind::CloneOpt(a) | TKind::Copy(a) => vec![a],
        TKind::MakeChan(a) | TKind::Recv(a) | TKind::Close(a) => vec![a],
        // the call is not made here, but by the task
        TKind::Spawn(call, ..) => children(call),
        TKind::Wrap(a) | TKind::IsCase(a, ..) | TKind::TypeName(a) => vec![a],
        TKind::CaseEq(a, b) => vec![a, b],
        TKind::Load(_) | TKind::Move(_) | TKind::AddrOf(_) => Vec::new(),
        TKind::Int(_) | TKind::Float(_) | TKind::Bool(_) | TKind::Str(_) | TKind::Callback(_) | TKind::Nil | TKind::Block(..) => Vec::new(),
    }
}

fn temporary(span: Span) -> Diagnostic {
    Diagnostic::new("a 'str' cannot outlive the temporary text it views", span)
        .with_note("declare the variable as 'String'")
}

/// A part of a value that no variable holds.
fn unnamed(span: Span) -> Diagnostic {
    Diagnostic::new("a reference cannot outlive the temporary value it points to", span)
        .with_note("bind that value to a variable first")
}
