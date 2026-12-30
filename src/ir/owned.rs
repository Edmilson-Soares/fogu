//! What the ownership of the frontend becomes in the IR: a value is freed once on each path, is not used after that,
//! and is not forgotten.
//!
//! The check knows only what is certain, so that it is right about every program that it refuses:
//! - which functions of the runtime make a value that has one owner (`MAKES`), and which ones free it (`FREES`);
//! - for each function of the program, what it does with each parameter (`Effect`), from its instructions;
//! - a variable that was moved has nil in the IR, so the freed value and the nil are two entries of a `phi`.
//!
//! What it does not follow: values that count their references (channels, functions, `any`), and a value after it goes
//! into the memory of another one. It needs SSA: in slots two reads of a variable are two temporaries.

use super::verify::{IrError, Level};
use super::*;
use std::collections::HashMap;

/// The functions of the runtime that give a new value with one owner. It may be nil.
const MAKES: &[&str] = &[
    "fogu_bool_to_str", "fogu_bytes_copy", "fogu_bytes_from_list", "fogu_bytes_from_text", "fogu_bytes_slice", "fogu_bytes_zeros",
    "fogu_cell_new", "fogu_char_to_str", "fogu_duration_to_str", "fogu_error_copy", "fogu_error_new", "fogu_float_to_str", "fogu_int_to_str",
    "fogu_list_new", "fogu_map_new", "fogu_opt_copy", "fogu_str_append", "fogu_str_concat", "fogu_str_copy",
    "fogu_str_from_ptr", "fogu_str_maybe_copy", "fogu_struct_new", "fogu_uint_to_str",
];

/// The functions of the runtime that free a value, and which argument it is. `fogu_drop_deep` is apart.
const FREES: &[(&str, usize)] = &[
    ("fogu_bytes_free", 0), ("fogu_cell_drop", 0), ("fogu_error_new", 0), ("fogu_list_free", 0), ("fogu_map_free", 0), ("fogu_select_free", 0),
    ("fogu_str_append", 0), ("fogu_str_drop", 0), ("fogu_struct_drop", 0), ("fogu_task_abandon", 0),
    ("fogu_task_discard", 0), ("fogu_task_free", 0),
];

/// Those that only read their arguments. The others may keep them.
const READS: &[&str] = &["__fogu_", "fogu_bytes_", "fogu_error_", "fogu_list_", "fogu_print_", "fogu_str_"];

/// They do not come back.
const ENDS: &[&str] = &["fogu_die_at", "fogu_die_error"];

/// What a function does with an argument, on some path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Effect {
    Reads,
    /// It gives it back, or leaves it in memory: who has it is not known here.
    Keeps,
    Frees,
}

/// A parameter or a temporary, as one number.
type Id = usize;

fn id(f: &Func, v: Value) -> Option<Id> {
    match v {
        Value::Param(p) => Some(p),
        Value::Temp(t) => Some(f.params.len() + t),
        _ => None,
    }
}

fn shown(f: &Func, id: Id) -> String {
    if id < f.params.len() { format!("%p{id}") } else { format!("%t{}", id - f.params.len()) }
}

/// The address of a part of a value, or the value as a number.
fn is_part(name: &str) -> bool {
    name.starts_with("__fogu_offset.") || matches!(name, "__fogu_p2i" | "__fogu_list_at" | "__fogu_list_item" | "__fogu_list_grow")
}

/// What the name of each function of the module says, found once.
struct Names {
    /// `is_part`
    part: Vec<bool>,
    /// The same, when it only computes: it may be done with a value that was freed.
    computes: Vec<bool>,
    deep: Option<usize>,
}

/// The definitions of a function.
struct Defs<'a> {
    f: &'a Func,
    names: &'a Names,
    of: Vec<Option<&'a Inst>>,
}

