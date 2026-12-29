//! Control-flow graph: predecessors, RPO order, dominators
//! (Cooper-Harvey-Kennedy) and dominance frontiers.

use super::*;

const NONE: usize = usize::MAX;

#[derive(Debug, Clone)]
pub struct Cfg {
    pub preds: Vec<Vec<BlockId>>,
    pub succs: Vec<Vec<BlockId>>,
    pub reachable: Vec<bool>,
    /// Reachable blocks in reverse post-order (block 0 comes first).
    pub rpo: Vec<BlockId>,
    /// Immediate dominator (`idom[0] == 0`; `usize::MAX` if unreachable).
    pub idom: Vec<usize>,
    /// Children in the dominator tree.
    pub children: Vec<Vec<BlockId>>,
    /// Dominance frontier of each block.
    pub df: Vec<Vec<BlockId>>,
}

impl Cfg {
    pub fn build(f: &Func) -> Cfg {
        let n = f.blocks.len();
        let mut succs: Vec<Vec<BlockId>> = vec![Vec::new(); n];
        for (i, b) in f.blocks.iter().enumerate() {
            if let Some(t) = &b.term {
                for s in t.successors() {
                    if s < n && !succs[i].contains(&s) {
                        succs[i].push(s);
                    }
                }
            }
        }
        let mut preds: Vec<Vec<BlockId>> = vec![Vec::new(); n];
        for (i, ss) in succs.iter().enumerate() {
            for &s in ss {
                preds[s].push(i);
            }
        }

        // iterative DFS: post-order from block 0
        let mut reachable = vec![false; n];
        let mut post = Vec::new();
        if n > 0 {
            let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
            reachable[0] = true;
            while let Some(&mut (node, ref mut next)) = stack.last_mut() {
                if *next < succs[node].len() {
                    let s = succs[node][*next];
                    *next += 1;
                    if !reachable[s] {
                        reachable[s] = true;
                        stack.push((s, 0));
                    }
                } else {
                    post.push(node);
                    stack.pop();
                }
            }
        }
        let rpo: Vec<BlockId> = post.iter().rev().copied().collect();
        let mut rpo_idx = vec![NONE; n];
        for (i, b) in rpo.iter().enumerate() {
            rpo_idx[*b] = i;
        }

        let mut idom = vec![NONE; n];
        if n > 0 {
            idom[0] = 0;
        }
        let mut changed = true;
        while changed {
            changed = false;
            for &b in rpo.iter().skip(1) {
                let mut new_idom = NONE;
                for &p in &preds[b] {
                    if !reachable[p] || idom[p] == NONE {
                        continue;
                    }
                    new_idom = if new_idom == NONE {
                        p
                    } else {
                        let (mut a, mut c) = (p, new_idom);
                        while a != c {
                            while rpo_idx[a] > rpo_idx[c] {
                                a = idom[a];
                            }
                            while rpo_idx[c] > rpo_idx[a] {
                                c = idom[c];
                            }
                        }
                        a
                    };
                }
                if new_idom != idom[b] {
                    idom[b] = new_idom;
                    changed = true;
                }
            }
        }

        let mut children = vec![Vec::new(); n];
        for &b in rpo.iter().skip(1) {
            children[idom[b]].push(b);
        }
        let mut df: Vec<Vec<BlockId>> = vec![Vec::new(); n];
        for &b in &rpo {
            let ps: Vec<BlockId> = preds[b].iter().copied().filter(|p| reachable[*p]).collect();
            if ps.len() < 2 {
                continue;
            }
            for p in ps {
                let mut runner = p;
                while runner != idom[b] {
                    if !df[runner].contains(&b) {
                        df[runner].push(b);
                    }
                    runner = idom[runner];
                }
            }
        }
        Cfg { preds, succs, reachable, rpo, idom, children, df }
    }

    /// `a` dominates `b` (every block dominates itself).
    pub fn dominates(&self, a: BlockId, b: BlockId) -> bool {
        if !self.reachable[a] || !self.reachable[b] {
            return false;
        }
        let mut x = b;
        loop {
            if x == a {
                return true;
            }
            if x == 0 {
                return false;
            }
            x = self.idom[x];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a function with only the shape of the graph: `edges[i]` = targets of block i.
    fn shape(edges: &[&[usize]]) -> Func {
        let blocks = edges
            .iter()
            .map(|e| Block {
                insts: vec![],
                term: Some(match e.len() {
                    0 => Term::Unreachable,
                    1 => Term::Br(e[0]),
                    _ => Term::CondBr { cond: Value::ConstBool(true), then_bb: e[0], else_bb: e[1] },
                }),
            })
            .collect();
        Func {
            name: "t".into(),
            external: false,
            fallible: false,
                live: Vec::new(),
            params: vec![],
            ret: Ty::I32,
            slots: vec![],
            slot_names: vec![],
            ntemps: 0,
            blocks,
        }
    }

    #[test]
    fn diamond() {
        // 0 -> 1,2 ; 1 -> 3 ; 2 -> 3
        let c = Cfg::build(&shape(&[&[1, 2], &[3], &[3], &[]]));
        assert_eq!(c.idom, vec![0, 0, 0, 0]);
        assert_eq!(c.df[1], vec![3]);
        assert_eq!(c.df[2], vec![3]);
        assert!(c.df[0].is_empty() && c.df[3].is_empty());
        assert!(c.dominates(0, 3) && !c.dominates(1, 3) && c.dominates(3, 3));
        assert_eq!(c.preds[3], vec![1, 2]);
        assert_eq!(c.rpo[0], 0);
        assert_eq!(*c.rpo.last().unwrap(), 3);
    }

    #[test]
    fn loop_with_exit() {
        // 0 -> 1 ; 1 -> 2,3 ; 2 -> 1 ; 3 end
        let c = Cfg::build(&shape(&[&[1], &[2, 3], &[1], &[]]));
        assert_eq!(c.idom, vec![0, 0, 1, 1]);
        assert_eq!(c.df[2], vec![1]); // the loop body has the header in its frontier
        assert_eq!(c.df[1], vec![1]); // so does the header (back edge)
        assert!(c.dominates(1, 2) && c.dominates(1, 3) && !c.dominates(2, 3));
        let mut ch = c.children[1].clone();
        ch.sort();
        assert_eq!(ch, vec![2, 3]);
    }

    #[test]
    fn unreachable_blocks_are_flagged() {
        let c = Cfg::build(&shape(&[&[1], &[], &[1]]));
        assert_eq!(c.reachable, vec![true, true, false]);
        assert_eq!(c.idom[2], usize::MAX);
        assert!(!c.dominates(2, 1));
    }

    #[test]
    fn nested_diamonds_and_irreducible_shape() {
        // 0 -> 1,2 ; 1 -> 3,4 ; 2 -> 4 ; 3 -> 5 ; 4 -> 5
        let c = Cfg::build(&shape(&[&[1, 2], &[3, 4], &[4], &[5], &[5], &[]]));
        assert_eq!(c.idom, vec![0, 0, 0, 1, 0, 0]);
        assert_eq!(c.df[3], vec![5]);
        assert_eq!(c.df[1], vec![4, 5]);
        assert_eq!(c.df[2], vec![4]);
    }
}
