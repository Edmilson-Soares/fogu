//! SSA construction: pruned `mem2reg` (pruned SSA) and `phi` cleanup.
//!
//! Algorithm (per function):
//! 1. all slots are promotable (the IR never takes the address of a slot);
//! 2. liveness per slot: `live_in[b][s]` (use exposed before any `store` in the block);
//! 3. iterated dominance frontiers of the definitions of each slot; a `phi` is only
//!    placed in blocks where the slot is live on entry (pruned SSA);
//! 4. renaming by DFS over the dominator tree, with a stack of values per slot;
//! 5. cleanup: trivial `phi` (all values equal, ignoring itself) and
//!    dead `phi`, including `phi` cycles without real users.
//!
//! `Value::Undef` is not used to hide uninitialised variables: the language
//! requires initialisation (`let` always takes a value) and liveness guarantees that
//! no read sees a slot without a definition. If such a read exists,
//! `mem2reg` refuses the function with an internal error instead of inventing a value.

use super::cfg::Cfg;
use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SsaStats {
    /// Slots with accesses that `mem2reg` converted to SSA temporaries.
    pub slots_promoted: usize,
    /// Slots without any access: eliminated for having no observable effects (they are not "promoted").
    pub slots_unused_removed: usize,
    /// Slots that remain because they are not promotable (always 0 as long as there are no addresses).
    pub slots_remaining: usize,
    pub phis_inserted: usize,
    pub loads_removed: usize,
    pub stores_removed: usize,
    pub trivial_phis: usize,
    pub dead_phis: usize,
    pub dead_insts: usize,
}

impl SsaStats {
    fn add(&mut self, o: &SsaStats) {
        self.slots_promoted += o.slots_promoted;
        self.slots_unused_removed += o.slots_unused_removed;
        self.slots_remaining += o.slots_remaining;
        self.phis_inserted += o.phis_inserted;
        self.loads_removed += o.loads_removed;
        self.stores_removed += o.stores_removed;
        self.trivial_phis += o.trivial_phis;
        self.dead_phis += o.dead_phis;
        self.dead_insts += o.dead_insts;
    }
}

/// Promotes all slots of all functions to SSA temporaries.
pub fn mem2reg(m: &mut Module) -> Result<SsaStats, String> {
    let mut total = SsaStats::default();
    for f in m.funcs.iter_mut().filter(|f| !f.external) {
        let s = mem2reg_func(f)?;
        total.add(&s);
    }
    Ok(total)
}

