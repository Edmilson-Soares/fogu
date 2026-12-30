//! Fogu IR verifier, in independent levels:
//!
//! * **cfg**  - blocks, terminators, jump targets, predecessors, reachability;
//! * **type** - types of operands and results, slots, calls, returns;
//! * **ssa**  - unique definition of temporaries, dominance of definitions over uses, phi;
//! * **promoted** - what `mem2reg` leaves no more of;
//! * **owned** - promoted IR: each value is freed once, and not used after that (`owned.rs`). It is apart, as it costs
//!   more than the others together: only the debug build and the tests run it.
//!
//! The slot rules (several `load`/`store` on the same slot) are valid; the SSA ones
//! apply to temporaries, which are SSA from lowering onwards, and to `phi` when they exist.

use super::cfg::Cfg;
use super::*;
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Cfg,
    Type,
    Ssa,
    /// IR after `mem2reg`: no slots, no load/store, no undef, no trivial or dead phi.
    Promoted,
    /// Promoted IR: each value is freed once on every path, and not used after that (`owned.rs`).
    Owned,
}

#[derive(Debug, Clone)]
pub struct IrError {
    pub level: Level,
    pub func: String,
    pub block: Option<BlockId>,
    pub msg: String,
}

impl fmt::Display for IrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lvl = match self.level {
            Level::Cfg => "cfg",
            Level::Type => "type",
            Level::Ssa => "ssa",
            Level::Promoted => "promoted",
            Level::Owned => "owned",
        };
        match self.block {
            Some(b) => write!(f, "[{lvl}] fn `{}` bb{b}: {}", self.func, self.msg),
            None => write!(f, "[{lvl}] fn `{}`: {}", self.func, self.msg),
        }
    }
}

/// Signature of a function (to verify calls).
#[derive(Debug, Clone)]
pub struct Sig {
    pub name: String,
    pub params: Vec<Ty>,
    pub ret: Ty,
}

pub fn sigs(m: &Module) -> Vec<Sig> {
    m.funcs
        .iter()
        .map(|f| Sig { name: f.name.clone(), params: f.params.clone(), ret: f.ret })
        .collect()
}

/// Verifies the whole module; `Err` carries one line per problem.
pub fn verify(m: &Module) -> Result<(), String> {
    let errs = verify_module(m);
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.iter().map(|e| e.to_string()).collect::<Vec<_>>().join("\n"))
    }
}

pub fn verify_module(m: &Module) -> Vec<IrError> {
    let sigs = sigs(m);
    let mut errs = verify_names(m);
    errs.extend(m.funcs.iter().flat_map(|f| verify_func(f, &sigs, m.strings.len())));
    errs
}

/// The functions are found by their names in LLVM, which gives another name to the second one that has the same; and
/// `main` is called as `int main(void)`.
fn verify_names(m: &Module) -> Vec<IrError> {
    let program: HashSet<&str> = m.funcs.iter().filter(|f| !f.external).map(|f| f.name.as_str()).collect();
    let mut seen = HashSet::new();
    let mut errs = Vec::new();
    for f in &m.funcs {
        let mut e = Errs::new(f, Level::Type);
        if !seen.insert(f.name.as_str()) {
            e.func("there is another function with this name");
        }
        if f.name == "main" && (f.external || f.fallible || !f.params.is_empty() || f.ret != Ty::I32) {
            e.func("`main` must take nothing and return `i32`");
        }
        if f.name.strip_prefix("__fogu_fnaddr.").is_some_and(|target| !program.contains(target)) {
            e.func("address of a function that the program does not have");
        }
        errs.extend(e.v);
    }
    errs
}

/// Runs the three levels; the type and SSA ones only run if the CFG is well formed.
pub fn verify_func(f: &Func, sigs: &[Sig], nstrings: usize) -> Vec<IrError> {
    let mut errs = verify_cfg(f);
    if !errs.is_empty() || f.external {
        return errs;
    }
    errs.extend(verify_types(f, sigs, nstrings));
    errs.extend(verify_ssa(f));
    errs
}

