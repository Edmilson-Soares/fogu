//! Fogu IR's own optimiser (independent of LLVM).
//!
//! Passes, repeated until there are no more changes:
//! 1. store->load propagation + constant folding (blocks in RPO, inheriting the state
//!    of blocks with a single predecessor; slots never have their address taken);
//! 2. simplification of conditional jumps with a constant condition;
//! 3. merging of chained blocks (`A: br B` with B only reachable through A) and removal of unreachable ones;
//! 4. simplification of trivial `phi`;
//! 5. dead code elimination (pure instructions and `phi` without real users,
//!    `phi` cycles included, and stores to slots that are never read).
//!
//! The passes work on both forms of the IR (with slots or in SSA): any change
//! to the CFG edges updates the entries of the affected `phi` in the same step.
//!
//! Folding respects the IR semantics: wrap in +,-,*, neg and casts; `div/rem`
//! are only folded when they would not trap.

use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Stats {
    pub folded: usize,
    pub forwarded: usize,
    pub branches: usize,
    pub trivial_phis: usize,
    pub merged: usize,
    pub blocks_removed: usize,
    pub dead_insts: usize,
    pub dead_stores: usize,
    pub slots_removed: usize,
}

impl Stats {
    pub fn total(&self) -> usize {
        self.folded
            + self.forwarded
            + self.branches
            + self.trivial_phis
            + self.merged
            + self.blocks_removed
            + self.dead_insts
            + self.dead_stores
            + self.slots_removed
    }
}

pub fn optimize(m: &mut Module) -> Stats {
    let sigs = super::verify::sigs(m);
    let nstr = m.strings.len();
    let mut s = Stats::default();
    for f in &mut m.funcs {
        if !f.external {
            optimize_func(f, &sigs, nstr, &mut s);
        }
    }
    s
}

/// In tests (debug build) the verifier runs after each pass.
fn debug_check(f: &Func, sigs: &[super::verify::Sig], nstr: usize, stage: &str) {
    if cfg!(debug_assertions) {
        let errs = super::verify::verify_func(f, sigs, nstr);
        if !errs.is_empty() {
            let msgs: Vec<String> = errs.iter().map(|e| e.to_string()).collect();
            panic!("invalid Fogu IR after `{stage}`:\n{}\n{f}", msgs.join("\n"));
        }
    }
}

fn optimize_func(f: &mut Func, sigs: &[super::verify::Sig], nstr: usize, s: &mut Stats) {
    normalize_condbr(f, s);
    remove_unreachable(f, s); // invariant: all blocks reachable (the RPO only visits those)
    for _ in 0..64 {
        let before = s.clone();
        forward_and_fold(f, s);
        debug_check(f, sigs, nstr, "forward_and_fold");
        simplify_branches(f, s);
        merge_blocks(f, s);
        remove_unreachable(f, s);
        debug_check(f, sigs, nstr, "cfg cleanup");
        s.trivial_phis += super::ssa::simplify_trivial_phis(f);
        dce(f, s);
        compact_slots(f, s);
        debug_check(f, sigs, nstr, "dce");
        if *s == before {
            break;
        }
    }
}

// ---------- utilities ----------

fn predecessors(f: &Func) -> Vec<Vec<BlockId>> {
    let mut preds = vec![Vec::new(); f.blocks.len()];
    for (i, b) in f.blocks.iter().enumerate() {
        if let Some(t) = &b.term {
            for s in t.successors() {
                if !preds[s].contains(&i) {
                    preds[s].push(i);
                }
            }
        }
    }
    preds
}

fn wrap(ty: Ty, v: i64) -> i64 {
    match ty {
        Ty::I32 => v as i32 as i64,
        _ => v,
    }
}

fn min_of(ty: Ty) -> i64 {
    match ty {
        Ty::I32 => i32::MIN as i64,
        _ => i64::MIN,
    }
}