pub fn mem2reg_func(f: &mut Func) -> Result<SsaStats, String> {
    let mut stats = SsaStats::default();
    let nslots = f.slots.len();
    let nb = f.blocks.len();
    let cfg = Cfg::build(f);
    if let Some(b) = cfg.reachable.iter().position(|r| !r) {
        return Err(format!("mem2reg: `{}` has the unreachable block bb{b}", f.name));
    }

    // ---- 1. exposed uses, definitions and touched slots ----
    let mut ue = vec![vec![false; nslots]; nb];
    let mut kill = vec![vec![false; nslots]; nb];
    let mut def_blocks: Vec<Vec<BlockId>> = vec![Vec::new(); nslots];
    let mut touched = vec![false; nslots];
    for (bi, b) in f.blocks.iter().enumerate() {
        for inst in &b.insts {
            match inst {
                Inst::Load { slot, .. } => {
                    touched[*slot] = true;
                    if !kill[bi][*slot] {
                        ue[bi][*slot] = true;
                    }
                }
                Inst::Store { slot, .. } => {
                    touched[*slot] = true;
                    if !kill[bi][*slot] {
                        kill[bi][*slot] = true;
                        def_blocks[*slot].push(bi);
                    }
                }
                _ => {}
            }
        }
    }
    stats.slots_promoted = touched.iter().filter(|t| **t).count();
    stats.slots_unused_removed = nslots - stats.slots_promoted;

    // ---- 2. liveness: live_in[b][s] ----
    let mut live_in = vec![vec![false; nslots]; nb];
    let mut changed = true;
    while changed {
        changed = false;
        for &b in cfg.rpo.iter().rev() {
            for s in 0..nslots {
                let out = cfg.succs[b].iter().any(|&x| live_in[x][s]);
                let v = ue[b][s] || (out && !kill[b][s]);
                if v != live_in[b][s] {
                    live_in[b][s] = v;
                    changed = true;
                }
            }
        }
    }

    // ---- 3. pruned phi placement ----
    let mut phi_at: Vec<Vec<(SlotId, TempId)>> = vec![Vec::new(); nb];
    for s in 0..nslots {
        if def_blocks[s].is_empty() {
            continue;
        }
        let mut has_idf = vec![false; nb];
        let mut queued = vec![false; nb];
        let mut work = def_blocks[s].clone();
        for &d in &work {
            queued[d] = true;
        }
        while let Some(d) = work.pop() {
            for &y in &cfg.df[d] {
                if !has_idf[y] {
                    has_idf[y] = true;
                    if live_in[y][s] {
                        phi_at[y].push((s, f.ntemps));
                        f.ntemps += 1;
                        stats.phis_inserted += 1;
                    }
                    if !queued[y] {
                        queued[y] = true;
                        work.push(y);
                    }
                }
            }
        }
    }
    for (bi, phis) in phi_at.iter_mut().enumerate() {
        phis.sort();
        let mut head: Vec<Inst> = phis
            .iter()
            .map(|&(s, t)| Inst::Phi { dst: t, ty: f.slots[s], incoming: Vec::new() })
            .collect();
        head.append(&mut f.blocks[bi].insts);
        f.blocks[bi].insts = head;
    }

    // ---- 4. renaming over the dominator tree ----
    enum Step {
        Enter(BlockId),
        Exit(Vec<SlotId>),
    }
    let uninit = |f: &Func, s: SlotId, b: BlockId| {
        format!(
            "mem2reg: `{}`: slot `{}` (s{s}) is read in bb{b} on a path where it was never written",
            f.name, f.slot_names[s]
        )
    };
    let mut cur: Vec<Vec<Value>> = vec![Vec::new(); nslots];
    let mut repl: HashMap<TempId, Value> = HashMap::new();
    let mut stack = vec![Step::Enter(0)];
    while let Some(step) = stack.pop() {
        let b = match step {
            Step::Exit(pushed) => {
                for s in pushed {
                    cur[s].pop();
                }
                continue;
            }
            Step::Enter(b) => b,
        };
        let mut pushed = Vec::new();
        for &(s, t) in &phi_at[b] {
            cur[s].push(Value::Temp(t));
            pushed.push(s);
        }
        let old = std::mem::take(&mut f.blocks[b].insts);
        let mut new = Vec::with_capacity(old.len());
        for mut inst in old {
            match &inst {
                Inst::Load { dst, slot } => {
                    let Some(v) = cur[*slot].last().copied() else {
                        return Err(uninit(f, *slot, b));
                    };
                    repl.insert(*dst, v);
                    stats.loads_removed += 1;
                }
                Inst::Store { slot, val } => {
                    let v = resolve(&repl, *val);
                    cur[*slot].push(v);
                    pushed.push(*slot);
                    stats.stores_removed += 1;
                }
                _ => {
                    map_inst_operands(&mut inst, |v| resolve(&repl, v));
                    new.push(inst);
                }
            }
        }
        f.blocks[b].insts = new;
        if let Some(t) = &mut f.blocks[b].term {
            map_term_operands(t, |v| resolve(&repl, v));
        }
        // phi entries of the successors: the current value at the end of this block
        for &s in &cfg.succs[b] {
            for (k, &(slot, _)) in phi_at[s].iter().enumerate() {
                let Some(v) = cur[slot].last().copied() else {
                    return Err(uninit(f, slot, s));
                };
                if let Inst::Phi { incoming, .. } = &mut f.blocks[s].insts[k] {
                    incoming.push((b, v));
                }
            }
        }
        stack.push(Step::Exit(pushed));
        for &c in cfg.children[b].iter().rev() {
            stack.push(Step::Enter(c));
        }
    }

    for b in &mut f.blocks {
        for inst in &mut b.insts {
            if let Inst::Phi { incoming, .. } = inst {
                incoming.sort_by_key(|(p, _)| *p);
            }
            map_inst_operands(inst, |v| resolve(&repl, v));
        }
        if let Some(t) = &mut b.term {
            map_term_operands(t, |v| resolve(&repl, v));
        }
    }
    f.slots.clear();
    f.slot_names.clear();

    // ---- 5. cleanup ----
    let (t, d, x) = cleanup_full(f);
    stats.trivial_phis = t;
    stats.dead_phis = d;
    stats.dead_insts = x;
    Ok(stats)
}