/// Complete verification (cfg, types, ssa) plus the guarantees of the promoted IR.
pub fn verify_promoted(m: &Module) -> Result<(), String> {
    let errs = verify_promoted_module(m);
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.iter().map(|e| e.to_string()).collect::<Vec<_>>().join("\n"))
    }
}

pub fn verify_promoted_module(m: &Module) -> Vec<IrError> {
    let sigs = sigs(m);
    let mut errs = verify_names(m);
    errs.extend(m.funcs.iter().flat_map(|f| verify_promoted_func(f, &sigs, m.strings.len())));
    errs
}

pub fn verify_promoted_func(f: &Func, sigs: &[Sig], nstrings: usize) -> Vec<IrError> {
    let mut errs = verify_func(f, sigs, nstrings);
    if f.external || !errs.is_empty() {
        return errs;
    }
    let mut e = Errs::new(f, Level::Promoted);
    if !f.slots.is_empty() {
        e.func(format!("{} slot(s) remain after mem2reg", f.slots.len()));
    }
    for (bi, b) in f.blocks.iter().enumerate() {
        for inst in &b.insts {
            match inst {
                Inst::Load { slot, .. } | Inst::Store { slot, .. } => {
                    e.block(bi, format!("memory access to s{slot} remains after mem2reg"));
                }
                Inst::Phi { dst, incoming, .. } => {
                    let mut same: Option<Value> = None;
                    let mut trivial = true;
                    for (_, v) in incoming {
                        if *v == Value::Temp(*dst) {
                            continue;
                        }
                        match same {
                            None => same = Some(*v),
                            Some(s) if s == *v => {}
                            Some(_) => trivial = false,
                        }
                    }
                    if trivial {
                        e.block(bi, format!("trivial phi %t{dst} was not removed"));
                    }
                }
                _ => {}
            }
            if inst.operands().iter().any(|v| matches!(v, Value::Undef(_))) {
                e.block(bi, "undef operand survives mem2reg");
            }
        }
        if b.term.as_ref().unwrap().operands().iter().any(|v| matches!(v, Value::Undef(_))) {
            e.block(bi, "undef operand survives mem2reg");
        }
    }
    let live = super::ssa::live_temps(f);
    for (bi, b) in f.blocks.iter().enumerate() {
        for inst in &b.insts {
            if let Inst::Phi { dst, .. } = inst {
                if !live.contains(dst) {
                    e.block(bi, format!("dead phi %t{dst} was not removed"));
                }
            }
        }
    }
    errs.extend(e.v);
    errs
}

struct Errs<'a> {
    f: &'a Func,
    level: Level,
    v: Vec<IrError>,
}

impl<'a> Errs<'a> {
    fn new(f: &'a Func, level: Level) -> Self {
        Errs { f, level, v: Vec::new() }
    }
    fn func(&mut self, msg: impl Into<String>) {
        self.v.push(IrError { level: self.level, func: self.f.name.clone(), block: None, msg: msg.into() });
    }
    fn block(&mut self, b: BlockId, msg: impl Into<String>) {
        self.v.push(IrError { level: self.level, func: self.f.name.clone(), block: Some(b), msg: msg.into() });
    }
}

// ---------------------------------------------------------------- CFG level