pub(crate) fn fold(i: &Inst) -> Option<Value> {
    match i {
        Inst::Bin { op, ty, lhs: Value::ConstInt(a, _), rhs: Value::ConstInt(b, _), .. } => {
            let (a, b) = (*a, *b);
            let r = match op {
                BinKind::Add => a.wrapping_add(b),
                BinKind::Sub => a.wrapping_sub(b),
                BinKind::Mul => a.wrapping_mul(b),
                BinKind::Div | BinKind::Rem => {
                    if b == 0 || (b == -1 && a == min_of(*ty)) {
                        return None; // would trap: do not fold
                    }
                    if *op == BinKind::Div { a.wrapping_div(b) } else { a.wrapping_rem(b) }
                }
            };
            Some(Value::ConstInt(wrap(*ty, r), *ty))
        }
        Inst::Cmp { op, lhs, rhs, .. } => match (lhs, rhs) {
            (Value::ConstInt(a, _), Value::ConstInt(b, _)) => Some(Value::ConstBool(match op {
                CmpKind::Eq => a == b,
                CmpKind::Ne => a != b,
                CmpKind::Lt => a < b,
                CmpKind::Le => a <= b,
                CmpKind::Gt => a > b,
                CmpKind::Ge => a >= b,
            })),
            (Value::ConstBool(a), Value::ConstBool(b)) => match op {
                CmpKind::Eq => Some(Value::ConstBool(a == b)),
                CmpKind::Ne => Some(Value::ConstBool(a != b)),
                _ => None,
            },
            _ => None,
        },
        Inst::Neg { ty, val: Value::ConstInt(a, _), .. } => {
            Some(Value::ConstInt(wrap(*ty, a.wrapping_neg()), *ty))
        }
        Inst::Not { val: Value::ConstBool(b), .. } => Some(Value::ConstBool(!*b)),
        Inst::Cast { to, val: Value::ConstInt(a, _), .. } => Some(Value::ConstInt(wrap(*to, *a), *to)),
        _ => None,
    }
}

// ---------- passes ----------

fn forward_and_fold(f: &mut Func, s: &mut Stats) {
    let preds = predecessors(f);
    let n = f.blocks.len();
    // blocks in reverse post-order: definitions and single predecessors come before the uses
    let order = super::cfg::Cfg::build(f).rpo;
    let mut pos = vec![usize::MAX; n];
    for (i, &b) in order.iter().enumerate() {
        pos[b] = i;
    }
    let mut end_state: Vec<Option<HashMap<SlotId, Value>>> = vec![None; n];
    let mut repl: HashMap<TempId, Value> = HashMap::new();

    for &bi in &order {
        let mut state: HashMap<SlotId, Value> =
            if bi != 0 && preds[bi].len() == 1 && pos[preds[bi][0]] < pos[bi] {
                end_state[preds[bi][0]].clone().unwrap_or_default()
            } else {
                HashMap::new()
            };
        let old = std::mem::take(&mut f.blocks[bi].insts);
        let mut new = Vec::with_capacity(old.len());
        for mut inst in old {
            map_inst_operands(&mut inst, |v| resolve(&repl, v));
            match &inst {
                Inst::Load { dst, slot } => {
                    if let Some(v) = state.get(slot).copied() {
                        repl.insert(*dst, v);
                        s.forwarded += 1;
                        continue;
                    }
                    state.insert(*slot, Value::Temp(*dst));
                }
                Inst::Store { slot, val } => {
                    state.insert(*slot, *val);
                }
                _ => {
                    if let (Some(v), Some(d)) = (fold(&inst), inst.dst()) {
                        repl.insert(d, v);
                        s.folded += 1;
                        continue;
                    }
                }
            }
            new.push(inst);
        }
        f.blocks[bi].insts = new;
        if let Some(t) = &mut f.blocks[bi].term {
            map_term_operands(t, |v| resolve(&repl, v));
        }
        end_state[bi] = Some(state);
    }

    // final sweep: ensures that no use points to a removed temporary
    for b in &mut f.blocks {
        for i in &mut b.insts {
            map_inst_operands(i, |v| resolve(&repl, v));
        }
        if let Some(t) = &mut b.term {
            map_term_operands(t, |v| resolve(&repl, v));
        }
    }
}

/// Removes the `phi` entries of `to` that come from `from` (the edge `from -> to` disappeared).
pub(crate) fn remove_phi_incoming(f: &mut Func, from: BlockId, to: BlockId) {
    for i in &mut f.blocks[to].insts {
        if let Inst::Phi { incoming, .. } = i {
            incoming.retain(|(p, _)| *p != from);
        }
    }
}

/// `condbr c, X, X` -> `br X`: each CFG edge then corresponds to one `phi` entry.
fn normalize_condbr(f: &mut Func, s: &mut Stats) {
    for b in &mut f.blocks {
        if let Some(Term::CondBr { then_bb, else_bb, .. }) = &b.term {
            if then_bb == else_bb {
                b.term = Some(Term::Br(*then_bb));
                s.branches += 1;
            }
        }
    }
}