impl<'a> Defs<'a> {
    fn new(f: &'a Func, names: &'a Names) -> Self {
        let mut of = vec![None; f.ntemps];
        for i in f.blocks.iter().flat_map(|b| &b.insts) {
            if let Some(d) = i.dst() {
                of[d] = Some(i);
            }
        }
        Defs { f, names, of }
    }

    /// The value that `v` is, or is a part of.
    fn whole(&self, mut v: Value) -> Option<Id> {
        while let Value::Temp(t) = v {
            match self.of[t] {
                Some(Inst::Call { callee, args, .. }) if self.names.part[*callee] => v = args[0],
                _ => break,
            }
        }
        id(self.f, v)
    }

    /// If `cond` says whether a value is nil: the value, and whether it is when `cond` is true.
    fn nil(&self, cond: Value) -> Option<(Id, bool)> {
        let Value::Temp(t) = cond else { return None };
        match self.of[t]? {
            Inst::Not { val, .. } => self.nil(*val).map(|(v, when)| (v, !when)),
            Inst::Cmp { op: op @ (CmpKind::Eq | CmpKind::Ne), lhs, rhs: Value::ConstInt(0, _), .. } => {
                self.whole(*lhs).map(|v| (v, *op == CmpKind::Eq))
            }
            _ => None,
        }
    }
}

struct Effects<'a> {
    m: &'a Module,
    names: &'a Names,
    index: HashMap<&'a str, usize>,
    /// Of each parameter of each function.
    of: Vec<Vec<Effect>>,
    /// Does it give a new value, that only its caller has?
    gives: Vec<bool>,
    /// It does not come back: every path ends the program.
    ends: Vec<bool>,
}

impl<'a> Effects<'a> {
    fn new(m: &'a Module, names: &'a Names) -> Self {
        let index = m.funcs.iter().enumerate().map(|(i, f)| (f.name.as_str(), i)).collect();
        let of = m.funcs.iter().map(|f| (0..f.params.len()).map(|k| if f.external { of_runtime(&f.name, k) } else { Effect::Reads }).collect());
        let gives = m.funcs.iter().map(|f| f.external && MAKES.contains(&f.name.as_str())).collect();
        let ends = m.funcs.iter().map(|f| ENDS.contains(&f.name.as_str())).collect();
        let mut e = Effects { m, names, index, of: of.collect(), gives, ends };
        // one that counts references does not always free
        let counts = |f: &Func| f.blocks.iter().flat_map(|b| &b.insts).any(|i| matches!(i, Inst::Call { name, .. } if name == "fogu_count"));
        let own: Vec<(usize, Defs)> = m.funcs.iter().enumerate().filter(|(_, f)| !f.external).map(|(i, f)| (i, Defs::new(f, names))).collect();
        let (counted, own): (Vec<_>, Vec<_>) = own.into_iter().partition(|(i, _)| counts(&m.funcs[*i]));
        for (i, _) in counted {
            e.of[i].fill(Effect::Keeps);
        }
        let mut more = true;
        while more {
            more = false;
            for (i, defs) in &own {
                more |= e.learn(*i, defs);
            }
        }
        e
    }