pub fn verify_cfg(f: &Func) -> Vec<IrError> {
    let mut e = Errs::new(f, Level::Cfg);
    if f.external {
        if !f.blocks.is_empty() || !f.slots.is_empty() {
            e.func("external function must have no blocks or slots");
        }
        if f.fallible {
            e.func("external function cannot give an error beside its value");
        }
        return e.v;
    }
    if f.blocks.is_empty() {
        e.func("function has no blocks");
        return e.v;
    }
    if f.slots.len() != f.slot_names.len() {
        e.func(format!("{} slots but {} slot names", f.slots.len(), f.slot_names.len()));
    }
    let n = f.blocks.len();
    let mut structural = true;
    for (i, b) in f.blocks.iter().enumerate() {
        match &b.term {
            None => {
                e.block(i, "block has no terminator");
                structural = false;
            }
            Some(t) => {
                for s in t.successors() {
                    if s >= n {
                        e.block(i, format!("branch to nonexistent block bb{s}"));
                        structural = false;
                    }
                }
                if let Term::CondBr { then_bb, else_bb, .. } = t {
                    if then_bb == else_bb {
                        e.block(i, format!("condbr with identical targets bb{then_bb} (normalise to `br`)"));
                    }
                }
            }
        }
    }
    if !structural {
        return e.v;
    }
    let cfg = Cfg::build(f);
    if !cfg.preds[0].is_empty() {
        e.block(0, format!("entry block must have no predecessors (found {:?})", cfg.preds[0]));
    }
    for b in 0..n {
        if !cfg.reachable[b] {
            e.block(b, "block is unreachable from the entry block");
        }
    }
    e.v
}

// --------------------------------------------------------------- type level

fn result_ty(i: &Inst, f: &Func, sigs: &[Sig]) -> Option<Ty> {
    match i {
        Inst::Bin { ty, .. } | Inst::Neg { ty, .. } | Inst::Phi { ty, .. } => Some(*ty),
        Inst::Cmp { .. } | Inst::Not { .. } => Some(Ty::Bool),
        Inst::Cast { to, .. } => Some(*to),
        Inst::Load { slot, .. } => f.slots.get(*slot).copied(),
        Inst::Call { callee, .. } => sigs.get(*callee).map(|s| s.ret),
        Inst::Store { .. } => None,
    }
}

