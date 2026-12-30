//! Which tasks may run on any core (`fogu_spawn_free`): those whose functions reach nothing that the whole
//! program shares. The others stay on the first core, where only one runs at a time, so that no program
//! has a data race. When it is not certain, the task stays.

use super::check::{Place, TExpr, TKind, TOp, TProgram, TStmt, Type};
use crate::diag::Span;
use std::collections::HashSet;

/// The native functions whose state belongs to each core, or has locks. The modules with files, processes
/// and signals are not here, nor is what the program declares in C.
const FREE: &[&str] = &["fogu_bytes_", "fogu_text_", "fogu_json_", "fogu_cli_", "fogu_math_", "fogu_crypto_", "fogu_time_", "fogu_net_", "fogu_http_", "fogu_tls_", "fogu_webrtc_", "fogu_io_print", "fogu_toml_", "fogu_regex_", "fogu_log_", "fogu_csv_", "fogu_embedded_", "fogu_sync_", "fogu_any_"];

#[derive(Default)]
struct Reach {
    shared: bool,
    calls: HashSet<usize>,
    /// Types of the functions that it calls as values.
    values: HashSet<Type>,
    /// Calls a function that is in an `any`: it may be any of those of the program.
    dynamic: bool,
}

pub struct Free {
    functions: Vec<bool>,
    /// The types of function whose values may all leave.
    values: HashSet<Type>,
    /// Those that keep an `any`, which no other core may see.
    keepers: Keepers,
    /// Are there functions that come out of an `any`?
    pub dynamic: bool,
}

/// Where there may be an `any`.
struct Keepers {
    structs: Vec<Vec<Type>>,
    functions: HashSet<Type>,
    /// Functions come out of an `any`: one of any type may be one of those, which keeps it.
    dynamic: bool,
}

impl Keepers {
    /// Does a value of this type lead to an `any`? No two cores may see it at the same time.
    fn kept(&self, t: Type) -> bool {
        self.lead(t, &mut HashSet::new())
    }

    fn lead(&self, t: Type, seen: &mut HashSet<Type>) -> bool {
        match t {
            Type::Any => true,
            Type::Fn(_) => self.dynamic || self.functions.contains(&t),
            Type::Struct(i, _) => seen.insert(t) && self.structs[i as usize].iter().any(|t| self.lead(*t, seen)),
            Type::Optional(t) | Type::List(t) | Type::Array(t, _) | Type::Map(_, t) | Type::Chan(t) | Type::Ref(_, t) | Type::Ptr(_, t) => self.lead(*t, seen),
            Type::Union(members) => members.iter().any(|t| self.lead(*t, seen)),
            _ => false,
        }
    }

    /// Does a value of this type lead to a channel of values that lead to an `any`?
    fn carries(&self, t: Type, seen: &mut HashSet<Type>) -> bool {
        match t {
            Type::Chan(item) => self.kept(*item),
            Type::Struct(i, _) => seen.insert(t) && self.structs[i as usize].iter().any(|t| self.carries(*t, seen)),
            Type::Optional(t) | Type::List(t) | Type::Array(t, _) | Type::Map(_, t) => self.carries(*t, seen),
            Type::Union(members) => members.iter().any(|t| self.carries(*t, seen)),
            _ => false,
        }
    }

    fn launched(&self, call: &TExpr) -> bool {
        let f = matches!(&call.kind, TKind::CallValue(f, _) if self.kept(f.ty));
        f || matches!(&call.kind, TKind::Call(_, args) | TKind::CallValue(_, args) if args.iter().any(|a| self.kept(a.ty)))
    }
}

impl Free {
    /// Does a value of this type lead to an `any`?
    pub fn kept(&self, t: Type) -> bool {
        self.keepers.kept(t)
    }

    /// May the task of this call run on any core?
    pub fn task(&self, call: &TExpr) -> bool {
        !self.keepers.launched(call) && match &call.kind {
            TKind::Call(f, _) => self.functions[*f],
            TKind::CallValue(f, _) => self.values.contains(&f.ty),
            _ => false,
        }
    }
}

/// Has a struct that is in an `any` a field, or a method with a parameter, that is a function? The function of another
/// field, of another type, may be put there.
pub fn functions_in_classes(p: &TProgram) -> bool {
    let fields = p.classes.keys().flat_map(|id| &p.structs[*id as usize]);
    let params = p.classes.values().flat_map(|c| &c.methods).flat_map(|m| &p.functions[m.function].params);
    fields.chain(params).any(|t| has_function(*t))
}

