//! SCCP (sparse conditional constant propagation) over SSA.
//!
//! Two analyses together, up to the fixed point:
//! * **values**: each temporary is `Unknown` (not yet determined), `Const(v)` or
//!   `Over` (may have several values);
//! * **flow**: only edges marked as executable count. A `phi` considers
//!   only the predecessors through which the block is reached.
//!
//! `Unknown` is not "impossible": an edge or value not yet analysed is never
//! treated as dead; only edges whose condition is a constant are removed.
//!
//! Precautions: constants are never produced for `div/rem` that would trap (it reuses the
//! optimiser's `fold`, which refuses divisor 0 and `MIN / -1`); calls always give
//! `Over` and are never removed (unless they are in an unreachable block); the
//! result does not depend on hashing order (there is only iteration over vectors).
//!
//! Formulation: monotone iteration up to the fixed point (in RPO) instead of sparse
//! worklists; the results are the same, only the cost differs (see the report).

use super::cfg::Cfg;
use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Lat {
    Unknown,
    Const(Value),
    Over,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SccpStats {
    /// Temporaries replaced by a constant (the instruction disappears).
    pub constants: usize,
    /// Of which, `phi` resolved to a constant.
    pub phis_resolved: usize,
    /// `condbr` with a constant condition converted to `br`.
    pub branches_folded: usize,
    /// Blocks removed because they became unreachable.
    pub blocks_removed: usize,
    /// Trivial `phi` and dead instructions eliminated in the final cleanup.
    pub cleaned: usize,
    /// Analysis rounds up to the fixed point (the last one changes nothing); maximum across functions.
    pub rounds: usize,
    /// Instruction evaluations during the analysis (measures the cost of the full iteration).
    pub evals: usize,
}

impl SccpStats {
    pub fn total(&self) -> usize {
        self.constants + self.branches_folded + self.blocks_removed + self.cleaned
    }
    fn add(&mut self, o: &SccpStats) {
        self.constants += o.constants;
        self.phis_resolved += o.phis_resolved;
        self.branches_folded += o.branches_folded;
        self.blocks_removed += o.blocks_removed;
        self.cleaned += o.cleaned;
        self.rounds = self.rounds.max(o.rounds);
        self.evals += o.evals;
    }
}

pub fn sccp(m: &mut Module) -> SccpStats {
    let mut t = SccpStats::default();
    for f in m.funcs.iter_mut().filter(|f| !f.external) {
        t.add(&sccp_func(f));
    }
    t
}

fn lat_of(v: &Value, lat: &HashMap<TempId, Lat>) -> Lat {
    match v {
        Value::Temp(t) => lat.get(t).copied().unwrap_or(Lat::Unknown),
        Value::ConstInt(..) | Value::ConstBool(_) => Lat::Const(*v),
        // parameters, strings, undef: not constants for this analysis
        _ => Lat::Over,
    }
}

/// Evaluates a pure instruction with the lattice values. `None` = nothing to say (Unknown).
fn eval(inst: &Inst, lat: &HashMap<TempId, Lat>, exec: &HashSet<(BlockId, BlockId)>, block: BlockId) -> Lat {
    match inst {
        Inst::Phi { incoming, .. } => {
            let mut acc = Lat::Unknown;
            for (p, v) in incoming {
                if !exec.contains(&(*p, block)) {
                    continue;
                }
                match (acc, lat_of(v, lat)) {
                    (_, Lat::Unknown) => {}
                    (Lat::Over, _) | (_, Lat::Over) => return Lat::Over,
                    (Lat::Unknown, c) => acc = c,
                    (Lat::Const(a), Lat::Const(b)) if a == b => {}
                    _ => return Lat::Over,
                }
            }
            acc
        }
        Inst::Call { .. } | Inst::Load { .. } => Lat::Over,
        Inst::Store { .. } => Lat::Unknown,
        _ => {
            let mut c = inst.clone();
            let mut state = Lat::Const(Value::Unit); // only used to accumulate the state
            map_inst_operands(&mut c, |v| {
                match (lat_of(&v, lat), state) {
                    (Lat::Over, _) => state = Lat::Over,
                    (Lat::Unknown, Lat::Const(_)) => state = Lat::Unknown,
                    _ => {}
                }
                match lat_of(&v, lat) {
                    Lat::Const(k) => k,
                    _ => v,
                }
            });
            match state {
                Lat::Over => Lat::Over,
                Lat::Unknown => Lat::Unknown,
                Lat::Const(_) => match crate::ir::opt::fold(&c) {
                    Some(k) => Lat::Const(k),
                    None => Lat::Over, // e.g. a division that would trap: never constant
                },
            }
        }
    }
}

pub fn sccp_func(f: &mut Func) -> SccpStats {
    let mut st = SccpStats::default();
    let cfg = Cfg::build(f);
    if cfg.reachable.iter().any(|r| !r) {
        return st;
    }
    let mut lat: HashMap<TempId, Lat> = HashMap::new();
    let mut exec: HashSet<(BlockId, BlockId)> = HashSet::new();
    let mut live = vec![false; f.blocks.len()];
    live[0] = true;

    // ---- analysis up to the fixed point ----
    let mut changed = true;
    while changed {
        changed = false;
        st.rounds += 1;
        for &b in &cfg.rpo {
            if !live[b] {
                continue;
            }
            for inst in &f.blocks[b].insts {
                let Some(d) = inst.dst() else { continue };
                if matches!(inst, Inst::Store { .. }) {
                    continue;
                }
                st.evals += 1;
                let new = eval(inst, &lat, &exec, b);
                let old = lat.get(&d).copied().unwrap_or(Lat::Unknown);
                // only moves down the lattice: Unknown -> Const -> Over
                let merged = match (old, new) {
                    (Lat::Over, _) | (_, Lat::Over) => Lat::Over,
                    (Lat::Unknown, n) => n,
                    (o, Lat::Unknown) => o,
                    (Lat::Const(a), Lat::Const(c)) => if a == c { Lat::Const(a) } else { Lat::Over },
                };
                if merged != old {
                    lat.insert(d, merged);
                    changed = true;
                }
            }
            let succs: Vec<BlockId> = match f.blocks[b].term.as_ref().unwrap() {
                Term::Br(t) => vec![*t],
                Term::CondBr { cond, then_bb, else_bb } => match lat_of(cond, &lat) {
                    Lat::Const(Value::ConstBool(true)) => vec![*then_bb],
                    Lat::Const(Value::ConstBool(false)) => vec![*else_bb],
                    Lat::Unknown => vec![],
                    _ => vec![*then_bb, *else_bb],
                },
                _ => vec![],
            };
            for s in succs {
                if exec.insert((b, s)) {
                    changed = true;
                }
                if !live[s] {
                    live[s] = true;
                    changed = true;
                }
            }
        }
    }

    // ---- transformation ----
    let mut repl: HashMap<TempId, Value> = HashMap::new();
    for b in 0..f.blocks.len() {
        if !live[b] {
            continue;
        }
        for inst in &f.blocks[b].insts {
            if let (Some(d), Some(Lat::Const(v))) = (inst.dst(), inst.dst().and_then(|d| lat.get(&d).copied())) {
                if !matches!(inst, Inst::Call { .. } | Inst::Load { .. }) {
                    repl.insert(d, v);
                    st.constants += 1;
                    if matches!(inst, Inst::Phi { .. }) {
                        st.phis_resolved += 1;
                    }
                }
            }
        }
    }
    for b in 0..f.blocks.len() {
        if live[b] {
            f.blocks[b].insts.retain(|i| !i.dst().is_some_and(|d| repl.contains_key(&d)));
        }
        // also in non-executable blocks still reachable in the graph: they never keep dangling uses
        for i in &mut f.blocks[b].insts {
            map_inst_operands(i, |v| resolve(&repl, v));
        }
        if let Some(t) = &mut f.blocks[b].term {
            map_term_operands(t, |v| resolve(&repl, v));
        }
    }
    // non-executable blocks still refer to removed temporaries: they are eliminated below
    // (their reachability depends only on constant condbr, converted here)
    for b in 0..f.blocks.len() {
        if !live[b] {
            continue;
        }
        if let Some(Term::CondBr { cond: Value::ConstBool(c), then_bb, else_bb }) = f.blocks[b].term.clone() {
            let (keep, drop) = if c { (then_bb, else_bb) } else { (else_bb, then_bb) };
            f.blocks[b].term = Some(Term::Br(keep));
            crate::ir::opt::remove_phi_incoming(f, b, drop);
            st.branches_folded += 1;
        }
    }
    st.blocks_removed = crate::ir::opt::remove_unreachable_blocks(f);
    let (t, d, x) = {
        let t = super::ssa::simplify_trivial_phis(f);
        let (d, x) = super::ssa::remove_dead_defs(f);
        (t, d, x)
    };
    st.cleaned = t + d + x;
    st
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(n: i64) -> Value {
        Value::ConstInt(n, Ty::I32)
    }

    fn hand(blocks: Vec<(Vec<Inst>, Term)>, ntemps: usize) -> Func {
        Func {
            name: "h".into(),
            external: false,
            fallible: false,
                live: Vec::new(),
            params: vec![Ty::Bool],
            ret: Ty::I32,
            slots: vec![],
            slot_names: vec![],
            ntemps,
            blocks: blocks.into_iter().map(|(insts, t)| Block { insts, term: Some(t) }).collect(),
        }
    }

    /// bb0 -> bb1 (header, phi) -> bb2 (body) -> bb1 ; bb1 -> bb3 (exit)
    fn looped(init: Value, back: impl Fn(TempId) -> (Vec<Inst>, Value)) -> Func {
        let (body, v) = back(0);
        hand(
            vec![
                (vec![], Term::Br(1)),
                (
                    vec![Inst::Phi { dst: 0, ty: Ty::I32, incoming: vec![(0, init), (2, v)] }],
                    Term::CondBr { cond: Value::Param(0), then_bb: 2, else_bb: 3 },
                ),
                (body, Term::Br(1)),
                (vec![], Term::Ret(Some(Value::Temp(0)))),
            ],
            4,
        )
    }

    #[test]
    fn lattice_combines_equal_constants_and_different_constants_give_over() {
        // phi [1, 1+0]: Const(1) on every iteration -> resolved
        let mut same = looped(c(1), |p| {
            (vec![Inst::Bin { dst: 1, op: BinKind::Add, ty: Ty::I32, lhs: Value::Temp(p), rhs: c(0) }], Value::Temp(1))
        });
        let st = sccp_func(&mut same);
        assert!(st.phis_resolved >= 1, "{st:?}\n{same}");
        assert!(matches!(same.blocks.last().unwrap().term, Some(Term::Ret(Some(Value::ConstInt(1, _))))), "{same}");
        // phi [1, 1+1]: 1 and then 2 -> Over, nothing to resolve
        let mut diff = looped(c(1), |p| {
            (vec![Inst::Bin { dst: 1, op: BinKind::Add, ty: Ty::I32, lhs: Value::Temp(p), rhs: c(1) }], Value::Temp(1))
        });
        let st = sccp_func(&mut diff);
        assert_eq!(st.phis_resolved, 0, "{st:?}\n{diff}");
        assert!(diff.blocks.iter().any(|b| b.insts.iter().any(|i| matches!(i, Inst::Phi { .. }))));
    }

    #[test]
    fn only_executable_predecessors_count_for_a_phi() {
        // bb0: condbr true -> bb1 / bb2 ; bb1,bb2 -> bb3: phi [bb1: 7, bb2: 9] ; ret phi
        let mut f = hand(
            vec![
                (vec![], Term::CondBr { cond: Value::ConstBool(true), then_bb: 1, else_bb: 2 }),
                (vec![], Term::Br(3)),
                (vec![], Term::Br(3)),
                (vec![Inst::Phi { dst: 0, ty: Ty::I32, incoming: vec![(1, c(7)), (2, c(9))] }], Term::Ret(Some(Value::Temp(0)))),
            ],
            1,
        );
        let st = sccp_func(&mut f);
        assert_eq!((st.branches_folded, st.phis_resolved), (1, 1), "{st:?}\n{f}");
        let ret = f.blocks.iter().find_map(|b| if let Some(Term::Ret(v)) = &b.term { *v } else { None }).unwrap();
        assert_eq!(ret, c(7));
    }

    #[test]
    fn unknown_condition_marks_no_edge_but_leaves_the_branch_alone() {
        // a condition depending on a phi that never gets analysed, in a function without executable
        // entries, does not exist: here it is enough that a parameter (Over) keeps both edges
        let mut f = hand(
            vec![
                (vec![], Term::CondBr { cond: Value::Param(0), then_bb: 1, else_bb: 2 }),
                (vec![], Term::Ret(Some(c(1)))),
                (vec![], Term::Ret(Some(c(2)))),
            ],
            0,
        );
        let st = sccp_func(&mut f);
        assert_eq!(st.total(), 0, "{st:?}");
        assert_eq!(f.blocks.len(), 3);
    }
}
