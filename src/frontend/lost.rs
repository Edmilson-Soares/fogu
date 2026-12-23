//! A change that is lost: a copy that is changed and then ends without being read.
//!
//! Where Fogu 0.8 had one value with several names, 0.9 sometimes makes a copy: a field or element whose type
//! is written (`let l = self.items`), `let l: list<int> = a`, what comes out of an `any`, what goes into one,
//! `a ?? b`, what a getter returns (`fn all(): list<int> { return self.items }`, also through a local or another
//! getter), and every other name of such a copy (`let k = l`). A program of 0.8 that changes the copy expects
//! the change in the original. So a change of a copy must be read, on every path, before the copy ends: if it
//! is not (it ends at a `return`, when the loop ends, or a new value replaces it), the program is refused,
//! with what to write instead. The same for a copy that no variable holds (`b.all().push(1)`), and for a copy
//! given to a function that changes its parameter and does not read the change (a summary of each function,
//! to a fixed point over the calls), unless the parameter is `&mut`.
//!
//! What is a copy comes from one place, `origin`, which follows the places where the code that runs makes one
//! (`TKind::Copy` that `own::copy_part` and the checker make, `FromAny`, `ToAny`, `CloneOpt`). A `clone()` that
//! the program wrote is not one of them: the program asked for a copy.
//!
//! Over the typed tree after `own`, for each function, a control flow graph of its statements; a forward pass
//! finds which variables may hold a copy (or the value of a parameter) at each point, and a backward pass which
//! variables are surely read, on every path, after each point (anticipated use: the intersection over the
//! successors, from nothing at the end of the function). Both are bit sets over the few variables that matter,
//! and converge in a number of passes that grows with the depth of the loops, not with the size of the program.

use super::check::*;
use super::own::children;
use crate::diag::{Diagnostic, Span};
use std::collections::{HashMap, HashSet};

/// The methods of an `any` that change it.
const CHANGES: &[&str] = &["push", "pop", "remove", "insert", "clear", "sort", "reverse", "extend", "append", "set", "delete"];

pub fn check(p: &TProgram) -> Result<(), Diagnostic> {
    let all: Vec<&TFunction> = p.functions.iter().chain(std::iter::once(&p.main)).collect();
    let graphs: Vec<Graph> = all.iter().map(|f| Graph::of(&f.body)).collect();
    let mut facts = Facts { getters: HashSet::new(), lossy: HashSet::new(), changing: HashSet::new() };
    // what each function returns, and which of its parameters it changes and loses: to a fixed point, since a
    // getter may call a getter, and a function may give its parameter to one that changes it
    loop {
        let mut next = Facts { getters: HashSet::new(), lossy: HashSet::new(), changing: HashSet::new() };
        for (i, f) in all.iter().enumerate() {
            let a = Analysis::run(p, f, &graphs[i], &facts);
            if a.returns_copy && i < p.functions.len() {
                next.getters.insert(i);
            }
            for k in a.lossy_params() {
                next.lossy.insert((i, k));
            }
            for k in &a.changing {
                next.changing.insert((i, *k));
            }
        }
        // monotone: only grows
        next.getters.extend(facts.getters.iter().copied());
        next.lossy.extend(facts.lossy.iter().copied());
        next.changing.extend(facts.changing.iter().copied());
        if next.getters.len() == facts.getters.len() && next.lossy.len() == facts.lossy.len() && next.changing.len() == facts.changing.len() {
            break;
        }
        facts = next;
    }
    for (i, f) in all.iter().enumerate() {
        let a = Analysis::run(p, f, &graphs[i], &facts);
        if let Some(e) = a.error {
            return Err(e);
        }
    }
    Ok(())
}

/// What is known of every function.
struct Facts {
    /// The functions that may return a copy.
    getters: HashSet<usize>,
    /// (function, parameter): a value parameter that the function changes and does not read after the change.
    lossy: HashSet<(usize, usize)>,
    /// (function, parameter): an `any` parameter that the function changes, which the caller sees.
    changing: HashSet<(usize, usize)>,
}

impl Facts {
    /// What the argument gets is changed, and the change is lost unless the caller reads it after.
    fn changes(&self, f: usize, k: usize) -> bool {
        self.lossy.contains(&(f, k)) || self.changing.contains(&(f, k))
    }
}