pub fn free(p: &TProgram) -> Free {
    let mut dynamic = functions_in_classes(p);
    let bodies = || p.functions.iter().chain(std::iter::once(&p.main)).map(|f| &f.body);
    for body in bodies() {
        statements(body, &mut |part| {
            dynamic |= matches!(part, Part::Expr(TExpr { kind: TKind::FromAny(..), ty, .. }) if has_function(*ty))
                || matches!(part, Part::Expr(TExpr { kind: TKind::ToAny(e), .. }) if has_function(e.ty));
        });
    }
    let mut keepers = Keepers { structs: p.structs.clone(), functions: HashSet::new(), dynamic };
    loop {
        let more: Vec<Type> = p.closures.iter().filter(|c| !keepers.functions.contains(&c.ty) && c.kept.iter().any(|t| keepers.kept(*t))).map(|c| c.ty).collect();
        if more.is_empty() {
            break;
        }
        keepers.functions.extend(more);
    }
    let constant = constants(p, &keepers);
    let mut all: Vec<Reach> = p
        .functions
        .iter()
        .map(|f| {
            let mut r = Reach::default();
            statements(&f.body, &mut |part| reach(part, p, &constant, &keepers, &mut r));
            r
        })
        .collect();
    // until nothing changes: a function shares what those that it calls share
    loop {
        let blocked: HashSet<Type> = p.closures.iter().filter(|c| all[c.function].shared || keepers.kept(c.ty)).map(|c| c.ty).collect();
        let next: Vec<usize> = (0..all.len())
            .filter(|&i| {
                let r = &all[i];
                let values = !r.values.is_disjoint(&blocked) || ((r.dynamic || (dynamic && !r.values.is_empty())) && !blocked.is_empty());
                !r.shared && (values || r.calls.iter().any(|&c| all[c].shared))
            })
            .collect();
        if next.is_empty() {
            let values = p.closures.iter().map(|c| c.ty).filter(|t| !blocked.contains(t)).collect();
            return Free { functions: all.iter().map(|r| !r.shared).collect(), values, keepers, dynamic };
        }
        next.into_iter().for_each(|i| all[i].shared = true);
    }
}

/// May this program make a cycle of `any` values? Only then does it have the collector (docs/COLLECTOR.md). Gives the
/// first place that may make one.
///
/// What is new only leads to what was there before it, and a closure keeps the value that a variable had, not the
/// variable. So a cycle needs a write that puts, inside something that an `any` or a closure has, a value that
/// was there before the write and leads to an `any`. These writes are all here: what is not certain counts as one.
/// The operations of the runtime that write in an old value are `set_field`, `set_index` and the methods of
/// `STORING` (`runtime/any.rs`, `base/any.rs`, `base/json_any.rs`): a new one has to be added there.
pub fn cycles(p: &TProgram, free: &Free) -> Option<Span> {
    let inside = Inside::of(p);
    let mut found: Option<Span> = None;
    for body in p.functions.iter().chain(std::iter::once(&p.main)).map(|f| &f.body) {
        statements(body, &mut |part| {
            let (at, makes) = match part {
                Part::Keep(target, v) => (v.span, inside.has(target.ty) && old(v, free)),
                Part::Expr(e) => (e.span, match &e.kind {
                    TKind::Push(list, v) => inside.has(list.ty) && old(v, free),
                    TKind::AnyCall("set_field" | "set_index", args) => old(&args[2], free),
                    TKind::AnyCall("method", args) => {
                        let stores = !matches!(&args[1].kind, TKind::Str(name) if !STORING.contains(&name.as_str()));
                        stores && old(&args[2], free)
                    }
                    _ => false,
                }),
                _ => return,
            };
            if makes && found.is_none_or(|f| at.start < f.start) {
                found = Some(at);
            }
        });
    }
    found
}

/// `setText` and the others of a JSON object take any value.
const STORING: &[&str] = &["push", "unshift", "insert", "set", "setText", "setInt", "setFloat", "setBool"];

/// The types of the lists, maps and structs that keep their type inside an `any` or a closure. Nothing leads to
/// the others but variables, tasks and channels, and those are never part of a cycle that the collector frees.
struct Inside {
    structs: HashSet<u32>,
    types: HashSet<Type>,
}

impl Inside {
    fn of(p: &TProgram) -> Inside {
        let mut inside = Inside { structs: p.classes.keys().copied().collect(), types: HashSet::new() };
        let fields = p.classes.keys().flat_map(|id| &p.structs[*id as usize]);
        let given = p.classes.values().flat_map(|c| &c.methods).map(|m| &p.functions[m.function].ret);
        fields.chain(given).chain(p.closures.iter().flat_map(|c| &c.kept)).for_each(|t| inside.add(*t, p));
        inside
    }