/// Removes trivial `phi` and dead `phi`; returns `(trivial, dead)`.
pub fn cleanup_phis(f: &mut Func) -> (usize, usize) {
    let (t, d, _) = cleanup_full(f);
    (t, d)
}

/// Like `cleanup_phis`, and also returns how many pure instructions became unused.
fn cleanup_full(f: &mut Func) -> (usize, usize, usize) {
    let t = simplify_trivial_phis(f);
    let (d, x) = remove_dead_defs(f);
    (t, d, x)
}

/// `phi` whose values (ignoring itself) are all equal are replaced
/// by that value; repeats until there are none left (the replacement can make others trivial).
pub fn simplify_trivial_phis(f: &mut Func) -> usize {
    let mut removed = 0;
    loop {
        let mut repl: HashMap<TempId, Value> = HashMap::new();
        for b in &f.blocks {
            for inst in &b.insts {
                let Inst::Phi { dst, incoming, .. } = inst else { continue };
                let mut same: Option<Value> = None;
                let mut trivial = true;
                for (_, v) in incoming {
                    let v = resolve(&repl, *v);
                    if v == Value::Temp(*dst) {
                        continue;
                    }
                    match same {
                        None => same = Some(v),
                        Some(s) if s == v => {}
                        Some(_) => {
                            trivial = false;
                            break;
                        }
                    }
                }
                if let (true, Some(s)) = (trivial, same) {
                    repl.insert(*dst, s);
                }
            }
        }
        if repl.is_empty() {
            return removed;
        }
        removed += repl.len();
        for b in &mut f.blocks {
            b.insts.retain(|i| !matches!(i, Inst::Phi { dst, .. } if repl.contains_key(dst)));
            for i in &mut b.insts {
                map_inst_operands(i, |v| resolve(&repl, v));
            }
            if let Some(t) = &mut b.term {
                map_term_operands(t, |v| resolve(&repl, v));
            }
        }
    }
}

/// Removes `phi` without real users, including cycles of `phi` that only use each
/// other, and the pure instructions that only they used (so as not to leave dangling operands).
/// Returns `(phi removed, other instructions removed)`.
pub fn remove_dead_defs(f: &mut Func) -> (usize, usize) {
    let live = live_temps(f);
    let (mut phis, mut others) = (0, 0);
    for b in &mut f.blocks {
        b.insts.retain(|i| match i {
            Inst::Store { .. } | Inst::Call { .. } => true,
            _ => match i.dst() {
                Some(d) if !live.contains(&d) => {
                    if matches!(i, Inst::Phi { .. }) {
                        phis += 1;
                    } else {
                        others += 1;
                    }
                    false
                }
                _ => true,
            },
        });
    }
    (phis, others)
}