    /// What the instructions of a function say of its parameters and of what it gives. Is there something new?
    fn learn(&mut self, i: usize, defs: &Defs) -> bool {
        let f = defs.f;
        let mut found = self.of[i].clone();
        let mut returned = Vec::new();
        let mut note = |v: Value, effect: Effect| {
            // through the `phi` that may be the parameter
            let (mut next, mut seen) = (vec![v], Vec::new());
            while let Some(v) = next.pop() {
                match defs.whole(v) {
                    Some(p) if p < f.params.len() => found[p] = found[p].max(effect),
                    Some(t) if !seen.contains(&t) => {
                        seen.push(t);
                        if let Some(Inst::Phi { incoming, .. }) = defs.of[t - f.params.len()] {
                            next.extend(incoming.iter().map(|(_, v)| *v));
                        }
                    }
                    _ => {}
                }
            }
        };
        for b in &f.blocks {
            for inst in &b.insts {
                match inst {
                    Inst::Call { callee, args, .. } => {
                        for (k, a) in args.iter().enumerate() {
                            let effect = self.effect(defs, *callee, args, k);
                            if effect > Effect::Reads {
                                note(*a, effect);
                            }
                        }
                    }
                    Inst::Store { val, .. } => note(*val, Effect::Keeps),
                    _ => {}
                }
            }
            if let Some(Term::Ret(Some(v))) = b.term {
                note(v, Effect::Keeps);
                returned.push(v);
            }
        }
        let gives = !f.fallible && f.name != "main" && !returned.is_empty() && returned.iter().all(|v| self.is_new(defs, *v));
        let ends = !self.comes_back(f);
        // each one only goes in one direction, so this has an end
        let new = found != self.of[i] || gives && !self.gives[i] || ends && !self.ends[i];
        self.of[i] = found;
        self.gives[i] |= gives;
        self.ends[i] |= ends;
        new
    }

    /// Is there a path to a `ret`?
    fn comes_back(&self, f: &Func) -> bool {
        let (mut next, mut seen) = (vec![0], vec![false; f.blocks.len()]);
        while let Some(b) = next.pop() {
            let block = &f.blocks[b];
            if std::mem::replace(&mut seen[b], true) || block.insts.iter().any(|i| matches!(i, Inst::Call { callee, .. } if self.ends[*callee])) {
                continue;
            }
            match &block.term {
                Some(Term::Ret(_)) => return true,
                Some(t) => next.extend(t.successors()),
                None => {}
            }
        }
        false
    }

    /// Was this value made here, and is it nowhere else?
    fn is_new(&self, defs: &Defs, v: Value) -> bool {
        let Value::Temp(t) = v else { return false };
        let Some(Inst::Call { callee, .. }) = defs.of[t] else { return false };
        let kept = |i: &Inst| match i {
            Inst::Call { callee, args, .. } => {
                (0..args.len()).any(|k| defs.whole(args[k]) == id(defs.f, v) && self.effect(defs, *callee, args, k) > Effect::Reads)
            }
            Inst::Phi { incoming, .. } => incoming.iter().any(|(_, x)| *x == v),
            _ => false,
        };
        self.gives[*callee] && !defs.f.blocks.iter().flat_map(|b| &b.insts).any(kept)
    }

    fn effect(&self, defs: &Defs, callee: usize, args: &[Value], k: usize) -> Effect {
        if self.names.deep != Some(callee) {
            return self.of[callee][k];
        }
        // the first argument is the address of the function that frees the second one
        let Value::Temp(t) = args[0] else { return Effect::Keeps };
        let Some(Inst::Call { name, .. }) = defs.of[t] else { return Effect::Keeps };
        let target = name.strip_prefix("__fogu_fnaddr.").and_then(|n| self.index.get(n));
        target.filter(|_| k == 1).map_or(Effect::Reads, |i| self.of[*i][0].max(Effect::Keeps))
    }
}

fn of_runtime(name: &str, k: usize) -> Effect {
    if FREES.contains(&(name, k)) {
        return Effect::Frees;
    }
    let stores = k == 1 && name.starts_with("__fogu_poke.") || name.starts_with("__fogu_gstore.");
    let reads = READS.iter().any(|start| name.starts_with(start)) && !stores;
    if reads { Effect::Reads } else { Effect::Keeps }
}

/// At a place of a function: a bit for each value of `Watched`.
#[derive(Clone)]
struct State {
    /// Freed on some path that comes here.
    freed: Vec<u64>,
    /// Made on some path that comes here, and still only in its temporary.
    owed: Vec<u64>,
}

fn has(bits: &[u64], i: usize) -> bool {
    bits[i / 64] >> (i % 64) & 1 == 1
}