/// One point of the control flow.
enum Item<'a> {
    Nothing,
    Stmt(&'a TStmt),
    /// The condition of an `if` or a loop.
    Cond(&'a TExpr),
    /// What a `select` evaluates before it waits.
    Select(&'a [TCase]),
    /// A `case x = <-c` of a `select`: `x` gets a new value.
    Receive(Place),
}

struct Node<'a> {
    item: Item<'a>,
    succ: Vec<usize>,
}

struct Graph<'a> {
    nodes: Vec<Node<'a>>,
    entry: usize,
}

impl<'a> Graph<'a> {
    fn of(body: &'a [TStmt]) -> Graph<'a> {
        let mut b = Build { nodes: vec![Node { item: Item::Nothing, succ: Vec::new() }], loops: Vec::new() };
        let entry = b.stmts(body, 0);
        Graph { nodes: b.nodes, entry }
    }
}

struct Build<'a> {
    nodes: Vec<Node<'a>>,
    /// For each loop being built: where `break` and `continue` go.
    loops: Vec<(usize, usize)>,
}

impl<'a> Build<'a> {
    fn node(&mut self, item: Item<'a>, succ: Vec<usize>) -> usize {
        self.nodes.push(Node { item, succ });
        self.nodes.len() - 1
    }

    fn stmts(&mut self, v: &'a [TStmt], mut next: usize) -> usize {
        for s in v.iter().rev() {
            next = self.stmt(s, next);
        }
        next
    }

    fn stmt(&mut self, s: &'a TStmt, next: usize) -> usize {
        match s {
            TStmt::If(c, a, b) => {
                let (a, b) = (self.stmts(a, next), self.stmts(b, next));
                self.node(Item::Cond(c), vec![a, b])
            }
            TStmt::Loop { cond, body, step } => {
                let head = self.node(Item::Nothing, Vec::new());
                let step = self.stmts(step, head);
                self.loops.push((next, step));
                let body = self.stmts(body, step);
                self.loops.pop();
                match cond {
                    Some(c) => {
                        self.nodes[head].item = Item::Cond(c);
                        self.nodes[head].succ = vec![body, next];
                    }
                    None => self.nodes[head].succ = vec![body],
                }
                head
            }
            TStmt::Break => {
                let to = self.loops.last().map_or(next, |l| l.0);
                self.node(Item::Nothing, vec![to])
            }
            TStmt::Continue => {
                let to = self.loops.last().map_or(next, |l| l.1);
                self.node(Item::Nothing, vec![to])
            }
            TStmt::Return(..) | TStmt::ReturnPair(..) => self.node(Item::Stmt(s), Vec::new()),
            TStmt::Select { cases, default } => {
                let mut succ = Vec::new();
                for c in cases {
                    let mut at = self.stmts(&c.body, next);
                    if let TOp::Receive(_, place) = c.op {
                        at = self.node(Item::Receive(place), vec![at]);
                    }
                    succ.push(at);
                }
                if let Some(d) = default {
                    succ.push(self.stmts(d, next));
                }
                self.node(Item::Select(cases), succ)
            }
            _ => self.node(Item::Stmt(s), vec![next]),
        }
    }
}

/// What a variable may hold, for this pass.
#[derive(Clone, PartialEq)]
enum Holds {
    /// A copy, and of what (as the program writes it).
    Copy(String),
    /// The value of a parameter, still.
    Param(usize),
    /// A function made here: (the function, how many values it keeps).
    Function(usize, usize),
}

type State = HashMap<usize, Holds>;

/// What one point does.
#[derive(Default)]
struct Effects {
    reads: HashSet<usize>,
    /// The variables changed, and where.
    changes: Vec<(usize, Span)>,
    /// The variables that get a new value, and the value if it is an expression.
    defs: Vec<(usize, Option<*const TExpr>)>,
    /// A copy that no variable holds, changed: where, and of what.
    temporary: Option<(Span, String)>,
    /// A copy given to a function that changes its parameter and loses the change.
    lost_argument: Option<(Span, String, String)>,
    returned: Option<*const TExpr>,
}

struct Analysis<'a> {
    p: &'a TProgram,
    f: &'a TFunction,
    facts: &'a Facts,
    returns_copy: bool,
    /// The parameters changed where the change is not read after.
    lossy: HashSet<usize>,
    /// The `any` parameters changed.
    changing: HashSet<usize>,
    error: Option<Diagnostic>,
}

