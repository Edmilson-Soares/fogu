//! Ownership and text borrows, over the typed AST.
//!
//! Rules:
//! - a `String` has a single owner; assigning it, passing it to a `String` parameter or
//!   returning it moves it, and the source can no longer be used;
//! - a `str` is a view: static (literal) or borrowed from a `String`;
//! - while there is a view, the source `String` neither changes nor is moved;
//! - `&x` is shared (several, read-only); `&mut x` is exclusive (not even reads);
//! - a borrow lasts until the last use of the variable that holds it;
//! - `*T` pointers are not checked: they are only used in `unsafe`;
//! - there are no lifetime annotations: only static views can leave a function.
//!
//! The pass also rewrites the tree: transfers become `Move`.

use super::check::*;
use crate::diag::{Diagnostic, Span};
use std::collections::{HashMap, HashSet};

type R<T> = Result<T, Diagnostic>;

/// A part of a list, map or struct (`g[0]`, `p.items`, `g[0][1]`) that would be copied where neither the place
/// it comes from nor the one it goes to has a type that the program wrote. Fogu 0.8 shares it there, so this
/// pass never copies it: the checker makes what it belongs to an `any`, whose parts are shared, and checks the
/// program again.
#[derive(Debug, Clone, PartialEq)]
pub enum Share {
    /// A parameter without a type: (the function of the program, its position).
    Parameter(usize, usize),
    /// A `let` without a type: its name, a place after its declaration, and how the program writes the part.
    Let(String, Span, String),
}

pub enum Error {
    Refused(Diagnostic),
    Shared(Share),
}

/// The message when what a part belongs to cannot be made an `any`.
pub fn unshared(name: &str, at: Span, part: &str) -> Diagnostic {
    Diagnostic::new(
        format!("'{part}' would be copied, but Fogu 0.8 shares it, and '{name}' cannot be shared here: use {part} where it is (change {part} itself, not a variable that has it), or write {part}.clone() to copy it"),
        at,
    )
}

/// The program, as `copy_part` needs it.
struct Written<'a> {
    /// For each function: the locals whose type the program did not write.
    inferred: Vec<&'a HashSet<usize>>,
    field_names: &'a [Vec<String>],
    inferred_fields: &'a HashSet<(usize, usize)>,
    inferred_globals: &'a HashSet<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    /// Only reads the text.
    Borrow,
    /// Becomes the owner of the text.
    Consume,
}

/// What a `str` may refer to.
#[derive(Debug, Clone)]
enum View {
    Static,
    /// Borrowed: the local source `String`s (empty if it comes from the caller).
    Of(HashSet<usize>),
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
    owners: HashSet<usize>,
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
    borrowed_mut: HashSet<usize>,
    /// Variables borrowed in the current statement.
    borrowed: HashSet<usize>,
    state: State,
    loops: Vec<Loop>,
    /// Inside what `fg` starts or `<-` sends: what is moved there goes to another task.
    sending: bool,
    /// The call that `fg` starts is next: its arguments go to the other task. The arguments of any other
    /// call are used here, and only its result is sent (`out <- reader(m.p, c)`).
    spawned: bool,
    /// Where values were moved to another task: they cannot be shared with it.
    sent: HashSet<Span>,
    written: &'a Written<'a>,
    /// The locals of this function whose type the program did not write.
    inferred: &'a HashSet<usize>,
    written_ret: bool,
    origin: Option<usize>,
    params: usize,
    /// Whether the place that what is moved now goes to has a type that the program wrote. Each statement
    /// starts with `None`, and each place that a value goes to (`into`, `send`) says it: a part that would be
    /// copied where nothing said it is not copied.
    dest: Option<bool>,
    /// Why the function was not accepted, when the checker can make it so.
    share: Option<Share>,
}

pub fn check(p: &mut TProgram) -> Result<(), Error> {
    let signatures: Vec<Vec<Type>> = p.functions.iter().map(|f| f.params.clone()).collect();
    let inferred: Vec<HashSet<usize>> = p.functions.iter().map(|f| f.inferred.clone()).collect();
    let (field_names, inferred_fields, inferred_globals) = (p.field_names.clone(), p.inferred_fields.clone(), p.inferred_globals.clone());
    let written = Written { inferred: inferred.iter().collect(), field_names: &field_names, inferred_fields: &inferred_fields, inferred_globals: &inferred_globals };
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
            state: State::default(),
            loops: Vec::new(),
            sending: false,
            spawned: false,
            sent: HashSet::new(),
            written: &written,
            inferred: &f.inferred,
            written_ret: f.written_ret,
            origin: f.origin,
            params: f.params.len(),
            dest: None,
            share: None,
        };
        if let Err(e) = c.stmts(&mut f.body) {
            return Err(match c.share {
                Some(s) => Error::Shared(s),
                None => Error::Refused(e),
            });
        }
    }
    // a copy that is changed and then ends unread
    super::lost::check(p).map_err(Error::Refused)
}