/// Temporaries with a real user: reachable (through pure instructions and `phi`)
/// from `store`, `call` and terminators.
pub fn live_temps(f: &Func) -> HashSet<TempId> {
    fn mark(live: &mut HashSet<TempId>, work: &mut Vec<TempId>, v: Value) {
        if let Value::Temp(t) = v {
            if live.insert(t) {
                work.push(t);
            }
        }
    }
    let mut live = HashSet::new();
    let mut work = Vec::new();
    let mut pure_ops: HashMap<TempId, Vec<Value>> = HashMap::new();
    for b in &f.blocks {
        for i in &b.insts {
            match i {
                Inst::Store { .. } | Inst::Call { .. } => {
                    for v in i.operands() {
                        mark(&mut live, &mut work, v);
                    }
                }
                _ => {
                    if let Some(d) = i.dst() {
                        pure_ops.insert(d, i.operands());
                    }
                }
            }
        }
        if let Some(t) = &b.term {
            for v in t.operands() {
                mark(&mut live, &mut work, v);
            }
        }
    }
    while let Some(t) = work.pop() {
        if let Some(ops) = pure_ops.get(&t) {
            for v in ops.clone() {
                mark(&mut live, &mut work, v);
            }
        }
    }
    live
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::verify::{verify, verify_promoted};

    fn c(n: i64) -> Value {
        Value::ConstInt(n, Ty::I32)
    }

    fn t(n: TempId) -> Value {
        Value::Temp(n)
    }

    fn bin(dst: TempId, op: BinKind, lhs: Value, rhs: Value) -> Inst {
        Inst::Bin { dst, op, ty: Ty::I32, lhs, rhs }
    }

    fn less(dst: TempId, lhs: Value, rhs: Value) -> Inst {
        Inst::Cmp { dst, op: CmpKind::Lt, ty: Ty::I32, lhs, rhs }
    }

    fn load(dst: TempId, slot: SlotId) -> Inst {
        Inst::Load { dst, slot }
    }

    fn store(slot: SlotId, val: Value) -> Inst {
        Inst::Store { slot, val }
    }

    fn branch(cond: Value, then_bb: BlockId, else_bb: BlockId) -> Term {
        Term::CondBr { cond, then_bb, else_bb }
    }

    /// `fn h(bool) -> i32` with `nslots` slots of type i32.
    fn slotted(nslots: usize, blocks: Vec<(Vec<Inst>, Term)>) -> Func {
        let ntemps = blocks.iter().flat_map(|b| &b.0).filter_map(|i| i.dst()).max().map_or(0, |d| d + 1);
        Func {
            name: "h".into(),
            external: false,
            live: Vec::new(),
            fallible: false,
            params: vec![Ty::Bool],
            ret: Ty::I32,
            slots: vec![Ty::I32; nslots],
            slot_names: (0..nslots).map(|i| format!("v{i}")).collect(),
            ntemps,
            blocks: blocks.into_iter().map(|(insts, t)| Block { insts, term: Some(t) }).collect(),
        }
    }

    fn hand(blocks: Vec<(Vec<Inst>, Term)>) -> Func {
        slotted(0, blocks)
    }

    /// `mem2reg` over a module with just this function, verified before and after.
    fn promoted(f: Func) -> (Func, SsaStats) {
        let mut m = Module { funcs: vec![f], strings: vec![], files: vec![] };
        verify(&m).unwrap_or_else(|e| panic!("the test built invalid IR: {e}\n{m}"));
        let st = mem2reg(&mut m).unwrap();
        verify_promoted(&m).unwrap_or_else(|e| panic!("{e}\n{m}"));
        (m.funcs.remove(0), st)
    }

    fn count(f: &Func, p: impl Fn(&Inst) -> bool) -> usize {
        f.blocks.iter().flat_map(|b| b.insts.iter()).filter(|i| p(i)).count()
    }

    fn phis(f: &Func) -> usize {
        count(f, |i| matches!(i, Inst::Phi { .. }))
    }

    #[test]
    fn straight_line_needs_no_phi_and_no_memory() {
        // x = 1; y = x + 2; return y * 3
        let (f, st) = promoted(slotted(
            2,
            vec![(
                vec![
                    store(0, c(1)),
                    load(0, 0),
                    bin(1, BinKind::Add, t(0), c(2)),
                    store(1, t(1)),
                    load(2, 1),
                    bin(3, BinKind::Mul, t(2), c(3)),
                ],
                Term::Ret(Some(t(3))),
            )],
        ));
        assert_eq!((st.phis_inserted, st.slots_promoted, st.loads_removed, st.stores_removed), (0, 2, 2, 2), "{st:?}");
        assert_eq!(count(&f, |i| matches!(i, Inst::Load { .. } | Inst::Store { .. })), 0, "{f}");
        assert!(f.slots.is_empty());
    }

    #[test]
    fn if_join_gets_one_phi() {
        // x = 1; if p { x = 2 }; return x
        let (f, st) = promoted(slotted(
            1,
            vec![
                (vec![store(0, c(1))], branch(Value::Param(0), 1, 2)),
                (vec![store(0, c(2))], Term::Br(2)),
                (vec![load(0, 0)], Term::Ret(Some(t(0)))),
            ],
        ));
        assert_eq!((phis(&f), st.phis_inserted), (1, 1), "{f}");
        let Inst::Phi { dst, incoming, .. } = &f.blocks[2].insts[0] else { panic!("{f}") };
        assert_eq!(incoming, &vec![(0, c(1)), (1, c(2))], "{f}");
        assert!(matches!(f.blocks[2].term, Some(Term::Ret(Some(Value::Temp(r)))) if r == *dst), "{f}");
    }

    #[test]
    fn loop_header_phi_for_each_loop_carried_variable() {
        // i = 0; s = 0; while i < 10 { s = s + i; i = i + 1 }; return s
        let (f, _) = promoted(slotted(
            2,
            vec![
                (vec![store(0, c(0)), store(1, c(0))], Term::Br(1)),
                (vec![load(0, 0), less(1, t(0), c(10))], branch(t(1), 2, 3)),
                (
                    vec![
                        load(2, 1),
                        load(3, 0),
                        bin(4, BinKind::Add, t(2), t(3)),
                        store(1, t(4)),
                        load(5, 0),
                        bin(6, BinKind::Add, t(5), c(1)),
                        store(0, t(6)),
                    ],
                    Term::Br(1),
                ),
                (vec![load(7, 1)], Term::Ret(Some(t(7)))),
            ],
        ));
        assert_eq!(phis(&f), 2, "{f}");
        assert!(f.blocks[1].insts[..2].iter().all(|i| matches!(i, Inst::Phi { .. })), "{f}");
    }

    #[test]
    fn variable_local_to_loop_body_gets_no_phi_pruned() {
        // i = 0; while i < 4 { x = i * 2; i = x + 1 }; return i
        // `x` is born and dies in each iteration: minimal SSA would put a phi in the header, pruned does not
        let (f, st) = promoted(slotted(
            2,
            vec![
                (vec![store(0, c(0))], Term::Br(1)),
                (vec![load(0, 0), less(1, t(0), c(4))], branch(t(1), 2, 3)),
                (
                    vec![
                        load(2, 0),
                        bin(3, BinKind::Mul, t(2), c(2)),
                        store(1, t(3)),
                        load(4, 1),
                        bin(5, BinKind::Add, t(4), c(1)),
                        store(0, t(5)),
                    ],
                    Term::Br(1),
                ),
                (vec![load(6, 0)], Term::Ret(Some(t(6)))),
            ],
        ));
        // only `i`, and the other one is not even inserted
        assert_eq!((phis(&f), st.phis_inserted), (1, 1), "{f}");
    }

    #[test]
    fn unused_slot_is_not_promoted_and_dead_store_vanishes() {
        // s0 is only written, s1 is never accessed
        let (f, st) = promoted(slotted(2, vec![(vec![store(0, c(5))], Term::Ret(Some(c(1))))]));
        assert_eq!((st.phis_inserted, st.slots_promoted, st.slots_unused_removed), (0, 1, 1), "{st:?}");
        assert!(f.slots.is_empty() && f.slot_names.is_empty() && f.blocks[0].insts.is_empty(), "{f}");
    }

    #[test]
    fn promoted_module_passes_the_plain_verifier_too() {
        // a = 1; b = 0; while a < 100 { if a % 2 == 0 { b = b + a }; a = a + 1 }; return b
        let even = Inst::Cmp { dst: 4, op: CmpKind::Eq, ty: Ty::I32, lhs: t(3), rhs: c(0) };
        let (f, _) = promoted(slotted(
            2,
            vec![
                (vec![store(0, c(1)), store(1, c(0))], Term::Br(1)),
                (vec![load(0, 0), less(1, t(0), c(100))], branch(t(1), 2, 5)),
                (vec![load(2, 0), bin(3, BinKind::Rem, t(2), c(2)), even], branch(t(4), 3, 4)),
                (vec![load(5, 1), load(6, 0), bin(7, BinKind::Add, t(5), t(6)), store(1, t(7))], Term::Br(4)),
                (vec![load(8, 0), bin(9, BinKind::Add, t(8), c(1)), store(0, t(9))], Term::Br(1)),
                (vec![load(10, 1)], Term::Ret(Some(t(10)))),
            ],
        ));
        // `a` and `b` in the header, `b` again after the `if`
        assert_eq!(phis(&f), 3, "{f}");
        let m = Module { funcs: vec![f], strings: vec![], files: vec![] };
        verify(&m).unwrap();
    }

    #[test]
    fn reads_without_a_definition_are_refused() {
        // if p { x = 1 }; return x
        let mut f = slotted(
            1,
            vec![
                (vec![], branch(Value::Param(0), 1, 2)),
                (vec![store(0, c(1))], Term::Br(2)),
                (vec![load(0, 0)], Term::Ret(Some(t(0)))),
            ],
        );
        let e = mem2reg_func(&mut f).unwrap_err();
        assert!(e.contains("never written") && e.contains("v0"), "{e}");
        // and so are unreachable blocks
        let mut f = hand(vec![(vec![], Term::Ret(Some(c(0)))), (vec![], Term::Ret(Some(c(1))))]);
        assert!(mem2reg_func(&mut f).unwrap_err().contains("unreachable block bb1"));
    }

    #[test]
    fn trivial_phi_chain_is_eliminated() {
        // phi a = [bb0: 1, bb2: a] -> 1
        let mut f = hand(vec![
            (vec![], Term::Br(1)),
            (
                vec![Inst::Phi { dst: 0, ty: Ty::I32, incoming: vec![(0, c(1)), (2, Value::Temp(0))] }],
                Term::CondBr { cond: Value::Param(0), then_bb: 2, else_bb: 3 },
            ),
            (vec![], Term::Br(1)),
            (vec![], Term::Ret(Some(Value::Temp(0)))),
        ]);
        let (t, d) = cleanup_phis(&mut f);
        assert_eq!((t, d), (1, 0), "{f}");
        assert!(matches!(f.blocks[3].term, Some(Term::Ret(Some(Value::ConstInt(1, _))))), "{f}");
    }

    #[test]
    fn dead_phi_cycle_is_eliminated_entirely() {
        // %0 = phi [bb0: 1, bb2: %1]; %1 = add %0, 1 -- nobody uses %0/%1 outside the cycle
        let mut f = hand(vec![
            (vec![], Term::Br(1)),
            (
                vec![Inst::Phi { dst: 0, ty: Ty::I32, incoming: vec![(0, c(1)), (2, Value::Temp(1))] }],
                Term::CondBr { cond: Value::Param(0), then_bb: 2, else_bb: 3 },
            ),
            (
                vec![Inst::Bin { dst: 1, op: BinKind::Add, ty: Ty::I32, lhs: Value::Temp(0), rhs: c(1) }],
                Term::Br(1),
            ),
            (vec![], Term::Ret(Some(c(0)))),
        ]);
        let (t, d) = cleanup_phis(&mut f);
        assert_eq!((t, d), (0, 1), "{f}");
        assert_eq!(count(&f, |i| matches!(i, Inst::Phi { .. })), 0);
    }

    #[test]
    fn mutually_dependent_dead_phis_are_removed() {
        // two phis that only use each other
        let mut f = hand2();
        let (_, d) = cleanup_phis(&mut f);
        assert_eq!(d, 2, "{f}");
    }

    fn hand2() -> Func {
        hand(vec![
            (vec![], Term::Br(1)),
            (
                vec![
                    Inst::Phi { dst: 0, ty: Ty::I32, incoming: vec![(0, c(1)), (2, Value::Temp(1))] },
                    Inst::Phi { dst: 1, ty: Ty::I32, incoming: vec![(0, c(2)), (2, Value::Temp(0))] },
                ],
                Term::CondBr { cond: Value::Param(0), then_bb: 2, else_bb: 3 },
            ),
            (vec![], Term::Br(1)),
            (vec![], Term::Ret(Some(c(0)))),
        ])
    }
}