fn simplify_branches(f: &mut Func, s: &mut Stats) {
    for bi in 0..f.blocks.len() {
        let Some(Term::CondBr { cond, then_bb, else_bb }) = f.blocks[bi].term.clone() else { continue };
        let (target, dead) = match cond {
            Value::ConstBool(true) => (then_bb, else_bb),
            Value::ConstBool(false) => (else_bb, then_bb),
            // `condbr c, X, X` is normalised to `br X` (one edge, one phi entry)
            _ if then_bb == else_bb => (then_bb, then_bb),
            _ => continue,
        };
        f.blocks[bi].term = Some(Term::Br(target));
        s.branches += 1;
        if dead != target {
            remove_phi_incoming(f, bi, dead);
        }
    }
}

/// Merges `A: br B` with `B` when `B` only has the predecessor `A`. Single (linear) pass:
/// the predecessor lists are kept up to date instead of being recomputed at each merge.
fn merge_blocks(f: &mut Func, s: &mut Stats) {
    let mut preds = predecessors(f);
    for a in 0..f.blocks.len() {
        loop {
            let Some(Term::Br(b)) = f.blocks[a].term else { break };
            if b == a || b == 0 || preds[b].len() != 1 || f.blocks[b].term.is_none() {
                break;
            }
            let mut insts = std::mem::take(&mut f.blocks[b].insts);
            let term = f.blocks[b].term.take();
            // `b` only has the predecessor `a`: its phis reduce to the value coming from `a`
            let mut repl: HashMap<TempId, Value> = HashMap::new();
            insts.retain(|i| match i {
                Inst::Phi { dst, incoming, .. } => {
                    let v = incoming.iter().find(|(p, _)| *p == a).map(|(_, v)| *v);
                    repl.insert(*dst, v.expect("phi without an entry for its only predecessor"));
                    false
                }
                _ => true,
            });
            f.blocks[a].insts.extend(insts);
            f.blocks[a].term = term;
            // the successors now have `a` as predecessor instead of `b`
            let succs = f.blocks[a].term.as_ref().map(|t| t.successors()).unwrap_or_default();
            for sc in succs {
                for i in &mut f.blocks[sc].insts {
                    if let Inst::Phi { incoming, .. } = i {
                        for (p, _) in incoming.iter_mut() {
                            if *p == b {
                                *p = a;
                            }
                        }
                    }
                }
                for p in &mut preds[sc] {
                    if *p == b {
                        *p = a;
                    }
                }
            }
            preds[b].clear();
            if !repl.is_empty() {
                // a phi of `b` is only used in `a` (which absorbed it) or in blocks that `a` dominates
                for blk in &mut f.blocks {
                    for i in &mut blk.insts {
                        map_inst_operands(i, |v| resolve(&repl, v));
                    }
                    if let Some(t) = &mut blk.term {
                        map_term_operands(t, |v| resolve(&repl, v));
                    }
                }
            }
            s.merged += 1;
        }
    }
}

/// Removes unreachable blocks; also used at the end of lowering so that
/// "all blocks are reachable" is an invariant of the IR.
pub fn remove_unreachable_blocks(f: &mut Func) -> usize {
    let mut s = Stats::default();
    remove_unreachable(f, &mut s);
    s.blocks_removed
}

fn remove_unreachable(f: &mut Func, s: &mut Stats) {
    let n = f.blocks.len();
    let mut seen = vec![false; n];
    let mut stack = vec![0usize];
    while let Some(b) = stack.pop() {
        if std::mem::replace(&mut seen[b], true) {
            continue;
        }
        if let Some(t) = &f.blocks[b].term {
            stack.extend(t.successors());
        }
    }
    if seen.iter().all(|x| *x) {
        return;
    }
    let mut map = vec![usize::MAX; n];
    let mut next = 0;
    for i in 0..n {
        if seen[i] {
            map[i] = next;
            next += 1;
        }
    }
    s.blocks_removed += n - next;
    // edges leaving dead blocks for live blocks no longer count in the phis
    for from in 0..n {
        if seen[from] {
            continue;
        }
        let succs = f.blocks[from].term.as_ref().map(|t| t.successors()).unwrap_or_default();
        for to in succs {
            if seen[to] {
                remove_phi_incoming(f, from, to);
            }
        }
    }
    let old = std::mem::take(&mut f.blocks);
    for (i, mut b) in old.into_iter().enumerate() {
        if !seen[i] {
            continue;
        }
        match &mut b.term {
            Some(Term::Br(t)) => *t = map[*t],
            Some(Term::CondBr { then_bb, else_bb, .. }) => {
                *then_bb = map[*then_bb];
                *else_bb = map[*else_bb];
            }
            _ => {}
        }
        for inst in &mut b.insts {
            if let Inst::Phi { incoming, .. } = inst {
                for (p, _) in incoming.iter_mut() {
                    *p = map[*p];
                }
            }
        }
        f.blocks.push(b);
    }
}