    fn add(&mut self, t: Type, p: &TProgram) {
        match t {
            Type::Struct(i, _) => {
                if self.structs.insert(i) {
                    p.structs[i as usize].iter().for_each(|t| self.add(*t, p));
                }
                return;
            }
            Type::Optional(t) | Type::List(t) | Type::Array(t, _) | Type::Map(_, t) | Type::Fallible(t) | Type::Ref(_, t) | Type::Ptr(_, t) => self.add(*t, p),
            Type::Union(members) => members.iter().for_each(|t| self.add(*t, p)),
            _ => {}
        }
        self.types.insert(t);
    }

    /// May a value of this type, or what a reference of this type leads to, be in an `any` or in a closure?
    fn has(&self, t: Type) -> bool {
        match t {
            Type::Ref(_, t) | Type::Ptr(_, t) => self.has(*t),
            Type::Struct(i, _) => self.structs.contains(&i),
            t => self.types.contains(&t),
        }
    }
}

/// May this value lead to an `any` that is older than it?
fn old(e: &TExpr, free: &Free) -> bool {
    // two lists added make a new one with the elements of both; a number or a text is never a list
    let list = |e: &TExpr| !matches!(&e.kind, TKind::ToAny(e) if e.ty.is_text() || e.ty.is_int() || e.ty.is_float() || matches!(e.ty, Type::Bool | Type::Char | Type::Duration));
    match &e.kind {
        TKind::ToAny(e) | TKind::Some(e) => old(e, free),
        TKind::ListNew(items) => items.iter().any(|e| old(e, free)),
        TKind::MapNew(items) => items.iter().any(|(_, e)| old(e, free)),
        TKind::New(fields, None) | TKind::Closure(_, fields) => fields.iter().any(|e| old(e, free)),
        TKind::Nil => false,
        // a weak reference does not keep what it leads to
        TKind::AnyCall("negative" | "weak", _) => false,
        TKind::AnyCall("binary", args) => matches!(args[2].kind, TKind::Int(c) if c == i64::from(b'+')) && list(&args[0]) && list(&args[1]),
        _ => leads(e.ty, free),
    }
}

/// As `Free::kept`, also for the result of a call that can fail.
fn leads(t: Type, free: &Free) -> bool {
    match t {
        Type::Fallible(t) | Type::Task(t) | Type::Named(_, _, t) => leads(*t, free),
        t => free.kept(t),
    }
}

fn has_function(t: Type) -> bool {
    match t {
        Type::Fn(_) => true,
        Type::Optional(t) | Type::List(t) | Type::Array(t, _) | Type::Map(_, t) => has_function(*t),
        Type::Union(members) => members.iter().any(|t| has_function(*t)),
        _ => false,
    }
}