impl<'a> Analysis<'a> {
    fn run(p: &'a TProgram, f: &'a TFunction, g: &Graph, facts: &'a Facts) -> Analysis<'a> {
        let mut a = Analysis { p, f, facts, returns_copy: false, lossy: HashSet::new(), changing: HashSet::new(), error: None };
        let n = g.nodes.len();
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, node) in g.nodes.iter().enumerate() {
            for &s in &node.succ {
                preds[s].push(i);
            }
        }
        // which variables are used later: what a variable holds is kept only while it is (a function of 4000
        // copies that are never used is linear: lost_linear)
        let live = liveness(g, &preds, f.locals.len());
        // forward: what each variable may hold on entry to each point
        let mut start: State = HashMap::new();
        for (k, t) in f.params.iter().enumerate() {
            if (compound(t.inner()) || *t == Type::Any) && live[g.entry].has(k) {
                start.insert(k, Holds::Param(k));
            }
        }
        let mut entry: Vec<Option<State>> = vec![None; n];
        entry[g.entry] = Some(start);
        let mut effects: Vec<Option<Effects>> = (0..n).map(|_| None).collect();
        let mut work: Vec<usize> = vec![g.entry];
        let mut queued = vec![false; n];
        queued[g.entry] = true;
        while let Some(i) = work.pop() {
            queued[i] = false;
            let state = entry[i].clone().unwrap_or_default();
            let x = a.effects(&g.nodes[i].item, &state);
            let mut out = state;
            for (l, value) in &x.defs {
                // SAFETY: the pointers are into `f`, which outlives this pass
                let held = value.and_then(|v| a.holds(unsafe { &*v }, &out));
                match held {
                    Some(h) if compound(f.locals[*l].1.inner()) || f.locals[*l].1 == Type::Any || matches!(h, Holds::Function(..)) => out.insert(*l, h),
                    _ => out.remove(l),
                };
            }
            effects[i] = Some(x);
            for &s in &g.nodes[i].succ {
                let changed = match &mut entry[s] {
                    None => {
                        entry[s] = Some(out.iter().filter(|(k, _)| live[s].has(**k)).map(|(k, v)| (*k, v.clone())).collect());
                        true
                    }
                    Some(e) => {
                        let mut changed = false;
                        for (k, v) in &out {
                            if live[s].has(*k) && !e.contains_key(k) {
                                e.insert(*k, v.clone());
                                changed = true;
                            }
                        }
                        changed
                    }
                };
                if (changed || effects[s].is_none()) && !queued[s] {
                    queued[s] = true;
                    work.push(s);
                }
            }
        }
        let effects: Vec<Effects> = effects.into_iter().map(|x| x.unwrap_or_default()).collect();
        let entry: Vec<State> = entry.into_iter().map(|e| e.unwrap_or_default()).collect();
        // what is returned, and what no variable holds
        for i in 0..n {
            if let Some(r) = effects[i].returned {
                if matches!(a.holds(unsafe { &*r }, &entry[i]), Some(Holds::Copy(_))) {
                    a.returns_copy = true;
                }
            }
            if a.error.is_none() {
                if let Some((at, what)) = &effects[i].temporary {
                    let message = if what.starts_with("what ") {
                        format!("this changes a copy of {what}, which no variable holds, so this change is lost: change the field in a method of the struct, or keep the copy in a variable and use it")
                    } else {
                        format!("this changes a copy of {what}, which no variable holds, so this change is lost: change {what} directly, or keep the copy in a variable and use it")
                    };
                    a.error = Some(Diagnostic::new(message, *at));
                } else if let Some((at, what, callee)) = &effects[i].lost_argument {
                    let fix = if what.starts_with("what the any ") {
                        format!("give the parameter the type any to share {}, as Fogu 0.8 does", plain(what))
                    } else if what.starts_with("what ") {
                        "change the field in a method of the struct, or pass a .clone() if a copy is meant".to_string()
                    } else {
                        format!("make the parameter '&mut' and pass '&mut {}', or change {} here", plain(what), plain(what))
                    };
                    a.error = Some(Diagnostic::new(
                        format!("{callee} changes its parameter, and here it gets a copy of {what}, so the change is lost: {fix}"),
                        *at,
                    ));
                }
            }
        }
        // the changes that matter: of a copy, or of a parameter
        let mut bits: HashMap<usize, usize> = HashMap::new();
        for i in 0..n {
            for (l, _) in &effects[i].changes {
                if entry[i].contains_key(l) && !bits.contains_key(l) {
                    let b = bits.len();
                    bits.insert(*l, b);
                }
            }
        }
        if bits.is_empty() {
            return a;
        }
        // the other names of these variables (`let k = l`): reading one reads them all
        let mut alias: HashMap<usize, usize> = bits.iter().map(|(l, b)| (*l, *b)).collect();
        let mut grew = true;
        while grew {
            grew = false;
            for x in &effects {
                for (l, v) in &x.defs {
                    let Some(v) = v else { continue };
                    if let TKind::Load(Place::Local(m)) | TKind::Move(Place::Local(m)) = &unsafe { &**v }.kind {
                        for (from, to) in [(*m, *l), (*l, *m)] {
                            if let Some(&b) = alias.get(&from) {
                                if !alias.contains_key(&to) {
                                    alias.insert(to, b);
                                    grew = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        let width = bits.len();
        let set = |x: &Effects, of: &dyn Fn(&Effects) -> Vec<usize>| -> Bits {
            let mut s = Bits::new(width);
            for l in of(x) {
                if let Some(&b) = alias.get(&l) {
                    s.insert(b);
                }
            }
            s
        };
        let reads: Vec<Bits> = effects.iter().map(|x| set(x, &|x| x.reads.iter().copied().collect())).collect();
        // a new value ends the old one, unless another name still has it
        let kills: Vec<Bits> = effects
            .iter()
            .map(|x| {
                let mut s = Bits::new(width);
                for (l, _) in &x.defs {
                    if let Some(&b) = alias.get(l) {
                        if alias.values().filter(|&&c| c == b).count() == 1 {
                            s.insert(b);
                        }
                    }
                }
                s
            })
            .collect();
        // backward: what is surely read after each point, on every path
        let mut after: Vec<Bits> = vec![Bits::full(width); n];
        let mut before: Vec<Bits> = vec![Bits::full(width); n];
        let mut work: Vec<usize> = (0..n).collect();
        let mut queued = vec![true; n];
        while let Some(i) = work.pop() {
            queued[i] = false;
            let mut out = if g.nodes[i].succ.is_empty() { Bits::new(width) } else { Bits::full(width) };
            for &s in &g.nodes[i].succ {
                out.and(&before[s]);
            }
            let mut inn = out.clone();
            inn.minus(&kills[i]);
            inn.or(&reads[i]);
            after[i] = out;
            if inn != before[i] {
                before[i] = inn;
                for &q in &preds[i] {
                    if !queued[q] {
                        queued[q] = true;
                        work.push(q);
                    }
                }
            }
        }
        for i in 0..n {
            for (l, at) in &effects[i].changes {
                let Some(&b) = alias.get(l) else { continue };
                if let Some(Holds::Param(k)) = entry[i].get(l) {
                    if f.params[*k] == Type::Any {
                        a.changing.insert(*k);
                        continue;
                    }
                }
                if after[i].has(b) {
                    continue;
                }
                match entry[i].get(l) {
                    Some(Holds::Copy(what)) if a.error.is_none() => {
                        a.error = Some(Diagnostic::new(message(&f.locals[*l].0, what), *at));
                    }
                    Some(Holds::Param(k)) => {
                        a.lossy.insert(*k);
                    }
                    _ => {}
                }
            }
        }
        a
    }

    fn lossy_params(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.lossy.iter().copied().filter(|k| compound(self.f.params[*k].inner())).collect();
        v.sort_unstable();
        v
    }

    /// What the value of `e` is, for this pass: the one place that says what is a copy.
    fn holds(&self, e: &TExpr, state: &State) -> Option<Holds> {
        match &e.kind {
            TKind::Copy(x, Copied::Part) => Some(Holds::Copy(self.text(x))),
            TKind::CloneOpt(x) if compound(x.ty.inner()) && (part(x) || matches!(x.kind, TKind::Load(_))) => Some(Holds::Copy(self.text(x))),
            TKind::FromAny(x, ..) if compound(e.ty.inner()) => Some(Holds::Copy(match self.holds(x, state) {
                Some(Holds::Copy(what)) => what,
                _ => format!("what the any {} has", self.text(x)),
            })),
            TKind::ToAny(x) if compound(x.ty.inner()) => match self.holds(x, state) {
                Some(Holds::Copy(what)) => Some(Holds::Copy(what)),
                _ if part(x) => Some(Holds::Copy(self.text(x))),
                _ => None,
            },
            TKind::Some(x) | TKind::Unwrap(x) | TKind::Try(x, _) => self.holds(x, state),
            TKind::Bind(l, v, body) => {
                let mut inner = state.clone();
                if let Some(h) = self.holds(v, state) {
                    inner.insert(*l, h);
                }
                self.holds(body, &inner)
            }
            TKind::Coalesce(a, b) | TKind::Ternary(_, a, b) => self.holds(a, state).or_else(|| self.holds(b, state)).filter(|h| matches!(h, Holds::Copy(_))),
            TKind::Call(id, _) if self.facts.getters.contains(id) => {
                Some(Holds::Copy(format!("what {}() returns (a copy of a field or element, where Fogu 0.8 returns the field itself)", self.p.functions[*id].name)))
            }
            TKind::Closure(id, kept) => Some(Holds::Function(*id, kept.len())),
            TKind::Load(Place::Local(m)) | TKind::Move(Place::Local(m)) => state.get(m).cloned(),
            _ => None,
        }
    }

    fn effects(&self, item: &Item, state: &State) -> Effects {
        let mut x = Effects::default();
        match item {
            Item::Nothing => {}
            Item::Cond(c) => self.read(&mut x, c, state),
            Item::Receive(Place::Local(l)) => x.defs.push((*l, None)),
            Item::Receive(_) => {}
            Item::Select(cases) => {
                for c in cases.iter() {
                    match &c.op {
                        TOp::Receive(ch, _) => self.read(&mut x, ch, state),
                        TOp::Send(ch, v) => {
                            self.read(&mut x, ch, state);
                            self.read(&mut x, v, state);
                        }
                        TOp::Timeout(d) => self.read(&mut x, d, state),
                    }
                }
            }
            Item::Stmt(s) => match s {
                TStmt::Store(p, e) | TStmt::Assign(p, e) => {
                    self.read(&mut x, e, state);
                    if let Place::Local(l) = p {
                        x.defs.push((*l, Some(e as *const TExpr)));
                    }
                }
                TStmt::SetField(o, _, v) => {
                    self.change(&mut x, o, v.span, state);
                    self.read(&mut x, v, state);
                }
                TStmt::SetIndex(o, i, v) => {
                    self.change(&mut x, o, v.span, state);
                    self.read(&mut x, i, state);
                    self.read(&mut x, v, state);
                }
                TStmt::Poke(p, v) => {
                    self.read(&mut x, p, state);
                    self.read(&mut x, v, state);
                }
                TStmt::Print(args) => args.iter().for_each(|a| self.read(&mut x, a, state)),
                TStmt::Expr(e) | TStmt::Spawn(e) => self.read(&mut x, e, state),
                TStmt::Send(c, v) => {
                    self.read(&mut x, c, state);
                    self.read(&mut x, v, state);
                }
                TStmt::StorePair(v, e, call) => {
                    self.read(&mut x, call, state);
                    // `let l, err = b.all()`: the value is what the call returns
                    if let Some(Place::Local(l)) = v {
                        x.defs.push((*l, Some(call as *const TExpr)));
                    }
                    if let Place::Local(l) = e {
                        x.defs.push((*l, None));
                    }
                }
                TStmt::Return(e, _) => {
                    if let Some(e) = e {
                        self.read(&mut x, e, state);
                        x.returned = Some(e as *const TExpr);
                    }
                }
                TStmt::ReturnPair(v, e, _) => {
                    if let Some(v) = v {
                        self.read(&mut x, v, state);
                        x.returned = Some(v as *const TExpr);
                    }
                    self.read(&mut x, e, state);
                }
                TStmt::If(..) | TStmt::Loop { .. } | TStmt::Select { .. } | TStmt::Drop { .. } | TStmt::Break | TStmt::Continue => {}
            },
        }
        // `l[0] += x`, `l.push(len(l))`: what the change reads of the variable is part of the change
        for (l, _) in &x.changes {
            x.reads.remove(l);
        }
        x
    }

    fn read(&self, x: &mut Effects, e: &TExpr, state: &State) {
        match &e.kind {
            TKind::Load(Place::Local(l)) | TKind::Move(Place::Local(l)) | TKind::AddrOf(Place::Local(l)) => {
                x.reads.insert(*l);
            }
            // `l.push(x)`: a change of `l`; what is pushed is read
            TKind::Push(o, v) | TKind::Remove(o, v) => {
                self.change(x, o, e.span, state);
                self.read(x, v, state);
            }
            TKind::Pop(o) => self.change(x, o, e.span, state),
            // a method that changes the struct, `&mut l`, or a function that changes its parameter
            TKind::Call(id, args) => {
                let params = &self.p.functions[*id].params;
                for (k, a) in args.iter().enumerate() {
                    if matches!(a.ty, Type::Ref(true, _)) && matches!(a.kind, TKind::AddrOf(_) | TKind::FieldAddr(..) | TKind::IndexAddr(..) | TKind::TempRef(_)) {
                        self.change(x, a, a.span, state);
                    } else if params.get(k).is_some() && self.facts.changes(*id, k) {
                        self.given(x, a, &self.p.functions[*id].name, state);
                    } else {
                        self.read(x, a, state);
                    }
                }
            }
            TKind::CallValue(f, args) => {
                self.read(x, f, state);
                let named = match &f.kind {
                    TKind::CloneOpt(v) => v,
                    _ => f,
                };
                let callee = match &named.kind {
                    TKind::Load(Place::Local(m)) => match state.get(m) {
                        Some(Holds::Function(id, kept)) => Some((*id, *kept)),
                        _ => None,
                    },
                    _ => None,
                };
                for (k, a) in args.iter().enumerate() {
                    match callee {
                        Some((id, kept)) if self.facts.changes(id, k + kept) => self.given(x, a, "this function", state),
                        _ => self.read(x, a, state),
                    }
                }
            }
            // `a.push(x)` of an `any`
            TKind::AnyCall("method", args) if args.len() == 3 && matches!(&args[1].kind, TKind::Str(m) if CHANGES.contains(&m.as_str())) => {
                self.change(x, &args[0], e.span, state);
                self.read(x, &args[2], state);
            }
            TKind::AnyCall("set_field" | "set_index", args) if args.len() == 3 => {
                self.change(x, &args[0], e.span, state);
                self.read(x, &args[1], state);
                self.read(x, &args[2], state);
            }
            // `b.all().push(1)`: what the hidden variable holds ends with the expression
            TKind::Bind(l, v, body) => {
                self.read(x, v, state);
                let held = self.holds(v, state);
                let mut inner = state.clone();
                match &held {
                    Some(h) => inner.insert(*l, h.clone()),
                    None => inner.remove(l),
                };
                let mut y = Effects::default();
                self.read(&mut y, body, &inner);
                if let (Some(Holds::Copy(what)), Some((_, at))) = (&held, y.changes.iter().find(|(m, _)| m == l)) {
                    if x.temporary.is_none() {
                        x.temporary = Some((*at, what.clone()));
                    }
                }
                y.changes.retain(|(m, _)| m != l);
                y.reads.remove(l);
                x.reads.extend(y.reads);
                x.changes.extend(y.changes);
                if x.temporary.is_none() {
                    x.temporary = y.temporary;
                }
                if x.lost_argument.is_none() {
                    x.lost_argument = y.lost_argument;
                }
            }
            _ => children(e).into_iter().for_each(|c| self.read(x, c, state)),
        }
    }

    /// `a` goes to a parameter that the function changes and does not read: a change of the variable, or a
    /// change of a copy that no variable holds.
    fn given(&self, x: &mut Effects, a: &TExpr, callee: &str, state: &State) {
        match &a.kind {
            TKind::Load(Place::Local(l)) | TKind::Move(Place::Local(l)) => x.changes.push((*l, a.span)),
            TKind::CloneOpt(v) if matches!(v.kind, TKind::Load(Place::Local(_))) => self.given(x, v, callee, state),
            _ => {
                if let Some(Holds::Copy(what)) = self.holds(a, state) {
                    if x.lost_argument.is_none() {
                        x.lost_argument = Some((a.span, what, callee.to_string()));
                    }
                }
                self.read(x, a, state);
            }
        }
    }

    /// `place` is changed: its root is, and the indexes are read; a copy that no variable holds is lost.
    fn change(&self, x: &mut Effects, place: &TExpr, at: Span, state: &State) {
        match root(place) {
            Some(l) => {
                x.changes.push((l, at));
                self.indexes(x, place, state);
            }
            None => {
                if let Some(Holds::Copy(what)) = self.holds(peel_place(place), state) {
                    if x.temporary.is_none() {
                        x.temporary = Some((at, what));
                    }
                }
                self.read(x, place, state);
            }
        }
    }

    fn indexes(&self, x: &mut Effects, place: &TExpr, state: &State) {
        match &place.kind {
            TKind::Field(o, _) | TKind::FieldAddr(o, _) => self.indexes(x, o, state),
            TKind::Index(o, i) | TKind::IndexAddr(o, i) => {
                self.read(x, i, state);
                self.indexes(x, o, state)
            }
            _ => {}
        }
    }

    fn text(&self, x: &TExpr) -> String {
        let f = self.f;
        match &x.kind {
            TKind::Load(Place::Local(l)) | TKind::AddrOf(Place::Local(l)) | TKind::Move(Place::Local(l)) => f.locals[*l].0.clone(),
            TKind::Deref(o) | TKind::TempRef(o) | TKind::Some(o) | TKind::Unwrap(o) | TKind::CloneOpt(o) => self.text(o),
            TKind::Field(o, k) | TKind::FieldAddr(o, k) => match o.ty.inner() {
                Type::Struct(i, _) => format!("{}.{}", self.text(o), self.p.field_names[i as usize][*k]),
                _ => self.text(o),
            },
            TKind::Index(o, i) | TKind::IndexAddr(o, i) => format!("{}[{}]", self.text(o), self.key(i)),
            TKind::AnyCall("index" | "field", args) if args.len() == 2 => format!("{}[{}]", self.text(&args[0]), self.key(&args[1])),
            TKind::Call(id, _) => format!("{}()", self.p.functions[*id].name),
            _ => "a field or element".to_string(),
        }
    }

    fn key(&self, i: &TExpr) -> String {
        match &i.kind {
            TKind::Int(n) => n.to_string(),
            TKind::Str(t) => format!("{t:?}"),
            TKind::Load(Place::Local(l)) => self.f.locals[*l].0.clone(),
            TKind::ToAny(a) | TKind::Convert(a) => self.key(a),
            _ => "...".to_string(),
        }
    }
}

/// Bits over the variables that matter.
/// The variables that each node may use before it gives them a new value, or that a later node may: a
/// backward pass over the graph (the variables of each node are what its expressions load, move or lend).
fn liveness(g: &Graph, preds: &[Vec<usize>], width: usize) -> Vec<Bits> {
    let n = g.nodes.len();
    let mut uses: Vec<Bits> = Vec::with_capacity(n);
    let mut defs: Vec<Bits> = Vec::with_capacity(n);
    for node in &g.nodes {
        let (mut u, mut d) = (Bits::new(width), Bits::new(width));
        let mut exprs: Vec<&TExpr> = Vec::new();
        match &node.item {
            Item::Nothing => {}
            Item::Cond(c) => exprs.push(c),
            Item::Receive(Place::Local(l)) => d.insert(*l),
            Item::Receive(_) => {}
            Item::Select(cases) => {
                for c in cases.iter() {
                    match &c.op {
                        TOp::Receive(ch, _) => exprs.push(ch),
                        TOp::Send(ch, v) => exprs.extend([ch, v]),
                        TOp::Timeout(t) => exprs.push(t),
                    }
                }
            }
            Item::Stmt(s) => match s {
                TStmt::Store(p, e) | TStmt::Assign(p, e) => {
                    exprs.push(e);
                    if let (Place::Local(l), TStmt::Store(..)) = (p, s) {
                        d.insert(*l);
                    }
                }
                TStmt::SetField(o, _, v) => exprs.extend([o, v]),
                TStmt::SetIndex(o, i, v) => exprs.extend([o, i, v]),
                TStmt::Poke(a, v) => exprs.extend([a, v]),
                TStmt::Print(args) => exprs.extend(args.iter()),
                TStmt::Expr(e) | TStmt::Spawn(e) => exprs.push(e),
                TStmt::Send(c, v) => exprs.extend([c, v]),
                TStmt::StorePair(_, _, call) => exprs.push(call),
                TStmt::Return(e, _) => exprs.extend(e.iter()),
                TStmt::ReturnPair(v, e, _) => {
                    exprs.extend(v.iter());
                    exprs.push(e);
                }
                TStmt::If(..) | TStmt::Loop { .. } | TStmt::Select { .. } | TStmt::Drop { .. } | TStmt::Break | TStmt::Continue => {}
            },
        }
        while let Some(e) = exprs.pop() {
            if let TKind::Load(Place::Local(l)) | TKind::Move(Place::Local(l)) | TKind::AddrOf(Place::Local(l)) = &e.kind {
                if *l < width {
                    u.insert(*l);
                }
            }
            exprs.extend(children(e));
        }
        uses.push(u);
        defs.push(d);
    }
    let mut live_in: Vec<Bits> = uses.clone();
    let mut work: Vec<usize> = (0..n).collect();
    let mut queued = vec![true; n];
    while let Some(i) = work.pop() {
        queued[i] = false;
        let mut out = Bits::new(width);
        for &s in &g.nodes[i].succ {
            out.or(&live_in[s]);
        }
        out.minus(&defs[i]);
        out.or(&uses[i]);
        if out != live_in[i] {
            live_in[i] = out;
            for &q in &preds[i] {
                if !queued[q] {
                    queued[q] = true;
                    work.push(q);
                }
            }
        }
    }
    live_in
}

#[derive(Clone, PartialEq)]
struct Bits(Vec<u64>);

impl Bits {
    fn new(n: usize) -> Bits {
        Bits(vec![0; n.div_ceil(64)])
    }
    fn full(n: usize) -> Bits {
        let mut b = Bits::new(n);
        for i in 0..n {
            b.insert(i);
        }
        b
    }
    fn insert(&mut self, i: usize) {
        self.0[i / 64] |= 1 << (i % 64);
    }
    fn has(&self, i: usize) -> bool {
        self.0[i / 64] & (1 << (i % 64)) != 0
    }
    fn and(&mut self, o: &Bits) {
        self.0.iter_mut().zip(&o.0).for_each(|(a, b)| *a &= b);
    }
    fn or(&mut self, o: &Bits) {
        self.0.iter_mut().zip(&o.0).for_each(|(a, b)| *a |= b);
    }
    fn minus(&mut self, o: &Bits) {
        self.0.iter_mut().zip(&o.0).for_each(|(a, b)| *a &= !b);
    }
}

fn compound(t: Type) -> bool {
    matches!(t, Type::List(_) | Type::Map(..) | Type::Struct(..))
}

/// A field or element, not a variable.
fn part(e: &TExpr) -> bool {
    matches!(e.kind, TKind::Field(..) | TKind::Index(..)) || matches!(&e.kind, TKind::Deref(a) if part(a))
}

/// The local that a place to change is in (`l`, `l[0]`, `p.items`, `&mut l`), not through a reference.
fn root(e: &TExpr) -> Option<usize> {
    match &e.kind {
        TKind::Load(Place::Local(x)) | TKind::AddrOf(Place::Local(x)) | TKind::Move(Place::Local(x)) => Some(*x),
        TKind::Field(o, _) | TKind::FieldAddr(o, _) | TKind::Index(o, _) | TKind::IndexAddr(o, _) => root(o),
        _ => None,
    }
}

/// What a place to change is made of, without the reference to it.
fn peel_place(e: &TExpr) -> &TExpr {
    match &e.kind {
        TKind::TempRef(a) | TKind::Deref(a) => peel_place(a),
        TKind::Field(o, _) | TKind::FieldAddr(o, _) | TKind::Index(o, _) | TKind::IndexAddr(o, _) if root(o).is_none() && !matches!(o.kind, TKind::Load(_)) => peel_place(o),
        _ => e,
    }
}

/// The place, without what the message says about it: `m["k"]` of "what the any m["k"] has".
fn plain(what: &str) -> &str {
    let what = what.split(" (").next().unwrap_or(what);
    match what.strip_prefix("what the any ") {
        Some(rest) => rest.strip_suffix(" has").unwrap_or(rest),
        None => what.strip_prefix("what ").map_or(what, |r| r.strip_suffix(" returns").unwrap_or(r)),
    }
}

fn message(name: &str, place: &str) -> String {
    if place.starts_with("what the any ") {
        let of = place.trim_start_matches("what the any ").trim_end_matches(" has");
        return format!("'{name}' is a copy of {place}, so this change is lost: change {of} directly, or give '{name}' the type any to share it");
    }
    if place.starts_with("what ") {
        return format!("'{name}' is a copy of {place}, so this change is lost: change it in a method of the struct, or write .clone() on the copy if you want one");
    }
    format!("'{name}' is a copy of {place}, so this change is lost: change {place} directly, or write {place}.clone() if you want a copy")
}