pub fn verify_types(f: &Func, sigs: &[Sig], nstrings: usize) -> Vec<IrError> {
    let mut e = Errs::new(f, Level::Type);
    if f.params.contains(&Ty::Unit) {
        e.func("parameter of type `()`");
    }
    // the backend makes a pointer of them, that LLVM may read
    for (i, bytes) in f.live.iter().enumerate().filter(|(_, bytes)| **bytes > 0) {
        let t = if i == f.params.len() { Some(&f.ret) } else { f.params.get(i) };
        if t != Some(&Ty::I64) {
            e.func(format!("{bytes} live bytes at %p{i}, which is not an address"));
        }
    }
    for (i, t) in f.slots.iter().enumerate() {
        if *t == Ty::Unit {
            e.func(format!("slot s{i} has type `()`"));
        }
    }
    // type of each temporary (the uniqueness of definitions is verified at the SSA level)
    let mut defs: HashMap<TempId, Ty> = HashMap::new();
    for b in &f.blocks {
        for i in &b.insts {
            if let (Some(d), Some(t)) = (i.dst(), result_ty(i, f, sigs)) {
                defs.entry(d).or_insert(t);
            }
        }
    }
    // Ok(None): undefined temporary (reported by the SSA level)
    let vty = |v: &Value| -> Result<Option<Ty>, String> {
        match v {
            Value::Temp(t) => Ok(defs.get(t).copied()),
            Value::Param(i) => {
                f.params.get(*i).copied().map(Some).ok_or(format!("parameter %p{i} does not exist"))
            }
            Value::ConstInt(n, ty) => match ty.int_range() {
                Some((lo, hi)) if (*n as i128) >= lo && (*n as i128) <= hi => Ok(Some(*ty)),
                Some(_) => Err(format!("constant {n} does not fit in `{ty}`")),
                None => Err(format!("integer constant with non-integer type `{ty}`")),
            },
            Value::ConstBool(_) => Ok(Some(Ty::Bool)),
            Value::Str(i) if *i < nstrings => Ok(Some(Ty::Str)),
            Value::Str(i) => Err(format!("string str#{i} does not exist")),
            Value::Undef(t) => Ok(Some(*t)),
            Value::Unit => Ok(Some(Ty::Unit)),
        }
    };

    for (bi, b) in f.blocks.iter().enumerate() {
        // `expect(value, type, context)`
        let expect = |e: &mut Errs, v: &Value, want: Ty, what: &str| match vty(v) {
            Ok(Some(t)) if t != want => {
                e.block(bi, format!("{what}: expected `{want}`, found `{t}`"))
            }
            Ok(_) => {}
            Err(m) => e.block(bi, format!("{what}: {m}")),
        };
        for inst in &b.insts {
            match inst {
                Inst::Bin { ty, lhs, rhs, .. } => {
                    if !ty.is_int() {
                        e.block(bi, format!("arithmetic on non-integer type `{ty}`"));
                    }
                    expect(&mut e, lhs, *ty, "left operand");
                    expect(&mut e, rhs, *ty, "right operand");
                }
                Inst::Cmp { ty, lhs, rhs, .. } => {
                    if !(ty.is_int() || *ty == Ty::Bool) {
                        e.block(bi, format!("comparison on type `{ty}`"));
                    }
                    expect(&mut e, lhs, *ty, "left operand");
                    expect(&mut e, rhs, *ty, "right operand");
                }
                Inst::Neg { ty, val, .. } => {
                    if !ty.is_int() {
                        e.block(bi, format!("negation of non-integer type `{ty}`"));
                    }
                    expect(&mut e, val, *ty, "operand");
                }
                Inst::Not { val, .. } => expect(&mut e, val, Ty::Bool, "operand"),
                Inst::Cast { from, to, val, .. } => {
                    if !from.is_int() || !to.is_int() || from == to {
                        e.block(bi, format!("cast from `{from}` to `{to}`"));
                    }
                    expect(&mut e, val, *from, "cast operand");
                }
                Inst::Load { slot, .. } => {
                    if *slot >= f.slots.len() {
                        e.block(bi, format!("load from nonexistent slot s{slot}"));
                    }
                }
                Inst::Store { slot, val } => match f.slots.get(*slot) {
                    None => e.block(bi, format!("store to nonexistent slot s{slot}")),
                    Some(t) => expect(&mut e, val, *t, &format!("store to s{slot}")),
                },
                Inst::Phi { ty, incoming, .. } => {
                    if *ty == Ty::Unit {
                        e.block(bi, "phi of type `()`");
                    }
                    for (p, v) in incoming {
                        expect(&mut e, v, *ty, &format!("phi operand from bb{p}"));
                    }
                }
                Inst::Call { dst, callee, name, args } => match sigs.get(*callee) {
                    None => e.block(bi, format!("call to nonexistent function #{callee}")),
                    Some(sig) => {
                        if &sig.name != name {
                            e.block(bi, format!("call names `{name}` but callee #{callee} is `{}`", sig.name));
                        }
                        if args.len() != sig.params.len() {
                            e.block(
                                bi,
                                format!("call to `{}` with {} argument(s), expected {}", sig.name, args.len(), sig.params.len()),
                            );
                        } else {
                            for (k, (a, t)) in args.iter().zip(&sig.params).enumerate() {
                                expect(&mut e, a, *t, &format!("argument {k} of `{}`", sig.name));
                            }
                        }
                        if dst.is_some() && sig.ret == Ty::Unit {
                            e.block(bi, format!("call to `{}` returns nothing but has a result", sig.name));
                        }
                    }
                },
            }
        }
        match b.term.as_ref().unwrap() {
            Term::Ret(Some(v)) => {
                if f.ret == Ty::Unit {
                    e.block(bi, "`ret` with a value in a function that returns nothing");
                } else {
                    expect(&mut e, v, f.ret, "returned value");
                }
            }
            Term::Ret(None) => {
                if f.ret != Ty::Unit {
                    e.block(bi, format!("`ret` without a value in a function returning `{}`", f.ret));
                }
            }
            Term::CondBr { cond, .. } => expect(&mut e, cond, Ty::Bool, "branch condition"),
            Term::Br(_) | Term::Trap(_) | Term::Unreachable => {}
        }
    }
    e.v
}