pub enum Part<'a> {
    Expr(&'a TExpr),
    Write(Place),
    Launch(&'a TExpr),
    /// What goes through a channel, or the channel that gives it.
    Send(&'a TExpr),
    /// What goes into something that already exists: a struct, a list, a map or what a reference leads to.
    Keep(&'a TExpr, &'a TExpr),
}

fn reach(part: Part, p: &TProgram, constant: &HashSet<usize>, keepers: &Keepers, r: &mut Reach) {
    let global = |place: &Place| matches!(place, Place::Global(g) if !constant.contains(g));
    match part {
        Part::Write(place) => r.shared |= matches!(place, Place::Global(_)),
        Part::Launch(call) => r.shared |= keepers.launched(call),
        Part::Send(value) => r.shared |= keepers.kept(value.ty),
        Part::Keep(..) => {}
        Part::Expr(e) => match &e.kind {
            TKind::Recv(_) => r.shared |= keepers.kept(e.ty),
            TKind::AnyCall("call" | "method", _) => r.dynamic = true,
            TKind::Load(place) => r.shared |= global(place),
            TKind::Move(place) | TKind::AddrOf(place) => r.shared |= matches!(place, Place::Global(_)),
            TKind::Extern(i, _) => r.shared |= !FREE.iter().any(|f| p.externs[*i].name.starts_with(f)),
            TKind::Call(f, _) | TKind::New(_, Some((f, _))) => {
                r.calls.insert(*f);
            }
            TKind::CallValue(f, _) => {
                r.values.insert(f.ty);
            }
            _ => {}
        },
    }
}

/// The globals that never change: those of `const`, which cannot change inside either, and those with a
/// simple value that only `main` writes, once and outside a loop.
fn constants(p: &TProgram, keepers: &Keepers) -> HashSet<usize> {
    let mut writes = vec![0; p.globals.len()];
    let mut count = |place: Place, by: usize| {
        if let Place::Global(g) = place {
            writes[g] += by;
        }
    };
    for f in &p.functions {
        statements(&f.body, &mut |part| match part {
            Part::Write(place) => count(place, 2),
            Part::Expr(TExpr { kind: TKind::AddrOf(place) | TKind::Move(place), .. }) => count(*place, 2),
            _ => {}
        });
    }
    fn main(body: &[TStmt], by: usize, count: &mut dyn FnMut(Place, usize)) {
        for s in body {
            if let TStmt::Loop { body, step, .. } = s {
                main(body, 2, count);
                main(step, 2, count);
                continue;
            }
            statements(std::slice::from_ref(s), &mut |part| match part {
                Part::Write(place) => count(place, by),
                Part::Expr(TExpr { kind: TKind::AddrOf(place) | TKind::Move(place), .. }) => count(*place, 2),
                _ => {}
            });
        }
    }
    main(&p.main.body, 1, &mut count);
    // the `any` of a `const` is frozen when the program runs, but not those inside a list of them, nor what
    // goes through a channel that it has: if one that carries an `any` may be in an `any`, it stays
    let mut carriers = false;
    for body in p.functions.iter().chain(std::iter::once(&p.main)).map(|f| &f.body) {
        statements(body, &mut |part| {
            carriers |= matches!(part, Part::Expr(TExpr { kind: TKind::ToAny(e), .. }) if keepers.carries(e.ty, &mut HashSet::new()));
        });
    }
    let fixed = |g: &usize| p.fixed.contains(g) && ((p.globals[*g] == Type::Any && !carriers) || !keepers.kept(p.globals[*g]));
    (0..p.globals.len()).filter(|g| fixed(g) || (writes[*g] <= 1 && !p.globals[*g].is_owned())).collect()
}

/// Every expression and every write of the statements, also of what is inside them.
pub fn statements(body: &[TStmt], see: &mut dyn FnMut(Part)) {
    for s in body {
        match s {
            TStmt::Store(p, e) | TStmt::Assign(p, e) => {
                see(Part::Write(*p));
                expression(e, see);
            }
            TStmt::Send(a, b) => {
                see(Part::Send(b));
                expression(a, see);
                expression(b, see);
            }
            TStmt::Poke(a, b) | TStmt::SetField(a, _, b) => {
                see(Part::Keep(a, b));
                expression(a, see);
                expression(b, see);
            }
            TStmt::SetIndex(a, b, c) => {
                see(Part::Keep(a, c));
                [a, b, c].into_iter().for_each(|e| expression(e, see));
            }
            TStmt::Print(args) => args.iter().for_each(|e| expression(e, see)),
            TStmt::Expr(e) | TStmt::Discard(e) => expression(e, see),
            TStmt::If(c, a, b) => {
                expression(c, see);
                statements(a, see);
                statements(b, see);
            }
            TStmt::Loop { cond, body, step } => {
                cond.iter().for_each(|e| expression(e, see));
                statements(body, see);
                statements(step, see);
            }
            TStmt::Return(e, _) => e.iter().for_each(|e| expression(e, see)),
            TStmt::ReturnPair(v, e, _) => {
                v.iter().for_each(|e| expression(e, see));
                expression(e, see);
            }
            TStmt::StorePair(v, error, call) => {
                v.iter().for_each(|p| see(Part::Write(*p)));
                see(Part::Write(*error));
                expression(call, see);
            }
            // the new task is judged by itself; here are only its arguments
            TStmt::Spawn(call) => {
                see(Part::Launch(call));
                match &call.kind {
                    TKind::Call(_, args) => args.iter().for_each(|e| expression(e, see)),
                    TKind::CallValue(f, args) => {
                        expression(f, see);
                        args.iter().for_each(|e| expression(e, see));
                    }
                    _ => expression(call, see),
                }
            }
            TStmt::Select { cases, default } => {
                for case in cases {
                    match &case.op {
                        TOp::Receive(c, p) => {
                            see(Part::Send(c));
                            see(Part::Write(*p));
                            expression(c, see);
                        }
                        TOp::Send(c, v) => {
                            see(Part::Send(v));
                            expression(c, see);
                            expression(v, see);
                        }
                        TOp::Timeout(e) | TOp::Task(e) => expression(e, see),
                    }
                    statements(&case.body, see);
                }
                default.iter().for_each(|b| statements(b, see));
            }
            TStmt::Drop { .. } | TStmt::Break | TStmt::Continue => {}
        }
    }
}

fn expression(e: &TExpr, see: &mut dyn FnMut(Part)) {
    see(Part::Expr(e));
    if let TKind::Block(body, _) | TKind::Try(_, body, _) = &e.kind {
        statements(body, see);
    }
    super::own::children(e).into_iter().for_each(|c| expression(c, see));
}