fn set(bits: &mut [u64], i: usize, on: bool) {
    bits[i / 64] = bits[i / 64] & !(1 << (i % 64)) | u64::from(on) << (i % 64);
}

/// The values of a function that are made or freed in it: the others have nothing to check.
struct Watched {
    ids: Vec<Id>,
    /// The place of each `Id` in `ids`.
    at: Vec<Option<usize>>,
}

impl Watched {
    fn new(defs: &Defs, effects: &Effects) -> Self {
        let f = defs.f;
        let mut w = Watched { ids: Vec::new(), at: vec![None; f.params.len() + f.ntemps] };
        let mut phis = Vec::new();
        for i in f.blocks.iter().flat_map(|b| &b.insts) {
            match i {
                Inst::Call { dst, callee, args, .. } => {
                    if let Some(d) = dst.filter(|_| effects.gives[*callee]) {
                        w.add(f.params.len() + d);
                    }
                    for (k, a) in args.iter().enumerate() {
                        if let (Some(v), Effect::Frees) = (defs.whole(*a), effects.effect(defs, *callee, args, k)) {
                            w.add(v);
                        }
                    }
                }
                Inst::Phi { dst, incoming, .. } => phis.push((f.params.len() + dst, incoming)),
                _ => {}
            }
        }
        // a freed value goes on in the `phi` that take it
        let mut before = usize::MAX;
        while before != w.ids.len() {
            before = w.ids.len();
            for (d, incoming) in &phis {
                if w.at[*d].is_none() && incoming.iter().any(|(_, v)| w.find(defs, *v).is_some()) {
                    w.add(*d);
                }
            }
        }
        w
    }

    fn add(&mut self, id: Id) {
        if self.at[id].is_none() {
            self.at[id] = Some(self.ids.len());
            self.ids.push(id);
        }
    }

    fn find(&self, defs: &Defs, v: Value) -> Option<usize> {
        defs.whole(v).and_then(|v| self.at[v])
    }
}

/// Of a module that `verify_promoted` accepts.
pub fn verify_owned(m: &Module) -> Vec<IrError> {
    let part: Vec<bool> = m.funcs.iter().map(|f| f.external && is_part(&f.name)).collect();
    let computes = m.funcs.iter().map(|f| f.name == "__fogu_p2i" || f.name.starts_with("__fogu_offset.")).collect();
    let names = Names { part, computes, deep: m.funcs.iter().position(|f| f.name == "fogu_drop_deep") };
    let effects = Effects::new(m, &names);
    m.funcs.iter().filter(|f| !f.external).flat_map(|f| check(f, &effects)).collect()
}

fn check(f: &Func, effects: &Effects) -> Vec<IrError> {
    let defs = Defs::new(f, effects.names);
    let watched = Watched::new(&defs, effects);
    if watched.ids.is_empty() {
        return Vec::new();
    }
    let cfg = super::cfg::Cfg::build(f);
    let none = vec![0; watched.ids.len().div_ceil(64)];
    let mut at: Vec<Option<State>> = vec![None; f.blocks.len()];
    at[0] = Some(State { freed: none.clone(), owed: none });
    let mut errs = Vec::new();
    // the blocks whose start changed since they were seen
    let mut waits = vec![false; f.blocks.len()];
    waits[0] = true;
    while waits.contains(&true) {
        for &b in &cfg.rpo {
            if !std::mem::take(&mut waits[b]) {
                continue;
            }
            let Some(mut s) = at[b].clone() else { continue };
            if !step(&defs, effects, &watched, b, &mut s, &mut None) {
                continue;
            }
            for &next in &cfg.succs[b] {
                let out = edge(&defs, &watched, b, next, &s);
                let Some(old) = &mut at[next] else {
                    at[next] = Some(out);
                    waits[next] = true;
                    continue;
                };
                for (old, new) in old.freed.iter_mut().zip(out.freed).chain(old.owed.iter_mut().zip(out.owed)) {
                    waits[next] |= new & !*old != 0;
                    *old |= new;
                }
            }
        }
    }
    for &b in &cfg.rpo {
        if let Some(mut s) = at[b].clone() {
            step(&defs, effects, &watched, b, &mut s, &mut Some(&mut errs));
        }
    }
    errs
}