/// Removes slots that are no longer read or written and renumbers the remaining ones.
fn compact_slots(f: &mut Func, s: &mut Stats) {
    let mut used = vec![false; f.slots.len()];
    for b in &f.blocks {
        for i in &b.insts {
            if let Inst::Load { slot, .. } | Inst::Store { slot, .. } = i {
                used[*slot] = true;
            }
        }
    }
    if used.iter().all(|u| *u) {
        return;
    }
    let mut map = vec![usize::MAX; used.len()];
    let mut next = 0;
    for (i, u) in used.iter().enumerate() {
        if *u {
            map[i] = next;
            next += 1;
        }
    }
    s.slots_removed += used.len() - next;
    for b in &mut f.blocks {
        for i in &mut b.insts {
            if let Inst::Load { slot, .. } | Inst::Store { slot, .. } = i {
                *slot = map[*slot];
            }
        }
    }
    fn keep<T>(v: &mut Vec<T>, used: &[bool]) {
        let old = std::mem::take(v);
        *v = old.into_iter().zip(used).filter(|(_, u)| **u).map(|(x, _)| x).collect();
    }
    keep(&mut f.slots, &used);
    keep(&mut f.slot_names, &used);
}

fn dce(f: &mut Func, s: &mut Stats) {
    // stores to slots that nobody reads
    let loaded: HashSet<SlotId> = f
        .blocks
        .iter()
        .flat_map(|b| b.insts.iter())
        .filter_map(|i| if let Inst::Load { slot, .. } = i { Some(*slot) } else { None })
        .collect();
    for b in &mut f.blocks {
        let before = b.insts.len();
        b.insts.retain(|i| !matches!(i, Inst::Store { slot, .. } if !loaded.contains(slot)));
        s.dead_stores += before - b.insts.len();
    }

    // pure instructions and phis without real users (mark from store/call/terminators,
    // which also eliminates phi cycles)
    let live = super::ssa::live_temps(f);
    for b in &mut f.blocks {
        b.insts.retain(|i| {
            let pure = !matches!(i, Inst::Store { .. } | Inst::Call { .. });
            match i.dst() {
                Some(d) if pure && !live.contains(&d) => {
                    s.dead_insts += 1;
                    false
                }
                _ => true,
            }
        });
        for i in &mut b.insts {
            if let Inst::Call { dst, .. } = i {
                if dst.is_some_and(|d| !live.contains(&d)) {
                    *dst = None; // the call stays (effects), the result is discarded
                    s.dead_insts += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::verify::verify;

    fn c(n: i64) -> Value {
        Value::ConstInt(n, Ty::I32)
    }

    fn t(n: TempId) -> Value {
        Value::Temp(n)
    }

    fn bin(dst: TempId, op: BinKind, lhs: Value, rhs: Value) -> Inst {
        Inst::Bin { dst, op, ty: Ty::I32, lhs, rhs }
    }

    fn eq(dst: TempId, lhs: Value, rhs: Value) -> Inst {
        Inst::Cmp { dst, op: CmpKind::Eq, ty: Ty::I32, lhs, rhs }
    }

    fn branch(cond: Value, then_bb: BlockId, else_bb: BlockId) -> Term {
        Term::CondBr { cond, then_bb, else_bb }
    }

    /// `fn name(params) -> i32` with `nslots` slots of type i32.
    fn func(name: &str, params: &[Ty], nslots: usize, blocks: Vec<(Vec<Inst>, Term)>) -> Func {
        let ntemps = blocks.iter().flat_map(|b| &b.0).filter_map(|i| i.dst()).max().map_or(0, |d| d + 1);
        Func {
            name: name.into(),
            external: false,
            live: Vec::new(),
            fallible: false,
            params: params.to_vec(),
            ret: Ty::I32,
            slots: vec![Ty::I32; nslots],
            slot_names: (0..nslots).map(|i| format!("v{i}")).collect(),
            ntemps,
            blocks: blocks.into_iter().map(|(insts, t)| Block { insts, term: Some(t) }).collect(),
        }
    }

    /// Optimises a module whose first function is `f`; the IR is verified before and after.
    fn optimized_with(f: Func, others: Vec<Func>) -> (Func, Stats) {
        let mut m = Module { funcs: std::iter::once(f).chain(others).collect(), strings: vec![], files: vec![] };
        verify(&m).unwrap_or_else(|e| panic!("the test built invalid IR: {e}\n{m}"));
        let st = optimize(&mut m);
        verify(&m).unwrap_or_else(|e| panic!("{e}\n{m}"));
        (m.funcs.remove(0), st)
    }

    fn optimized(f: Func) -> (Func, Stats) {
        optimized_with(f, vec![])
    }

    /// `a / b + a % b`, with the two guards that lead to `trap`.
    fn guarded_division(params: &[Ty], a: Value, b: Value) -> Func {
        func(
            "d",
            params,
            0,
            vec![
                (vec![eq(0, b, c(0))], branch(t(0), 1, 2)),
                (vec![], Term::Trap(TrapKind::DivByZero)),
                (vec![eq(1, b, c(-1))], branch(t(1), 3, 5)),
                (vec![eq(2, a, c(i32::MIN as i64))], branch(t(2), 4, 5)),
                (vec![], Term::Trap(TrapKind::DivOverflow)),
                (
                    vec![bin(3, BinKind::Div, a, b), bin(4, BinKind::Rem, a, b), bin(5, BinKind::Add, t(3), t(4))],
                    Term::Ret(Some(t(5))),
                ),
            ],
        )
    }

    /// The function is a single empty block that returns `want`.
    fn assert_returns_constant(f: &Func, want: Value) {
        assert_eq!(f.blocks.len(), 1, "{f}");
        assert!(f.blocks[0].insts.is_empty(), "{f}");
        assert!(matches!(f.blocks[0].term, Some(Term::Ret(Some(v))) if v == want), "expected {want}\n{f}");
    }

    #[test]
    fn variables_with_constants_collapse_to_the_returned_value() {
        // x = 10; y = 20; r = x + y; return r
        let (f, st) = optimized(func(
            "f",
            &[],
            3,
            vec![(
                vec![
                    Inst::Store { slot: 0, val: c(10) },
                    Inst::Store { slot: 1, val: c(20) },
                    Inst::Load { dst: 0, slot: 0 },
                    Inst::Load { dst: 1, slot: 1 },
                    bin(2, BinKind::Add, t(0), t(1)),
                    Inst::Store { slot: 2, val: t(2) },
                    Inst::Load { dst: 3, slot: 2 },
                ],
                Term::Ret(Some(t(3))),
            )],
        ));
        assert_returns_constant(&f, c(30));
        assert!(f.slots.is_empty() && f.slot_names.is_empty(), "{f}");
        assert_eq!((st.folded, st.forwarded, st.dead_stores, st.slots_removed), (1, 3, 3, 3), "{st:?}");
    }

    #[test]
    fn constant_branches_and_unreachable_code_disappear() {
        let less = Inst::Cmp { dst: 0, op: CmpKind::Lt, ty: Ty::I32, lhs: c(1), rhs: c(2) };
        let (f, st) = optimized(func(
            "f",
            &[],
            0,
            vec![(vec![less], branch(t(0), 1, 2)), (vec![], Term::Ret(Some(c(7)))), (vec![], Term::Ret(Some(c(9))))],
        ));
        assert_returns_constant(&f, c(7));
        assert!(st.branches >= 1 && st.blocks_removed >= 1, "{st:?}");
    }

    #[test]
    fn stores_are_forwarded_only_along_a_single_predecessor() {
        // s0 = 1; if p { s0 = 2 }; return s0: at the join the value is not known
        let (f, _) = optimized(func(
            "f",
            &[Ty::Bool],
            1,
            vec![
                (vec![Inst::Store { slot: 0, val: c(1) }], branch(Value::Param(0), 1, 2)),
                (vec![Inst::Store { slot: 0, val: c(2) }], Term::Br(2)),
                (vec![Inst::Load { dst: 0, slot: 0 }], Term::Ret(Some(t(0)))),
            ],
        ));
        let count = |p: fn(&Inst) -> bool| f.blocks.iter().flat_map(|b| &b.insts).filter(|i| p(i)).count();
        assert_eq!(count(|i| matches!(i, Inst::Load { .. })), 1, "{f}");
        assert_eq!(count(|i| matches!(i, Inst::Store { .. })), 2, "{f}");
    }

    #[test]
    fn division_guards_vanish_for_constant_divisors() {
        let (f, _) = optimized(guarded_division(&[], c(100), c(7)));
        assert_returns_constant(&f, c(16)); // 14 + 2
        // the sign follows the dividend
        let (f, _) = optimized(guarded_division(&[], c(-7), c(2)));
        assert_returns_constant(&f, c(-4)); // -3 + -1
    }

    #[test]
    fn guarded_division_with_unknown_divisor_is_kept() {
        let (f, _) = optimized(guarded_division(&[Ty::I32, Ty::I32], Value::Param(0), Value::Param(1)));
        let traps: Vec<TrapKind> =
            f.blocks.iter().filter_map(|b| if let Some(Term::Trap(k)) = b.term { Some(k) } else { None }).collect();
        assert_eq!(traps, vec![TrapKind::DivByZero, TrapKind::DivOverflow], "{f}");
    }

    #[test]
    fn constant_trap_is_not_folded_away() {
        for (a, b, kind) in [(10, 0, TrapKind::DivByZero), (i32::MIN as i64, -1, TrapKind::DivOverflow)] {
            let (f, _) = optimized(guarded_division(&[], c(a), c(b)));
            assert!(matches!(f.blocks[0].term, Some(Term::Trap(k)) if k == kind), "{a} / {b}\n{f}");
            assert_eq!(f.blocks.len(), 1, "{f}");
            // not even when the division has no guards
            for op in [BinKind::Div, BinKind::Rem] {
                assert_eq!(fold(&bin(0, op, c(a), c(b))), None, "{a} {op:?} {b}");
            }
        }
    }

    #[test]
    fn calls_with_side_effects_are_kept() {
        let putchar = Func {
            name: "putchar".into(),
            external: true,
            live: Vec::new(),
            fallible: false,
            params: vec![Ty::I32],
            ret: Ty::I32,
            slots: vec![],
            slot_names: vec![],
            ntemps: 0,
            blocks: vec![],
        };
        let call = |dst| Inst::Call { dst: Some(dst), callee: 1, name: "putchar".into(), args: vec![c(65)] };
        let unused = bin(2, BinKind::Add, t(0), t(1));
        let f = func("f", &[], 0, vec![(vec![call(0), call(1), unused], Term::Ret(Some(c(0))))]);
        let (f, _) = optimized_with(f, vec![putchar]);
        // both calls stay, even being equal and with constant arguments; only their results go
        assert_eq!(f.blocks[0].insts.len(), 2, "{f}");
        assert!(f.blocks[0].insts.iter().all(|i| matches!(i, Inst::Call { dst: None, .. })), "{f}");
    }

    #[test]
    fn folding_wraps_to_the_width_of_the_type() {
        let (f, _) = optimized(func(
            "f",
            &[],
            0,
            vec![(vec![bin(0, BinKind::Add, c(i32::MAX as i64), c(1))], Term::Ret(Some(t(0))))],
        ));
        assert_returns_constant(&f, c(i32::MIN as i64));

        let (min, max) = (i64::MIN, i64::MAX);
        let int = |n| Value::ConstInt(n, Ty::I64);
        for (op, a, b, want) in [(BinKind::Add, max, 1, min), (BinKind::Sub, min, 1, max), (BinKind::Mul, max, 2, -2)] {
            assert_eq!(fold(&Inst::Bin { dst: 0, op, ty: Ty::I64, lhs: int(a), rhs: int(b) }), Some(int(want)), "{op:?}");
        }
        assert_eq!(fold(&Inst::Neg { dst: 0, ty: Ty::I64, val: int(min) }), Some(int(min)));
        assert_eq!(fold(&Inst::Neg { dst: 0, ty: Ty::I32, val: c(i32::MIN as i64) }), Some(c(i32::MIN as i64)));
        let cast = |from, to, val| fold(&Inst::Cast { dst: 0, from, to, val });
        assert_eq!(cast(Ty::I64, Ty::I32, int((1 << 32) + 1)), Some(c(1)));
        assert_eq!(cast(Ty::I64, Ty::I32, int(1 << 31)), Some(c(i32::MIN as i64)));
        assert_eq!(cast(Ty::I32, Ty::I64, c(-1)), Some(int(-1)));
    }
}