impl Func<'_> {
    fn name(&self, local: usize) -> &str {
        &self.locals[local].0
    }

    /// Variable (view or reference) that still borrows from `local`: of several, the one declared first,
    /// so that the messages do not depend on the order of a `HashMap`.
    fn viewer(&self, local: usize) -> Option<usize> {
        let view = self.views.iter().filter(|(_, v)| matches!(v, View::Of(o) if o.contains(&local))).map(|(k, _)| *k).min();
        view.or_else(|| self.refs.iter().filter(|(_, l)| l.owners.contains(&local)).map(|(k, _)| *k).min())
    }

    /// The reference through which `obj` is reached, if any, and what it borrows.
    /// Its own borrows do not prevent access made through it.
    fn through_ref(&self, obj: &TExpr) -> HashSet<usize> {
        match &obj.kind {
            TKind::Deref(r) => self.targets(r).unwrap_or_default(),
            TKind::Field(o, _) | TKind::Index(o, _) => self.through_ref(o),
            _ => HashSet::new(),
        }
    }

    /// A borrow of `local` that is not in `own`; `only_mut` looks only at `&mut`.
    fn foreign(&self, local: usize, own: &HashSet<usize>, only_mut: bool) -> Option<usize> {
        let views = self.views.iter().filter(|_| !only_mut);
        let views = views.filter(|(_, v)| matches!(v, View::Of(o) if o.contains(&local))).map(|(k, _)| *k);
        let refs = self.refs.iter().filter(|(_, l)| (!only_mut || l.mutable) && l.owners.contains(&local)).map(|(k, _)| *k);
        // a view goes before a reference, as it always did; of several, the one declared first
        let view = views.filter(|v| !own.contains(v)).min();
        view.or_else(|| refs.filter(|v| !own.contains(v)).min())
    }

    /// `&mut` reference that still borrows from `local`.
    fn exclusive(&self, local: usize) -> Option<usize> {
        self.refs.iter().filter(|(_, l)| l.mutable && l.owners.contains(&local)).map(|(k, _)| *k).min()
    }

    /// Targets of an expression of reference type. What is not listed here is refused: without its
    /// targets, nothing would keep them alive.
    fn targets(&self, e: &TExpr) -> R<HashSet<usize>> {
        Ok(match &e.kind {
            TKind::AddrOf(Place::Local(l)) => HashSet::from([*l]),
            TKind::Load(Place::Local(r)) => {
                let mut o = self.refs.get(r).map(|l| l.owners.clone()).unwrap_or_default();
                o.insert(*r);
                o
            }
            TKind::FieldAddr(o, _) | TKind::IndexAddr(o, _) => self.roots(o)?,
            _ => return Err(unnamed(e.span)),
        })
    }

    /// Variables that the object `e` depends on.
    fn roots(&self, e: &TExpr) -> R<HashSet<usize>> {
        Ok(match &e.kind {
            TKind::Load(Place::Local(l)) | TKind::Move(Place::Local(l)) => HashSet::from([*l]),
            TKind::Load(Place::Global(_)) => HashSet::new(),
            TKind::Field(o, _) | TKind::Index(o, _) => self.roots(o)?,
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

    /// The object `obj` is about to change: nothing may be viewing it.
    fn change(&mut self, obj: &TExpr, span: Span) -> R<()> {
        let roots = self.roots(obj)?;
        for l in in_order(&roots) {
            self.alive(l, span)?;
            if let Some(v) = self.foreign(l, &self.through_ref(obj), false) {
                return Err(Diagnostic::new(
                    format!("cannot change '{}' while '{}' borrows it", self.name(l), self.name(v)),
                    span,
                ));
            }
            if self.borrowed.contains(&l) || self.borrowed_mut.contains(&l) {
                return Err(self.conflict("change", l, span));
            }
        }
        // an inner object cannot be removed while it is being changed
        if !matches!(obj.kind, TKind::Load(_) | TKind::Deref(_)) {
            self.borrowed.extend(roots);
        }
        Ok(())
    }

    /// Read of a field or element of `obj`.
    fn part(&mut self, obj: &TExpr, ty: Type, consume: bool, span: Span) -> R<()> {
        if consume {
            return Err(Diagnostic::new("cannot move a value out of a field or element", span)
                .with_note("copy it: text with String(...), a list, map or struct with clone(); or borrow it with '&', or use pop()"));
        }
        let shared = ty.is_owned() || ty == Type::Str;
        for l in in_order(&self.roots(obj)?) {
            self.alive(l, span)?;
            if let Some(r) = self.foreign(l, &self.through_ref(obj), true) {
                return Err(Diagnostic::new(
                    format!("cannot use '{}' while '{}' holds a '&mut' to it", self.name(l), self.name(r)),
                    span,
                ));
            }
            if shared {
                if self.borrowed_mut.contains(&l) {
                    return Err(self.conflict("use", l, span));
                }
                self.borrowed.insert(l);
            }
        }
        Ok(())
    }

    /// A field or element that would be moved (`return self.items`, `let x = self.items`): it is a copy of it,
    /// deep, as `clone()` gives, and the field keeps its value.
    ///
    /// The one place where a part is copied without `clone()`, and only where the program wrote a type: that of
    /// the place it comes from (a field `items: list<int>`, an element of a `list<list<int>>`) or the one it
    /// goes to (a parameter `l: list<int>`, `let x: T`, a written return type). Elsewhere Fogu 0.8 shares it, and
    /// it is shared (`Share`) or refused, never copied without a word.
    fn copy_part(&mut self, obj: &TExpr, e: &mut TExpr, span: Span) -> R<()> {
        // a part that goes to another task is never copied, written or not: Fogu 0.8 shares it with the task
        if matches!(e.ty, Type::List(_) | Type::Map(..) | Type::Struct(..)) && (self.sending || (!self.written_part(e) && self.dest != Some(true))) {
            return Err(self.unshared_part(e, span));
        }
        // the copy is made at once: it does not keep what it copies borrowed for the rest of the statement
        let borrowed = self.borrowed.clone();
        self.part(obj, e.ty, false, span)?;
        self.borrowed = borrowed;
        let ty = e.ty;
        let part = TExpr { kind: std::mem::replace(&mut e.kind, TKind::Bool(false)), ty, span };
        e.kind = if ty == Type::String { TKind::Convert(Box::new(part)) } else { TKind::Copy(Box::new(part), Copied::Part) };
        Ok(())
    }

    /// Whether the program wrote the type of the place of this field or element.
    fn written_part(&self, e: &TExpr) -> bool {
        match &e.kind {
            TKind::Field(o, k) | TKind::FieldAddr(o, k) => self.written_field(o.ty, *k),
            TKind::Index(o, _) | TKind::IndexAddr(o, _) => self.written_place(o),
            _ => true,
        }
    }

    fn written_field(&self, ty: Type, k: usize) -> bool {
        match ty.inner() {
            Type::Struct(i, _) => !self.written.inferred_fields.contains(&(i as usize, k)),
            _ => true,
        }
    }

    /// Whether the program wrote the type of what `x` is (a variable, a field, an element of those).
    fn written_place(&self, x: &TExpr) -> bool {
        match &x.kind {
            TKind::Load(Place::Local(l)) | TKind::AddrOf(Place::Local(l)) | TKind::Move(Place::Local(l)) => !self.inferred.contains(l),
            TKind::Load(Place::Global(g)) | TKind::AddrOf(Place::Global(g)) | TKind::Move(Place::Global(g)) => !self.written.inferred_globals.contains(g),
            TKind::Deref(p) => self.written_place(p),
            TKind::Field(o, k) | TKind::FieldAddr(o, k) => self.written_field(o.ty, *k),
            TKind::Index(o, _) | TKind::IndexAddr(o, _) => self.written_place(o),
            _ => true,
        }
    }

    /// The variable that a part belongs to.
    fn root_of(x: &TExpr) -> Option<Place> {
        match &x.kind {
            TKind::Load(p) | TKind::AddrOf(p) | TKind::Move(p) => Some(*p),
            TKind::Deref(o) | TKind::Field(o, _) | TKind::FieldAddr(o, _) | TKind::Index(o, _) | TKind::IndexAddr(o, _) | TKind::TempRef(o) | TKind::CloneOpt(o) => Self::root_of(o),
            TKind::AnyCall("index" | "field", args) if !args.is_empty() => Self::root_of(&args[0]),
            _ => None,
        }
    }

    /// How the program writes this place, for messages.
    fn text(&self, x: &TExpr) -> String {
        match &x.kind {
            TKind::Load(Place::Local(l)) | TKind::AddrOf(Place::Local(l)) | TKind::Move(Place::Local(l)) => self.name(*l).to_string(),
            TKind::Deref(o) | TKind::TempRef(o) => self.text(o),
            TKind::Field(o, k) | TKind::FieldAddr(o, k) => match o.ty.inner() {
                Type::Struct(i, _) => format!("{}.{}", self.text(o), self.written.field_names[i as usize][*k]),
                _ => self.text(o),
            },
            TKind::Index(o, i) | TKind::IndexAddr(o, i) => {
                let at = match &i.kind {
                    TKind::Int(n) => n.to_string(),
                    TKind::Str(t) => format!("{t:?}"),
                    TKind::Load(Place::Local(l)) => self.name(*l).to_string(),
                    _ => "...".to_string(),
                };
                format!("{}[{at}]", self.text(o))
            }
            TKind::CloneOpt(o) => self.text(o),
            TKind::AnyCall("field", args) if args.len() == 2 => match &args[1].kind {
                TKind::Str(k) => format!("{}.{k}", self.text(&args[0])),
                _ => self.text(&args[0]),
            },
            TKind::AnyCall("index", args) if args.len() == 2 => {
                let at = match &args[1].kind {
                    TKind::ToAny(i) => match &i.kind {
                        TKind::Int(n) => n.to_string(),
                        TKind::Str(t) => format!("{t:?}"),
                        TKind::Load(Place::Local(l)) => self.name(*l).to_string(),
                        _ => "...".to_string(),
                    },
                    TKind::Str(t) => format!("{t:?}"),
                    _ => "...".to_string(),
                };
                format!("{}[{at}]", self.text(&args[0]))
            }
            _ => "the value".to_string(),
        }
    }

    /// A part that `copy_part` may not copy: shared, if what it belongs to can be an `any`, or refused.
    fn unshared_part(&mut self, e: &TExpr, span: Span) -> Diagnostic {
        let text = self.text(e);
        let root = Self::root_of(e);
        let name = match root {
            Some(Place::Local(l)) => self.name(l).to_string(),
            _ => "the top-level variable".to_string(),
        };
        if self.sending {
            return Diagnostic::new(
                format!("another task cannot get a part of '{name}': Fogu 0.8 shares '{text}' with it, and it would get a copy here; send {text}.clone() to send a copy (what the other task changes in it is not seen here), or send what the task needs to find it"),
                span,
            );
        }
        match root {
            Some(Place::Local(l)) if self.inferred.contains(&l) && l < self.params && self.origin.is_some() => {
                self.share = Some(Share::Parameter(self.origin.unwrap(), l));
            }
            Some(Place::Local(l)) if self.inferred.contains(&l) => {
                self.share = Some(Share::Let(name.clone(), span, text.clone()));
            }
            _ => {}
        }
        Diagnostic::new(
            format!("'{text}' would be copied, but neither its place nor where it goes has a type that the program wrote, and Fogu 0.8 shares it: use {text} where it is (change {text} itself, not a variable that has it), or write {text}.clone() to copy it"),
            span,
        )
    }

    /// `expr`, for a value that goes to a place whose type the program wrote, or not.
    fn into(&mut self, written: bool, e: &mut TExpr, mode: Mode) -> R<()> {
        let outer = std::mem::replace(&mut self.dest, Some(written));
        let r = self.expr(e, mode);
        self.dest = outer;
        r
    }

    /// What goes to another task: the value of `<-` and of a `case c <- v` of `select`, and the call that `fg`
    /// starts. The one way into another task: a part of a list, map or struct is refused there (`copy_part`).
    fn send(&mut self, e: &mut TExpr, mode: Mode, spawned: bool) -> R<()> {
        let outer = (std::mem::replace(&mut self.sending, true), std::mem::replace(&mut self.dest, Some(false)));
        self.spawned = spawned;
        let r = self.expr(e, mode);
        self.spawned = false;
        (self.sending, self.dest) = outer;
        r
    }

    /// The arguments of a call: they go to another task only for the call that `fg` starts.
    fn arguments(&mut self, args: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        let task = std::mem::replace(&mut self.spawned, false);
        let outer = self.sending;
        self.sending &= task;
        let r = args(self);
        self.sending = outer;
        r
    }

    fn written_local(&self, p: Place) -> bool {
        match p {
            Place::Local(l) => !self.inferred.contains(&l),
            Place::Global(g) => !self.written.inferred_globals.contains(&g),
        }
    }

    /// Address of a field or element of `obj`.
    fn part_address(&mut self, obj: &TExpr, ty: Type, span: Span) -> R<()> {
        let mutable = matches!(ty, Type::Ref(true, _));
        let own = self.through_ref(obj);
        for l in in_order(&self.roots(obj)?) {
            self.alive(l, span)?;
            if self.borrowed_mut.contains(&l) || (mutable && self.borrowed.contains(&l)) {
                return Err(self.conflict("borrow", l, span));
            }
            if self.foreign(l, &own, !mutable).is_some() {
                return Err(self.conflict("borrow", l, span));
            }
            if mutable {
                self.borrowed_mut.insert(l);
            } else {
                self.borrowed.insert(l);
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
        // a borrow declared in this block ends after its last use: the last statement that mentions
        // each variable, found once (`stmt` only changes the statement it checks)
        let mut last: HashMap<usize, usize> = HashMap::new();
        if stmts.iter().any(|s| matches!(s, TStmt::Store(Place::Local(_), _))) {
            for (j, s) in stmts.iter().enumerate() {
                mentioned(s, &mut |l| {
                    last.insert(l, j);
                });
            }
        }
        let mut declared = Vec::new();
        for i in 0..stmts.len() {
            if let TStmt::Store(Place::Local(l), _) = &stmts[i] {
                declared.push(*l);
            }
            self.stmt(&mut stmts[i])?;
            declared.retain(|&l| {
                let used = last.get(&l).is_some_and(|&j| j > i);
                if !used {
                    self.views.remove(&l);
                    self.refs.remove(&l);
                }
                used
            });
        }
        Ok(())
    }

    fn stmt(&mut self, s: &mut TStmt) -> R<()> {
        self.borrowed.clear();
        self.borrowed_mut.clear();
        self.dest = None;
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
                        let written = self.written_local(*place);
                        self.into(written, e, Mode::Consume)?;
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
                    if let Some(v) = self.viewer(l) {
                        return Err(Diagnostic::new(
                            format!("cannot assign to '{}' while '{}' borrows it", self.name(l), self.name(v)),
                            e.span,
                        ));
                    }
                }
                if target.is_owned() {
                    let written = self.written_local(*place);
                    self.into(written, e, Mode::Consume)?;
                    if let Place::Local(l) = *place {
                        if let Some(v) = self.viewer(l) {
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
                let written = self.written_place(ptr);
                self.into(written, value, if to_string { Mode::Consume } else { Mode::Borrow })?;
                if let TKind::Load(Place::Local(r)) = ptr.kind {
                    if let Some(v) = self.viewer(r) {
                        return Err(Diagnostic::new(
                            format!("cannot assign through '{}' while '{}' borrows it", self.name(r), self.name(v)),
                            value.span,
                        ));
                    }
                }
                self.through(ptr)?;
            }
            TStmt::SetField(obj, k, value) => {
                self.replaceable(obj, value.ty, value.span)?;
                self.change(obj, value.span)?;
                let owned = value.ty.is_owned();
                let written = self.written_field(obj.ty, *k);
                self.into(written, value, if owned { Mode::Consume } else { Mode::Borrow })?;
            }
            TStmt::SetIndex(obj, index, value) => {
                self.replaceable(obj, value.ty, value.span)?;
                self.change(obj, value.span)?;
                self.expr(index, Mode::Borrow)?;
                let owned = value.ty.is_owned();
                let written = self.written_place(obj);
                self.into(written, value, if owned { Mode::Consume } else { Mode::Borrow })?;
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
                self.stmts(a)?;
                let after = std::mem::replace(&mut self.state, before);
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
            TStmt::Spawn(call) => self.send(call, Mode::Borrow, true)?,
            TStmt::Send(channel, value) => {
                self.expr(channel, Mode::Borrow)?;
                self.send(value, Mode::Consume, false)?;
            }
            TStmt::Select { cases, default } => {
                // the channels and the values to send are evaluated before waiting
                for case in cases.iter_mut() {
                    match &mut case.op {
                        TOp::Receive(c, _) => self.expr(c, Mode::Borrow)?,
                        TOp::Send(c, v) => {
                            self.expr(c, Mode::Borrow)?;
                            self.send(v, Mode::Consume, false)?;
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
            return self.into(self.written_ret, e, Mode::Consume);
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
            TKind::AnyCall("typeof", _) => return View::Static,
            // what comes out of an `any` is a copy
            TKind::AnyCall(..) | TKind::FromAny(..) | TKind::ToAny(_) | TKind::Split(_) => return View::Temporary,
            _ => {}
        }
        if e.ty == Type::String && !is_place(e) {
            return View::Temporary;
        }
        let of = |owners: R<HashSet<usize>>| owners.map_or(View::Temporary, View::Of);
        match &e.kind {
            TKind::ErrorMessage(o) if is_place(o) => of(self.roots(o)),
            // view of the text behind a reference: borrows the reference and its targets
            TKind::Deref(r) => of(self.targets(r)),
            // inside a global, the text may be freed by a function
            TKind::Field(o, _) | TKind::Index(o, _) | TKind::KeyAt(o, _) if global_root(o) => View::Temporary,
            TKind::Field(o, _) | TKind::Index(o, _) | TKind::KeyAt(o, _) => of(self.roots(o)),
            TKind::Load(Place::Local(l)) => match self.locals[*l].1 {
                Type::Str => self.views.get(l).cloned().unwrap_or(View::Static),
                // a `String`, or a `String?` that was checked
                _ => View::Of(HashSet::from([*l])),
            },
            TKind::Load(Place::Global(g)) if self.volatile.contains(g) => View::Temporary,
            TKind::Ternary(_, a, b) => self.view(a).join(self.view(b)),
            // a global `str` is static, and so is the `str` that a function returns (`result`)
            TKind::Load(Place::Global(_)) | TKind::Str(_) => View::Static,
            TKind::Call(..) | TKind::CallValue(..) | TKind::Extern(..) | TKind::Try(..) => View::Static,
            // a new kind of expression is refused until it is listed here
            _ => View::Temporary,
        }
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
                // moved further down, or right here: only a loop gets back to this point
                let when = if at.start >= span.start { ", in an earlier iteration" } else { "" };
                let copy = if self.locals[l].1 == Type::String { "; copy it there with String(...)" } else { "" };
                // a value that another task has cannot be shared with it: `checked` does not make it an `any`
                let when = if self.sent.contains(&at) { format!("{when}, to another task") } else { when.to_string() };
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
                self.alive(l, span)?;
                if let Some(r) = self.exclusive(l) {
                    return Err(Diagnostic::new(
                        format!("cannot use '{}' while '{}' holds a '&mut' to it", self.name(l), self.name(r)),
                        span,
                    ));
                }
                // passing a reference on borrows it, and what it points to
                if let Type::Ref(mutable, _) = e.ty {
                    // whoever receives `&mut` may change the target: nothing may be viewing it through this one
                    if mutable && self.viewer(l).is_some() {
                        return Err(self.conflict("borrow as '&mut'", l, span));
                    }
                    let mut all = self.refs.get(&l).map(|x| x.owners.clone()).unwrap_or_default();
                    all.insert(l);
                    for x in in_order(&all) {
                        if self.borrowed_mut.contains(&x) || (mutable && self.borrowed.contains(&x)) {
                            return Err(self.conflict("borrow", x, span));
                        }
                        if mutable {
                            self.borrowed_mut.insert(x);
                        } else {
                            self.borrowed.insert(x);
                        }
                    }
                    return Ok(());
                }
                if self.borrowed_mut.contains(&l) && self.locals[l].1.is_owned() {
                    return Err(self.conflict("use", l, span));
                }
                if consume {
                    if let Some(v) = self.viewer(l) {
                        return Err(Diagnostic::new(
                            format!("cannot move '{}' while '{}' borrows it", self.name(l), self.name(v)),
                            span,
                        ));
                    }
                    if self.borrowed.contains(&l) || self.borrowed_mut.contains(&l) {
                        return Err(Diagnostic::new(
                            format!("cannot move '{}' while the same statement still uses it", self.name(l)),
                            span,
                        ));
                    }
                    self.state.moved.insert(l, span);
                    if self.sending {
                        self.sent.insert(span);
                    }
                    e.kind = TKind::Move(Place::Local(l));
                } else if self.locals[l].1.is_owned() {
                    self.borrowed.insert(l);
                } else if let Some(View::Of(owners)) = self.views.get(&l) {
                    self.borrowed.extend(owners.iter().copied());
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
                    let note = if e.ty.is_text() {
                        "copy it with String(...)"
                    } else {
                        "copy it with clone() (a change to the copy is not seen by the functions), or borrow it with '&'"
                    };
                    return Err(Diagnostic::new("cannot move out of a variable that functions use", span).with_note(note));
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
                self.alive(l, span)?;
                match e.ty {
                    Type::Ref(true, _) => {
                        if self.viewer(l).is_some() || self.borrowed.contains(&l) || self.borrowed_mut.contains(&l) {
                            return Err(self.conflict("borrow as '&mut'", l, span));
                        }
                        self.borrowed_mut.insert(l);
                    }
                    Type::Ref(false, _) => {
                        if self.exclusive(l).is_some() || self.borrowed_mut.contains(&l) {
                            return Err(self.conflict("borrow", l, span));
                        }
                        self.borrowed.insert(l);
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
                    let r = *r;
                    if self.borrowed_mut.contains(&r) {
                        return Err(self.conflict("use", r, span));
                    }
                    self.borrowed.insert(r);
                }
                self.through(p)?;
            }
            TKind::Field(o, _) => {
                let o = o.clone();
                // text inside a global is read as a copy
                if global_root(&o) && e.ty.is_text() && !consume {
                    let ty = Type::String;
                    let part = TExpr { kind: std::mem::replace(&mut e.kind, TKind::Bool(false)), ty, span };
                    self.part(&o, ty, false, span)?;
                    e.kind = TKind::Convert(Box::new(part));
                    e.ty = ty;
                } else if consume && e.ty.is_owned() {
                    self.copy_part(&o, e, span)?;
                } else {
                    self.part(&o, e.ty, consume, span)?;
                }
            }
            TKind::Index(o, i) => {
                self.expr(i, Mode::Borrow)?;
                let o = o.clone();
                if global_root(&o) && e.ty.is_text() && !consume {
                    let ty = Type::String;
                    let part = TExpr { kind: std::mem::replace(&mut e.kind, TKind::Bool(false)), ty, span };
                    self.part(&o, ty, false, span)?;
                    e.kind = TKind::Convert(Box::new(part));
                    e.ty = ty;
                } else if consume && e.ty.is_owned() {
                    self.copy_part(&o, e, span)?;
                } else {
                    self.part(&o, e.ty, consume, span)?;
                }
            }
            TKind::FieldAddr(o, _) => self.part_address(o, e.ty, span)?,
            TKind::IndexAddr(o, i) => {
                self.expr(i, Mode::Borrow)?;
                self.part_address(o, e.ty, span)?;
            }
            TKind::TempRef(v) => self.expr(v, Mode::Borrow)?,
            TKind::Bind(local, v, body) => {
                self.expr(v, Mode::Consume)?;
                self.state.moved.remove(local);
                self.expr(body, mode)?;
                self.borrowed.remove(local);
                self.borrowed_mut.remove(local);
            }
            TKind::Nil => {}
            // a list, map or struct goes inside: it is moved as in any other place
            TKind::ToAny(a) => {
                let moves = a.ty.inner().is_compound();
                self.expr(a, if moves { mode } else { Mode::Borrow })?;
            }
            // what comes out of an `any` as a typed list, map or struct is a copy: another task cannot get it
            TKind::FromAny(a, ..) if self.sending && matches!(e.ty.inner(), Type::List(_) | Type::Map(..) | Type::Struct(..)) => {
                let text = self.text(a);
                let name = match Self::root_of(a) {
                    Some(Place::Local(l)) => self.name(l).to_string(),
                    _ => text.clone(),
                };
                return Err(Diagnostic::new(
                    format!("another task cannot get a part of '{name}': Fogu 0.8 shares '{text}' with it, and it would get a copy here; send {text}.clone() to send a copy (what the other task changes in it is not seen here), or send what the task needs to find it"),
                    span,
                ));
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
            TKind::MakeChan(a) | TKind::Recv(a) | TKind::Close(a) => self.expr(a, Mode::Borrow)?,
            TKind::Unwrap(a) | TKind::CloneOpt(a) | TKind::Copy(a, _) => self.expr(a, Mode::Borrow)?,
            TKind::Coalesce(a, b) => {
                // the result keeps whichever it chooses: both sides are moved
                let mode = if e.ty.is_compound() { Mode::Consume } else { mode };
                self.expr(a, mode)?;
                let before = self.state.clone();
                self.expr(b, mode)?;
                self.state.join(&before);
            }
            TKind::MakeError(a) | TKind::IsSome(a) | TKind::ErrorMessage(a) => self.expr(a, Mode::Borrow)?,
            TKind::Try(call, _) => self.expr(call, Mode::Borrow)?,
            TKind::ListNew(items) => {
                for v in items {
                    let owned = v.ty.is_owned();
                    self.expr(v, if owned { Mode::Consume } else { Mode::Borrow })?;
                }
            }
            TKind::Push(o, v) => {
                self.change(o, span)?;
                let owned = v.ty.is_owned() && o.ty != Type::Bytes;
                let written = self.written_place(o);
                self.into(written, v, if owned { Mode::Consume } else { Mode::Borrow })?;
            }
            TKind::Pop(o) => {
                self.replaceable(o, e.ty, span)?;
                self.change(o, span)?;
            }
            TKind::MapNew(items) => {
                for (k, v) in items {
                    self.expr(k, Mode::Borrow)?;
                    let owned = v.ty.is_owned();
                    self.expr(v, if owned { Mode::Consume } else { Mode::Borrow })?;
                }
            }
            TKind::MapGet(o, k, d) => {
                self.part(o, Type::String, false, span)?;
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
                self.change(o, span)?;
            }
            TKind::Keys(o) | TKind::Values(o) => self.part(o, Type::String, false, span)?,
            TKind::KeyAt(o, i) => {
                self.expr(i, Mode::Borrow)?;
                self.part(o, e.ty, false, span)?;
            }
            TKind::Contains(o, v) => {
                self.part(o, Type::String, false, span)?;
                self.expr(v, Mode::Borrow)?;
            }
            TKind::New(inits, ctor) => {
                for (k, v) in inits.iter_mut().enumerate() {
                    let written = self.written_field(e.ty, k);
                    self.into(written, v, Mode::Consume)?;
                }
                if let Some((f, args)) = ctor {
                    let params = self.signatures[*f].clone();
                    let inferred = self.written.inferred[*f];
                    for (k, (a, p)) in args.iter_mut().zip(params.into_iter().skip(1)).enumerate() {
                        self.into(!inferred.contains(&(k + 1)), a, if p.is_owned() { Mode::Consume } else { Mode::Borrow })?;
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
                let task = std::mem::replace(&mut self.spawned, false);
                self.expr(f, Mode::Borrow)?;
                self.spawned = task;
                self.arguments(|c| {
                    for (a, p) in args.iter_mut().zip(&t.params) {
                        c.expr(a, if p.is_owned() { Mode::Consume } else { Mode::Borrow })?;
                    }
                    Ok(())
                })?;
            }
            TKind::Extern(_, args) => {
                self.arguments(|c| {
                    for a in args {
                        c.expr(a, Mode::Borrow)?;
                    }
                    Ok(())
                })?;
            }
            TKind::Call(id, args) => {
                let params = self.signatures[*id].clone();
                let inferred = self.written.inferred[*id];
                // the references last (`a.set(a.name)`: the copy of the field is made before the call, and
                // only then is `a` lent to it); a view or a move of what a reference takes is still refused
                let (refs, values): (Vec<_>, Vec<_>) = args.iter_mut().zip(params).enumerate().partition(|(_, (_, p))| matches!(p, Type::Ref(..)));
                self.arguments(|c| {
                    for (k, (a, p)) in values.into_iter().chain(refs) {
                        c.into(!inferred.contains(&k), a, if p.is_owned() { Mode::Consume } else { Mode::Borrow })?;
                    }
                    Ok(())
                })?;
            }
            TKind::Ternary(c, a, b) => {
                self.expr(c, Mode::Borrow)?;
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
            TKind::Binary(_, a, b) => {
                self.expr(a, Mode::Borrow)?;
                self.expr(b, Mode::Borrow)?;
            }
            TKind::Neg(a) | TKind::Not(a) | TKind::Convert(a) | TKind::Len(a) => self.expr(a, Mode::Borrow)?,
            TKind::Int(_) | TKind::Float(_) | TKind::Bool(_) | TKind::Str(_) => {}
        }
        Ok(())
    }
}

/// Calls `see` with each variable that the statement uses (a variable may come more than once).
fn mentioned(s: &TStmt, see: &mut dyn FnMut(usize)) {
    let is = |p: &Place, see: &mut dyn FnMut(usize)| {
        if let Place::Local(x) = p {
            see(*x)
        }
    };
    let all = |v: &[TStmt], see: &mut dyn FnMut(usize)| v.iter().for_each(|s| mentioned(s, see));
    match s {
        TStmt::Store(p, e) | TStmt::Assign(p, e) => {
            is(p, see);
            used(e, see)
        }
        TStmt::Poke(p, v) | TStmt::SetField(p, _, v) => [p, v].into_iter().for_each(|e| used(e, see)),
        TStmt::SetIndex(o, i, v) => [o, i, v].into_iter().for_each(|e| used(e, see)),
        TStmt::Print(args) => args.iter().for_each(|e| used(e, see)),
        TStmt::Expr(e) => used(e, see),
        TStmt::If(c, a, b) => {
            used(c, see);
            all(a, see);
            all(b, see)
        }
        TStmt::Loop { cond, body, step } => {
            cond.iter().for_each(|c| used(c, see));
            all(body, see);
            all(step, see)
        }
        TStmt::Return(e, _) => e.iter().for_each(|e| used(e, see)),
        TStmt::ReturnPair(v, e, _) => {
            v.iter().for_each(|v| used(v, see));
            used(e, see)
        }
        TStmt::StorePair(v, e, call) => {
            v.iter().for_each(|p| is(p, see));
            is(e, see);
            used(call, see)
        }
        TStmt::Spawn(call) => used(call, see),
        TStmt::Send(c, v) => {
            used(c, see);
            used(v, see)
        }
        TStmt::Select { cases, default } => {
            for c in cases {
                match &c.op {
                    TOp::Receive(ch, p) => {
                        is(p, see);
                        used(ch, see)
                    }
                    TOp::Send(ch, v) => {
                        used(ch, see);
                        used(v, see)
                    }
                    TOp::Timeout(d) => used(d, see),
                }
                all(&c.body, see)
            }
            if let Some(b) = default {
                all(b, see)
            }
        }
        TStmt::Drop { .. } | TStmt::Break | TStmt::Continue => {}
    }
}

/// Calls `see` with each variable that `e` loads, moves or takes the address of.
fn used(e: &TExpr, see: &mut dyn FnMut(usize)) {
    if let TKind::Load(Place::Local(x)) | TKind::Move(Place::Local(x)) | TKind::AddrOf(Place::Local(x)) = e.kind {
        see(x)
    }
    children(e).into_iter().for_each(|c| used(c, see))
}

/// Is there a part of `e` that satisfies `hit`?
pub fn contains(e: &TExpr, hit: &dyn Fn(&TKind) -> bool) -> bool {
    hit(&e.kind) || children(e).into_iter().any(|c| contains(c, hit))
}

/// The expressions directly inside this one.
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
        TKind::MakeError(a) | TKind::IsSome(a) | TKind::ErrorMessage(a) | TKind::Try(a, _) => vec![a],
        TKind::Some(a) | TKind::Unwrap(a) | TKind::CloneOpt(a) | TKind::Copy(a, _) => vec![a],
        TKind::MakeChan(a) | TKind::Recv(a) | TKind::Close(a) => vec![a],
        TKind::Load(_) | TKind::Move(_) | TKind::AddrOf(_) => Vec::new(),
        TKind::Int(_) | TKind::Float(_) | TKind::Bool(_) | TKind::Str(_) | TKind::Nil => Vec::new(),
    }
}

/// The variables in the order they were declared: the first one found wrong is always the same.
fn in_order(set: &HashSet<usize>) -> Vec<usize> {
    let mut v: Vec<usize> = set.iter().copied().collect();
    v.sort_unstable();
    v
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