// ----------------------------------------------------------------- SSA level

pub fn verify_ssa(f: &Func) -> Vec<IrError> {
    let mut e = Errs::new(f, Level::Ssa);
    let cfg = Cfg::build(f);

    // unique definitions: temp -> (block, position)
    let mut defs: HashMap<TempId, (BlockId, usize)> = HashMap::new();
    for (bi, b) in f.blocks.iter().enumerate() {
        for (pos, i) in b.insts.iter().enumerate() {
            if let Some(d) = i.dst() {
                if d >= f.ntemps {
                    e.block(bi, format!("%t{d} is outside the function's temporary range (0..{})", f.ntemps));
                }
                if let Some((ob, _)) = defs.insert(d, (bi, pos)) {
                    e.block(bi, format!("%t{d} is defined more than once (also in bb{ob})"));
                }
            }
        }
    }

    for (bi, b) in f.blocks.iter().enumerate() {
        // phi only at the start of the block, with one entry per predecessor
        let mut seen_non_phi = false;
        for (pos, inst) in b.insts.iter().enumerate() {
            match inst {
                Inst::Phi { dst, incoming, .. } => {
                    if seen_non_phi {
                        e.block(bi, format!("phi %t{dst} is not at the start of the block"));
                    }
                    if incoming.is_empty() {
                        e.block(bi, format!("phi %t{dst} has no incoming value"));
                    }
                    let want: HashSet<BlockId> = cfg.preds[bi].iter().copied().collect();
                    let got: Vec<BlockId> = incoming.iter().map(|(p, _)| *p).collect();
                    let got_set: HashSet<BlockId> = got.iter().copied().collect();
                    if got.len() != got_set.len() {
                        e.block(bi, format!("phi %t{dst} has duplicate incoming blocks"));
                    }
                    if got_set != want {
                        let mut w: Vec<_> = want.into_iter().collect();
                        let mut g: Vec<_> = got_set.into_iter().collect();
                        w.sort();
                        g.sort();
                        e.block(bi, format!("phi %t{dst} has incoming blocks {g:?} but the predecessors are {w:?}"));
                    }
                    // each value must be defined at the end of the corresponding predecessor
                    for (p, v) in incoming {
                        if let Value::Temp(t) = v {
                            match defs.get(t) {
                                None => e.block(bi, format!("phi %t{dst} uses undefined %t{t}")),
                                Some((db, _)) if *p < f.blocks.len() && !cfg.dominates(*db, *p) => e.block(
                                    bi,
                                    format!("phi %t{dst}: %t{t} (defined in bb{db}) does not dominate the end of bb{p}"),
                                ),
                                _ => {}
                            }
                        }
                    }
                }
                other => {
                    seen_non_phi = true;
                    for v in other.operands() {
                        check_use(&mut e, &cfg, &defs, bi, pos, v);
                    }
                }
            }
        }
        for v in b.term.as_ref().unwrap().operands() {
            check_use(&mut e, &cfg, &defs, bi, b.insts.len(), v);
        }
    }
    e.v
}

fn check_use(
    e: &mut Errs,
    cfg: &Cfg,
    defs: &HashMap<TempId, (BlockId, usize)>,
    block: BlockId,
    pos: usize,
    v: Value,
) {
    let Value::Temp(t) = v else { return };
    match defs.get(&t) {
        None => e.block(block, format!("use of undefined %t{t}")),
        Some((db, dpos)) if *db == block => {
            if *dpos >= pos {
                e.block(block, format!("%t{t} is used before its definition"));
            }
        }
        Some((db, _)) => {
            if !cfg.dominates(*db, block) {
                e.block(block, format!("%t{t} (defined in bb{db}) does not dominate this use"));
            }
        }
    }
}