/// From the start of a block to its end. `false`: the program ends there.
fn step(defs: &Defs, effects: &Effects, watched: &Watched, b: BlockId, s: &mut State, errs: &mut Option<&mut Vec<IrError>>) -> bool {
    let f = defs.f;
    let mut say = |msg: String| {
        if let Some(errs) = errs {
            errs.push(IrError { level: Level::Owned, func: f.name.clone(), block: Some(b), msg });
        }
    };
    for inst in &f.blocks[b].insts {
        if let Inst::Call { callee, name, args, .. } = inst {
            if effects.ends[*callee] {
                return false;
            }
            // the runtime looks at all its arguments before it frees one: `a += a`
            let before = effects.m.funcs[*callee].external.then(|| s.freed.clone());
            for (k, a) in args.iter().enumerate() {
                let Some(v) = watched.find(defs, *a) else { continue };
                let effect = effects.effect(defs, *callee, args, k);
                if has(before.as_ref().unwrap_or(&s.freed), v) && !effects.names.computes[*callee] {
                    let what = if effect == Effect::Frees { "freed again" } else { "used after it was freed" };
                    say(format!("{} is {what}, by `{name}`", shown(f, watched.ids[v])));
                }
                if effect == Effect::Frees {
                    set(&mut s.freed, v, true);
                }
                if effect > Effect::Reads {
                    set(&mut s.owed, v, false);
                }
            }
        }
        if let (Some(d), false) = (inst.dst(), matches!(inst, Inst::Phi { .. })) {
            if let Some(d) = watched.at[f.params.len() + d] {
                if has(&s.owed, d) {
                    say(format!("{} is made again, in a loop, before it is freed", shown(f, watched.ids[d])));
                }
                set(&mut s.freed, d, false);
                set(&mut s.owed, d, matches!(inst, Inst::Call { callee, .. } if effects.gives[*callee]));
            }
        }
    }
    if let Some(Term::Ret(v)) = f.blocks[b].term {
        if let Some(v) = v.and_then(|v| watched.find(defs, v)) {
            if has(&s.freed, v) {
                say(format!("{} is returned after it was freed", shown(f, watched.ids[v])));
            }
            set(&mut s.owed, v, false);
        }
        for (_, id) in watched.ids.iter().enumerate().filter(|(v, _)| has(&s.owed, *v)) {
            say(format!("{} is not freed when the function returns", shown(f, *id)));
        }
    }
    true
}

/// The state that `from` leaves, at the start of `to`.
fn edge(defs: &Defs, watched: &Watched, from: BlockId, to: BlockId, s: &State) -> State {
    let f = defs.f;
    let mut out = s.clone();
    if let Some(Term::CondBr { cond, then_bb, .. }) = f.blocks[from].term {
        let nil = defs.nil(cond).filter(|(_, when)| *when == (to == then_bb));
        if let Some(v) = nil.and_then(|(v, _)| watched.at[v]) {
            // there is nothing to free
            set(&mut out.freed, v, false);
            set(&mut out.owed, v, false);
        }
    }
    let known = out.freed.clone();
    for inst in &f.blocks[to].insts {
        let Inst::Phi { dst, incoming, .. } = inst else { break };
        let v = incoming.iter().find(|(p, _)| *p == from).and_then(|(_, v)| watched.find(defs, *v));
        if let Some(d) = watched.at[f.params.len() + dst] {
            set(&mut out.freed, d, v.is_some_and(|v| has(&known, v)));
            set(&mut out.owed, d, false);
        }
        if let Some(v) = v {
            set(&mut out.owed, v, false);
        }
    }
    out
}
