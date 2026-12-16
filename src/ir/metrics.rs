//! Simple Fogu IR metrics (to compare before/after the optimisations).

use super::*;
use std::fmt;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Metrics {
    pub funcs: usize,
    pub blocks: usize,
    pub insts: usize,
    pub phis: usize,
    pub loads: usize,
    pub stores: usize,
    pub calls: usize,
    pub branches: usize,
    pub slots: usize,
    /// Assigned temporary IDs (`ntemps`); there is no renumbering.
    pub temps_allocated: usize,
    /// Temporaries with a definition (an instruction with `dst`) in the function.
    pub temps_live: usize,
    /// Assigned IDs without a definition (leftovers of removed instructions).
    pub temps_dead: usize,
}

impl Metrics {
    pub fn of(m: &Module) -> Metrics {
        let mut x = Metrics::default();
        for f in m.funcs.iter().filter(|f| !f.external) {
            x.funcs += 1;
            x.slots += f.slots.len();
            x.temps_allocated += f.ntemps;
            let mut defined = std::collections::HashSet::new();
            for b in &f.blocks {
                x.blocks += 1;
                if matches!(b.term, Some(Term::CondBr { .. })) {
                    x.branches += 1;
                }
                for i in &b.insts {
                    x.insts += 1;
                    if let Some(d) = i.dst() {
                        defined.insert(d);
                    }
                    match i {
                        Inst::Phi { .. } => x.phis += 1,
                        Inst::Load { .. } => x.loads += 1,
                        Inst::Store { .. } => x.stores += 1,
                        Inst::Call { .. } => x.calls += 1,
                        _ => {}
                    }
                }
            }
            x.temps_live += defined.len();
            x.temps_dead += f.ntemps.saturating_sub(defined.len());
        }
        x
    }
}

impl fmt::Display for Metrics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "funcs={} blocks={} insts={} phis={} loads={} stores={} calls={} condbr={} slots={} temps(alloc/live/dead)={}/{}/{}",
            self.funcs, self.blocks, self.insts, self.phis, self.loads, self.stores, self.calls, self.branches, self.slots, self.temps_allocated, self.temps_live, self.temps_dead
        )
    }
}
