//! Checks that are made once, before a loop, and not at each pass.
//!
//! `v[j]` in `for j in 0..n` looks at each pass whether `j` is inside, and each sum whether it fits in 64 bits. Here a
//! loop gets a second copy without what is known before it begins: that `n` is not more than the length of `v`, that
//! the numbers that go in are small enough for no result to be too large. The conditions are computed in front of the
//! loop; if one is false, the loop as it was written runs, and ends the program at the same place with the same
//! message. So nothing is left unchecked: what changes is when.
//!
//! What makes this possible is what the loop does not do. It has only operations of our own (`harmless`): no call that
//! could change the length of a list, and no write of a handle. The lists that it uses are then the same ones, with the
//! same length, from the first pass to the last.
//!
//! The range of an index is computed twice. As numbers known when compiling (`min`, `max`), under the condition that
//! what goes into the loop is within `LARGE`: they say that no operation overflows. And as values of the program (`lo`,
//! `hi`), which are compared with the length.

use super::cfg::Cfg;
use super::*;
use std::collections::{HashMap, HashSet};

/// The largest number that goes into the arithmetic of a copy: `(i + j) * (i + j + 1)` still fits.
const LARGE: i64 = 1 << 30;
const MAX_BLOCKS: usize = 80;
const MAX_INSTS: usize = 800;

const LIST_AT: &str = "__fogu_list_at";
const LIST_LEN: &str = "__fogu_list_len";
const LIST_ITEM: &str = "__fogu_list_item";
const BYTES_GET: &str = "__fogu_bytes_get";
const BYTES_LEN: &str = "__fogu_bytes_len";
const BYTES_ITEM: &str = "__fogu_bytes_item";
const BYTES_SET: &str = "__fogu_bytes_set";
const BYTES_PUT: &str = "__fogu_bytes_put";

/// The loops that got a copy.
pub fn check_once(m: &mut Module) -> usize {
    inline_short(m);
    let helpers = Helpers {
        list_len: external(m, LIST_LEN, 1),
        list_item: external(m, LIST_ITEM, 2),
        bytes_len: external(m, BYTES_LEN, 1),
        bytes_item: external(m, BYTES_ITEM, 2),
        bytes_put: external(m, BYTES_PUT, 3),
    };
    let results: Vec<bool> = m.funcs.iter().map(gives_live).collect();
    let mut copies = 0;
    for f in m.funcs.iter_mut().filter(|f| !f.external && f.slots.is_empty()) {
        let made = function(f, &helpers, &results);
        if made > 0 {
            // a loop with nothing to check before it is not used any more
            super::opt::remove_unreachable_blocks(f);
        }
        copies += made;
    }
    copies
}

struct Helpers {
    list_len: usize,
    list_item: usize,
    bytes_len: usize,
    bytes_item: usize,
    bytes_put: usize,
}

fn external(m: &mut Module, name: &str, params: usize) -> usize {
    if let Some(i) = m.funcs.iter().position(|f| f.name == name) {
        return i;
    }
    m.funcs.push(Func {
        name: name.into(),
        external: true,
        fallible: false,
        params: vec![Ty::I64; params],
        ret: if name == BYTES_PUT { Ty::Unit } else { Ty::I64 },
        live: Vec::new(),
        slots: Vec::new(),
        slot_names: Vec::new(),
        ntemps: 0,
        blocks: Vec::new(),
    });
    m.funcs.len() - 1
}

/// Is its result the address of a value that is there for sure?
fn gives_live(f: &Func) -> bool {
    f.live.get(f.params.len()).is_some_and(|n| *n > 0) || matches!(f.name.as_str(), "fogu_list_new" | "fogu_struct_new" | "fogu_cell_new" | LIST_AT | LIST_ITEM) || is_live_peek(&f.name)
}

/// A read of a handle that is not nil.
fn is_live_peek(name: &str) -> bool {
    name.starts_with("__fogu_peek.") && name.contains(".handle:")
}

/// Leaves every list and every handle as it was.
fn harmless(name: &str) -> bool {
    let Some(op) = name.strip_prefix("__fogu_") else { return false };
    if let Some(kind) = op.strip_prefix("poke.") {
        return kind.ends_with(".number") || kind.ends_with(".float");
    }
    if let Some(native) = op.strip_prefix("ffi.") {
        return native.starts_with("fogu_math_");
    }
    !(op.starts_with("gstore") || op.starts_with("list_grow"))
}

// ---- functions of one block, where they are called ----

/// `fn at(i: int, j: int): float { return ... }`: what a loop does through it is seen as if it were written there.
fn inline_short(m: &mut Module) {
    for _ in 0..3 {
        let short: Vec<Option<Func>> = m.funcs.iter().enumerate().map(|(i, f)| is_short(f, i).then(|| f.clone())).collect();
        if short.iter().all(Option::is_none) {
            return;
        }
        for f in m.funcs.iter_mut().filter(|f| !f.external) {
            inline_in(f, &short);
        }
    }
}

fn is_short(f: &Func, me: usize) -> bool {
    !f.external
        && !f.fallible
        && f.name != "main"
        && f.slots.is_empty()
        && f.blocks.len() == 1
        && f.blocks[0].insts.len() <= 40
        && matches!(f.blocks[0].term, Some(Term::Ret(_)))
        && f.blocks[0].insts.iter().all(|i| !matches!(i, Inst::Call { callee, name, .. } if *callee == me || !name.starts_with("__fogu_")))
}

fn inline_in(f: &mut Func, short: &[Option<Func>]) {
    let called = |i: &Inst| matches!(i, Inst::Call { callee, .. } if short[*callee].is_some());
    if !f.blocks.iter().flat_map(|b| &b.insts).any(called) {
        return;
    }
    let mut results: HashMap<TempId, Value> = HashMap::new();
    for b in &mut f.blocks {
        let mut out = Vec::with_capacity(b.insts.len());
        for inst in std::mem::take(&mut b.insts) {
            let Inst::Call { dst, callee, args, .. } = &inst else {
                out.push(inst);
                continue;
            };
            let Some(body) = &short[*callee] else {
                out.push(inst);
                continue;
            };
            let first = f.ntemps;
            f.ntemps += body.ntemps;
            let own = |v: Value| match v {
                Value::Temp(t) => Value::Temp(first + t),
                Value::Param(i) => args[i],
                v => v,
            };
            for i in &body.blocks[0].insts {
                let mut i = i.clone();
                map_inst_operands(&mut i, own);
                set_dst(&mut i, |t| first + t);
                out.push(i);
            }
            if let (Some(d), Some(Term::Ret(Some(v)))) = (dst, &body.blocks[0].term) {
                results.insert(*d, own(*v));
            }
        }
        b.insts = out;
    }
    let find = |mut v: Value| {
        while let Value::Temp(t) = v {
            match results.get(&t) {
                Some(to) => v = *to,
                None => break,
            }
        }
        v
    };
    for b in &mut f.blocks {
        b.insts.iter_mut().for_each(|i| map_inst_operands(i, find));
        if let Some(t) = &mut b.term {
            map_term_operands(t, find);
        }
    }
}

fn set_dst(i: &mut Inst, to: impl Fn(TempId) -> TempId) {
    match i {
        Inst::Bin { dst, .. }
        | Inst::Cmp { dst, .. }
        | Inst::Neg { dst, .. }
        | Inst::Not { dst, .. }
        | Inst::Cast { dst, .. }
        | Inst::Load { dst, .. }
        | Inst::Phi { dst, .. }
        | Inst::Call { dst: Some(dst), .. } => *dst = to(*dst),
        Inst::Call { dst: None, .. } | Inst::Store { .. } => {}
    }
}

// ---- loops ----

struct Loop {
    header: BlockId,
    blocks: HashSet<BlockId>,
}

/// The larger ones first.
fn loops(cfg: &Cfg) -> Vec<Loop> {
    let mut found: Vec<Loop> = Vec::new();
    for &latch in &cfg.rpo {
        for &header in cfg.succs[latch].iter().filter(|h| cfg.dominates(**h, latch)) {
            let mut blocks = HashSet::from([header]);
            let mut left = vec![latch];
            while let Some(b) = left.pop() {
                if blocks.insert(b) {
                    left.extend(cfg.preds[b].iter().filter(|p| cfg.reachable[**p]));
                }
            }
            match found.iter_mut().find(|l| l.header == header) {
                Some(l) => l.blocks.extend(blocks),
                None => found.push(Loop { header, blocks }),
            }
        }
    }
    found.sort_by_key(|l| (std::cmp::Reverse(l.blocks.len()), l.header));
    found
}

fn function(f: &mut Func, helpers: &Helpers, results: &[bool]) -> usize {
    let mut seen: HashSet<BlockId> = HashSet::new();
    let mut copies = 0;
    loop {
        // the blocks keep their numbers: a copy adds others
        let cfg = Cfg::build(f);
        let all = loops(&cfg);
        let Some(l) = all.iter().find(|l| !seen.contains(&l.header)) else { return copies };
        seen.insert(l.header);
        let inner = all.iter().any(|o| o.header != l.header && l.blocks.contains(&o.header));
        let Some(plan) = plan(f, &cfg, &all, l, helpers, results, inner) else { continue };
        let first = f.blocks.len();
        if copy(f, &cfg, l, plan, helpers) {
            copies += 1;
            // neither the loops inside this one nor those of the copy need another
            seen.extend(l.blocks.iter().copied().chain(first..f.blocks.len()));
        }
    }
}

/// `for i in start..bound`: `i` starts at a value, a number above 0 is added at each pass, and the body only runs while
/// `i < bound`. Or down: it is taken away, and the body runs while `i > bound`.
struct Counter {
    down: bool,
    start: Value,
    /// Where `start` comes from.
    before: BlockId,
    /// The same at each pass.
    step: Value,
    bound: Value,
    until: Until,
    header: BlockId,
    body: BlockId,
}

#[derive(Clone, Copy, PartialEq)]
enum Until {
    Before,
    With,
    /// `while i != bound`: only one by one, and from the right side, does it get there.
    Equal,
}

struct Facts<'a> {
    f: &'a Func,
    cfg: &'a Cfg,
    inside: &'a HashSet<BlockId>,
    defs: HashMap<TempId, (BlockId, &'a Inst)>,
    counters: HashMap<TempId, Counter>,
    helpers: &'a Helpers,
    results: &'a [bool],
}

#[derive(Clone)]
enum Step {
    Do(Inst),
    /// If it is false, the loop as it was written runs.
    Check(Value),
}

#[derive(Clone, Copy, PartialEq)]
struct Range {
    lo: Value,
    hi: Value,
    min: i128,
    max: i128,
}

/// What goes in front of the loop, and what is known then.
#[derive(Clone, Default)]
struct Plan {
    steps: Vec<Step>,
    ntemps: usize,
    /// Values of the loop that are the same at each pass, and where they are now.
    fixed: HashMap<TempId, Value>,
    ranges: HashMap<TempId, Option<Range>>,
    /// Those that are being looked for: one that needs itself has no answer.
    open: HashSet<TempId>,
    /// The numbers that go in, checked against `LARGE`: is it 0 or more?
    inputs: Vec<(Value, bool)>,
    lengths: Vec<(Value, Value)>,
    /// `a < b` and `a >= b`, already checked.
    checked: Vec<(CmpKind, Value, Value)>,
    /// What replaces a call of the loop, by its result.
    instead: HashMap<TempId, Inst>,
    /// The writes of a byte, by block and position, that need no check.
    puts: HashSet<(BlockId, usize)>,
}

fn number(n: i64) -> Value {
    Value::ConstInt(n, Ty::I64)
}

impl Plan {
    fn temp(&mut self) -> TempId {
        self.ntemps += 1;
        self.ntemps - 1
    }

    fn call(&mut self, callee: usize, name: &str, args: Vec<Value>) -> Value {
        let dst = self.temp();
        self.steps.push(Step::Do(Inst::Call { dst: Some(dst), callee, name: name.into(), args }));
        Value::Temp(dst)
    }

    /// Of numbers whose result fits.
    fn compute(&mut self, op: BinKind, lhs: Value, rhs: Value) -> Value {
        let i = Inst::Bin { dst: 0, op, ty: Ty::I64, lhs, rhs };
        if let Some(v) = super::opt::fold(&i) {
            return v;
        }
        match (op, rhs) {
            (BinKind::Add | BinKind::Sub, Value::ConstInt(0, _)) | (BinKind::Mul | BinKind::Div, Value::ConstInt(1, _)) => return lhs,
            _ => {}
        }
        let dst = self.temp();
        self.steps.push(Step::Do(Inst::Bin { dst, op, ty: Ty::I64, lhs, rhs }));
        Value::Temp(dst)
    }

    /// `None` if it is false for sure.
    fn check(&mut self, op: CmpKind, lhs: Value, rhs: Value) -> Option<()> {
        if self.checked.contains(&(op, lhs, rhs)) {
            return Some(());
        }
        match super::opt::fold(&Inst::Cmp { dst: 0, op, ty: Ty::I64, lhs, rhs }) {
            Some(Value::ConstBool(true)) => return Some(()),
            Some(_) => return None,
            None => {}
        }
        let dst = self.temp();
        self.steps.push(Step::Do(Inst::Cmp { dst, op, ty: Ty::I64, lhs, rhs }));
        self.steps.push(Step::Check(Value::Temp(dst)));
        self.checked.push((op, lhs, rhs));
        Some(())
    }
}

impl Facts<'_> {
    /// The value in front of the loop, if it is the same at each pass and nothing can go wrong by computing it there.
    fn fixed(&self, p: &mut Plan, v: Value) -> Option<Value> {
        let Value::Temp(t) = v else { return Some(v) };
        if let Some(v) = p.fixed.get(&t) {
            return Some(*v);
        }
        let (block, inst) = self.defs.get(&t)?;
        if !self.inside.contains(block) {
            return Some(v);
        }
        let Inst::Call { callee, name, args, .. } = inst else { return None };
        if !p.open.insert(t) {
            return None;
        }
        let found = (|| match name.as_str() {
            name if is_live_peek(name) => {
                let from = self.live(p, args[0])?;
                Some(p.call(*callee, name, vec![from]))
            }
            name if name.starts_with("__fogu_offset.") => {
                let from = self.live(p, args[0])?;
                let Value::ConstInt(..) = args[1] else { return None };
                Some(p.call(*callee, name, vec![from, args[1]]))
            }
            LIST_LEN | BYTES_LEN => {
                let list = self.live(p, args[0])?;
                Some(self.length(p, list, name == LIST_LEN))
            }
            LIST_AT => {
                let (list, i) = self.index(p, args[0], args[1], *block, true)?;
                (i.lo == i.hi).then(|| p.call(self.helpers.list_item, LIST_ITEM, vec![list, i.lo]))
            }
            _ => None,
        })();
        p.open.remove(&t);
        if let Some(v) = found {
            p.fixed.insert(t, v);
        }
        found
    }

    /// The same, of an address where a value is for sure: what is read there may be read before the loop, even if the
    /// loop would not.
    fn live(&self, p: &mut Plan, v: Value) -> Option<Value> {
        if !self.is_live(v, &mut HashSet::new()) {
            return None;
        }
        self.fixed(p, v)
    }

    fn is_live(&self, v: Value, seen: &mut HashSet<TempId>) -> bool {
        let t = match v {
            Value::Temp(t) => t,
            Value::Param(i) => return self.f.live.get(i).is_some_and(|n| *n > 0),
            _ => return false,
        };
        if !seen.insert(t) {
            return true;
        }
        match self.defs.get(&t) {
            Some((_, Inst::Call { name, args, .. })) if name.starts_with("__fogu_offset.") => self.is_live(args[0], seen),
            Some((_, Inst::Call { callee, .. })) => self.results[*callee],
            Some((_, Inst::Phi { incoming, .. })) => incoming.iter().all(|(_, v)| self.is_live(*v, seen)),
            _ => false,
        }
    }

    fn length(&self, p: &mut Plan, list: Value, of_list: bool) -> Value {
        if let Some((_, n)) = p.lengths.iter().find(|(l, _)| *l == list) {
            return *n;
        }
        let (callee, name) = if of_list { (self.helpers.list_len, LIST_LEN) } else { (self.helpers.bytes_len, BYTES_LEN) };
        let n = p.call(callee, name, vec![list]);
        p.lengths.push((list, n));
        n
    }

    /// Checks that `list[i]`, read or written at `at`, is always inside.
    fn index(&self, p: &mut Plan, list: Value, i: Value, at: BlockId, of_list: bool) -> Option<(Value, Range)> {
        let list = self.live(p, list)?;
        let i = self.range(p, i, at)?;
        let length = self.length(p, list, of_list);
        if i.min < 0 {
            p.check(CmpKind::Ge, i.lo, number(0))?;
        }
        p.check(CmpKind::Lt, i.hi, length)?;
        Some((list, i))
    }

    /// Between which values a number is when `at` runs.
    fn range(&self, p: &mut Plan, v: Value, at: BlockId) -> Option<Range> {
        if let Value::ConstInt(n, Ty::I64) = v {
            return Some(Range { lo: v, hi: v, min: n.into(), max: n.into() });
        }
        if let Value::Temp(t) = v {
            if let Some(c) = self.counters.get(&t) {
                // after the loop, and in its condition, it may be the bound
                if !self.cfg.dominates(c.body, at) {
                    return None;
                }
            } else if let Some(r) = p.ranges.get(&t) {
                return *r;
            }
        }
        if let Some(v) = self.fixed(p, v) {
            return self.input(p, v);
        }
        let Value::Temp(t) = v else { return None };
        if let Some(r) = p.ranges.get(&t) {
            return *r;
        }
        if !p.open.insert(t) {
            return None;
        }
        let found = self.range_of(p, t);
        p.open.remove(&t);
        p.ranges.insert(t, found);
        found
    }

    /// Of a number that is there before the loop.
    fn input(&self, p: &mut Plan, v: Value) -> Option<Range> {
        if let Value::ConstInt(n, _) = v {
            return Some(Range { lo: v, hi: v, min: n.into(), max: n.into() });
        }
        let positive = match p.inputs.iter().find(|(i, _)| *i == v) {
            Some((_, positive)) => *positive,
            None => {
                let positive = p.lengths.iter().any(|(_, n)| *n == v);
                if !positive {
                    p.check(CmpKind::Ge, v, number(-LARGE))?;
                }
                p.check(CmpKind::Le, v, number(LARGE))?;
                p.inputs.push((v, positive));
                positive
            }
        };
        Some(Range { lo: v, hi: v, min: if positive { 0 } else { (-LARGE).into() }, max: LARGE.into() })
    }

    /// The same number, 0 or more: if it goes into the loop, that is checked too.
    fn positive(&self, p: &mut Plan, r: Range) -> Option<Range> {
        if r.min >= 0 {
            return Some(r);
        }
        let i = p.inputs.iter().position(|(v, _)| *v == r.lo && *v == r.hi)?;
        p.check(CmpKind::Ge, r.lo, number(0))?;
        p.inputs[i].1 = true;
        Some(Range { min: 0, ..r })
    }

    /// Its step is 1 or more.
    fn moves(&self, p: &mut Plan, c: &Counter) -> Option<()> {
        let step = self.range(p, c.step, c.before)?;
        if step.min < 1 {
            p.check(CmpKind::Ge, step.lo, number(1))?;
        }
        Some(())
    }

    fn range_of(&self, p: &mut Plan, t: TempId) -> Option<Range> {
        if let Some(c) = self.counters.get(&t) {
            let start = self.range(p, c.start, c.before)?;
            self.moves(p, c)?;
            // `while i < j`, where `i` goes up and `j` down: neither gets past where the other started
            let other = temp(c.bound).and_then(|t| self.counters.get(&t)).filter(|o| o.header == c.header && o.down != c.down);
            let bound = match other {
                Some(o) => {
                    self.moves(p, o)?;
                    self.range(p, o.start, o.before)?
                }
                None => self.range(p, c.bound, c.header)?,
            };
            let less = i64::from(c.until != Until::With);
            if c.until == Until::Equal {
                let (small, large) = if c.down { (bound.hi, start.lo) } else { (start.hi, bound.lo) };
                p.check(CmpKind::Le, small, large)?;
            }
            return Some(if c.down {
                let lo = p.compute(BinKind::Add, bound.lo, number(less));
                Range { lo, hi: start.hi, min: (bound.min + i128::from(less)).min(start.max), max: start.max }
            } else {
                let hi = p.compute(BinKind::Sub, bound.hi, number(less));
                Range { lo: start.lo, hi, min: start.min, max: (bound.max - i128::from(less)).max(start.min) }
            });
        }
        let (block, inst) = self.defs[&t];
        let Inst::Call { name, args, .. } = inst else { return None };
        let r = match name.as_str() {
            "__fogu_add" => {
                let (a, b) = (self.range(p, args[0], block)?, self.range(p, args[1], block)?);
                let (min, max) = (a.min + b.min, a.max + b.max);
                fits(min, max)?;
                Range { lo: p.compute(BinKind::Add, a.lo, b.lo), hi: p.compute(BinKind::Add, a.hi, b.hi), min, max }
            }
            "__fogu_sub" => {
                let (a, b) = (self.range(p, args[0], block)?, self.range(p, args[1], block)?);
                let (min, max) = (a.min - b.max, a.max - b.min);
                fits(min, max)?;
                Range { lo: p.compute(BinKind::Sub, a.lo, b.hi), hi: p.compute(BinKind::Sub, a.hi, b.lo), min, max }
            }
            "__fogu_mul" => {
                let (a, b) = (self.range(p, args[0], block)?, self.range(p, args[1], block)?);
                let (a, b) = (self.positive(p, a)?, self.positive(p, b)?);
                let (min, max) = (a.min * b.min, a.max * b.max);
                fits(min, max)?;
                Range { lo: p.compute(BinKind::Mul, a.lo, b.lo), hi: p.compute(BinKind::Mul, a.hi, b.hi), min, max }
            }
            "__fogu_div" => {
                let Value::ConstInt(by @ 1.., _) = args[1] else { return None };
                let a = self.range(p, args[0], block)?;
                let by_wide = i128::from(by);
                let mut divide = |v| p.compute(BinKind::Div, v, number(by));
                Range { lo: divide(a.lo), hi: divide(a.hi), min: a.min / by_wide, max: a.max / by_wide }
            }
            "__fogu_rem" => {
                let Value::ConstInt(by @ 1.., _) = args[1] else { return None };
                let a = self.range(p, args[0], block)?;
                let min = if a.min < 0 { 1 - by } else { 0 };
                Range { lo: number(min), hi: number(by - 1), min: min.into(), max: i128::from(by) - 1 }
            }
            "__fogu_and" => {
                let ((Value::ConstInt(mask @ 0.., _), _) | (_, Value::ConstInt(mask @ 0.., _))) = (args[0], args[1]) else { return None };
                Range { lo: number(0), hi: number(mask), min: 0, max: mask.into() }
            }
            "__fogu_b2i" | BYTES_GET => {
                let max = if name == BYTES_GET { 255 } else { 1 };
                Range { lo: number(0), hi: number(max), min: 0, max: max.into() }
            }
            _ => return None,
        };
        Some(r)
    }
}

fn fits(min: i128, max: i128) -> Option<()> {
    (min >= i64::MIN.into() && max <= i64::MAX.into()).then_some(())
}

/// The counters of a loop: see `Counter`.
fn counters(f: &Func, cfg: &Cfg, l: &Loop, defs: &HashMap<TempId, (BlockId, &Inst)>, out: &mut HashMap<TempId, Counter>) {
    let Some(Term::CondBr { cond: Value::Temp(cond), then_bb, else_bb }) = f.blocks[l.header].term else { return };
    if !l.blocks.contains(&then_bb) || l.blocks.contains(&else_bb) || cfg.preds[then_bb] != [l.header] {
        return;
    }
    let Some((_, Inst::Cmp { op, ty: Ty::I64, lhs, rhs, .. })) = defs.get(&cond) else { return };
    // each side may be one: `i < j` is the end of `i`, and `j > i` that of `j`
    for (i, op, bound) in [(*lhs, *op, *rhs), (*rhs, op.swapped(), *lhs)] {
        let Value::Temp(i) = i else { continue };
        let Some((block, Inst::Phi { incoming, .. })) = defs.get(&i) else { continue };
        let [a, b] = incoming.as_slice() else { continue };
        let ((before, start), (latch, next)) = if l.blocks.contains(&a.0) { (*b, *a) } else { (*a, *b) };
        if *block != l.header || l.blocks.contains(&before) || !l.blocks.contains(&latch) {
            continue;
        }
        let Value::Temp(next) = next else { continue };
        let Some((at, Inst::Call { name, args, .. })) = defs.get(&next) else { continue };
        let down = match name.as_str() {
            "__fogu_add" => false,
            "__fogu_sub" => true,
            _ => continue,
        };
        let step = args[1];
        // the same at each pass
        let still = |v: Value| temp(v).is_none_or(|t| defs.get(&t).is_some_and(|(b, _)| !l.blocks.contains(b)));
        let steady = still(step) && !matches!(step, Value::ConstInt(n, _) if !(1..=LARGE).contains(&n));
        let until = match (op, down) {
            (CmpKind::Lt, false) | (CmpKind::Gt, true) => Until::Before,
            (CmpKind::Le, false) | (CmpKind::Ge, true) => Until::With,
            // a bound that moves may be passed without ever being equal
            (CmpKind::Ne, _) if step == number(1) && still(bound) => Until::Equal,
            _ => continue,
        };
        if args[0] == Value::Temp(i) && steady && cfg.dominates(then_bb, *at) {
            out.insert(i, Counter { down, start, before, step, bound, until, header: l.header, body: then_bb });
        }
    }
}

fn plan(f: &Func, cfg: &Cfg, all: &[Loop], l: &Loop, helpers: &Helpers, results: &[bool], inner: bool) -> Option<Plan> {
    let insts = || l.blocks.iter().flat_map(|b| f.blocks[*b].insts.iter().map(move |i| (*b, i)));
    if l.blocks.len() > MAX_BLOCKS || insts().count() > MAX_INSTS {
        return None;
    }
    if insts().any(|(_, i)| matches!(i, Inst::Call { name, .. } if !harmless(name))) {
        return None;
    }
    let mut defs = HashMap::new();
    for (b, block) in f.blocks.iter().enumerate() {
        for i in &block.insts {
            if let Some(d) = i.dst() {
                defs.insert(d, (b, i));
            }
        }
    }
    let mut found = HashMap::new();
    for l in all.iter().filter(|o| l.blocks.contains(&o.header)) {
        counters(f, cfg, l, &defs, &mut found);
    }
    let facts = Facts { f, cfg, inside: &l.blocks, defs, counters: found, helpers, results };
    let mut plan = Plan { ntemps: f.ntemps, ..Plan::default() };
    let mut worth = 0;
    // in the order of the program, for the same code each time
    for &b in cfg.rpo.iter().filter(|b| l.blocks.contains(b)) {
        for (at, i) in f.blocks[b].insts.iter().enumerate() {
            if let Inst::Call { name, args, .. } = i {
                if name == BYTES_SET {
                    let mut next = plan.clone();
                    let fits = facts.range(&mut next, args[2], b).is_some_and(|v| v.min >= 0 && v.max <= 255);
                    if fits && facts.index(&mut next, args[0], args[1], b, false).is_some() {
                        next.puts.insert((b, at));
                        plan = next;
                        worth += 1;
                    } else if inner {
                        return None;
                    }
                }
            }
            let Inst::Call { dst: Some(dst), name, args, .. } = i else { continue };
            let mut next = plan.clone();
            match name.as_str() {
                LIST_AT | BYTES_GET => {
                    if next.fixed.contains_key(dst) || facts.fixed(&mut next, Value::Temp(*dst)).is_some() {
                        plan = next;
                        worth += 1;
                        continue;
                    }
                    next = plan.clone();
                    let of_list = name == LIST_AT;
                    if facts.index(&mut next, args[0], args[1], b, of_list).is_none() {
                        if inner {
                            // the loops inside this one may still know more
                            return None;
                        }
                        continue;
                    }
                    let (callee, name) = if of_list { (helpers.list_item, LIST_ITEM) } else { (helpers.bytes_item, BYTES_ITEM) };
                    next.instead.insert(*dst, Inst::Call { dst: Some(*dst), callee, name: name.into(), args: vec![args[0], args[1]] });
                    plan = next;
                    worth += 1;
                }
                "__fogu_add" | "__fogu_sub" | "__fogu_mul" => {
                    if facts.range(&mut next, Value::Temp(*dst), b).is_none() {
                        continue;
                    }
                    let op = match name.as_str() {
                        "__fogu_add" => BinKind::Add,
                        "__fogu_sub" => BinKind::Sub,
                        _ => BinKind::Mul,
                    };
                    next.instead.insert(*dst, Inst::Bin { dst: *dst, op, ty: Ty::I64, lhs: args[0], rhs: args[1] });
                    // LLVM sees by itself that a counter fits
                    let counts = matches!(args[0], Value::Temp(t) if facts.counters.contains_key(&t)) && matches!(args[1], Value::ConstInt(..));
                    worth += usize::from(!counts);
                    plan = next;
                }
                LIST_LEN | BYTES_LEN => {
                    if facts.fixed(&mut next, Value::Temp(*dst)).is_some() {
                        plan = next;
                    }
                }
                name if is_live_peek(name) && facts.fixed(&mut next, Value::Temp(*dst)).is_some() => plan = next,
                _ => {}
            }
        }
    }
    (worth > 0).then_some(plan)
}

// ---- the copy ----

/// Puts the copy in front of the loop. `false`, and nothing changes, if the loop is left in a way that is not known.
fn copy(f: &mut Func, cfg: &Cfg, l: &Loop, plan: Plan, helpers: &Helpers) -> bool {
    let inside = |b: &BlockId| l.blocks.contains(b);
    let outside: Vec<BlockId> = cfg.preds[l.header].iter().copied().filter(|p| cfg.reachable[*p] && !inside(p)).collect();
    let [before] = outside[..] else { return false };
    let mut order: Vec<BlockId> = l.blocks.iter().copied().collect();
    order.sort_unstable();

    // where it goes when it ends: what only ends the program needs no more than an edge
    let ends = |b: BlockId| f.blocks[b].insts.is_empty() && matches!(f.blocks[b].term, Some(Term::Trap(_) | Term::Unreachable));
    let mut exits: Vec<BlockId> = order.iter().flat_map(|b| &cfg.succs[*b]).copied().filter(|s| !inside(s) && !ends(*s)).collect();
    exits.sort_unstable();
    exits.dedup();
    let [exit] = exits[..] else { return false };
    let leaving: Vec<BlockId> = order.iter().copied().filter(|b| cfg.succs[*b].contains(&exit)).collect();

    // what is made in the loop and used after it
    let mut made: HashMap<TempId, (BlockId, Ty)> = HashMap::new();
    for &b in &order {
        for i in &f.blocks[b].insts {
            if let Some(d) = i.dst() {
                made.insert(d, (b, Ty::Unit));
            }
        }
    }
    let mut after: Vec<TempId> = Vec::new();
    for (b, block) in f.blocks.iter().enumerate().filter(|(b, _)| cfg.reachable[*b] && !inside(b)) {
        let _ = b;
        for i in &block.insts {
            match i {
                Inst::Phi { incoming, .. } => after.extend(incoming.iter().filter(|(p, _)| !inside(p)).filter_map(|(_, v)| temp(*v))),
                i => after.extend(i.operands().into_iter().filter_map(temp)),
            }
        }
        after.extend(block.term.iter().flat_map(Term::operands).filter_map(temp));
    }
    after.retain(|t| made.contains_key(t));
    after.sort_unstable();
    after.dedup();
    if !after.iter().all(|t| leaving.iter().all(|b| cfg.dominates(made[t].0, *b))) {
        return false;
    }
    let mut types = HashMap::new();
    for t in &after {
        let Some(ty) = type_of(f, *t) else { return false };
        types.insert(*t, ty);
    }

    f.ntemps = plan.ntemps;
    let mut fresh = || {
        f.ntemps += 1;
        f.ntemps - 1
    };
    let mut temps: HashMap<TempId, Value> = plan.fixed.clone();
    let mut made: Vec<TempId> = made.into_keys().collect();
    made.sort_unstable();
    for t in made {
        temps.entry(t).or_insert_with(|| Value::Temp(fresh()));
    }
    let results: Vec<(TempId, TempId)> = after.iter().map(|t| (*t, fresh())).collect();
    let first = f.blocks.len();
    let blocks: HashMap<BlockId, BlockId> = order.iter().enumerate().map(|(i, b)| (*b, first + i)).collect();
    let end = first + order.len();
    let slow = end + 1;
    let mut chain = slow + 1;
    let start = chain;

    // the block where both end
    let value = |v: Value| match v {
        Value::Temp(t) => temps.get(&t).copied().unwrap_or(v),
        v => v,
    };
    let both = |v: &dyn Fn(BlockId) -> Value| -> Vec<(BlockId, Value)> {
        leaving.iter().flat_map(|b| [(*b, v(*b)), (blocks[b], value(v(*b)))]).collect()
    };
    let mut ending = Vec::new();
    let mut into_exit = Vec::new();
    let mut ntemps = f.ntemps;
    for i in &f.blocks[exit].insts {
        if let Inst::Phi { dst, ty, incoming } = i {
            let from = |b: BlockId| incoming.iter().find(|(p, _)| *p == b).expect("an entry for each edge").1;
            ending.push(Inst::Phi { dst: ntemps, ty: *ty, incoming: both(&from) });
            into_exit.push((*dst, ntemps));
            ntemps += 1;
        }
    }
    for (t, result) in &results {
        ending.push(Inst::Phi { dst: *result, ty: types[t], incoming: both(&|_| Value::Temp(*t)) });
    }

    // the copy
    let place = |b: BlockId| if b == exit { end } else { blocks.get(&b).copied().unwrap_or(b) };
    let mut copies = Vec::new();
    for b in &order {
        let mut block = Block::default();
        for (at, i) in f.blocks[*b].insts.iter().enumerate() {
            if i.dst().is_some_and(|d| plan.fixed.contains_key(&d)) {
                continue;
            }
            let mut i = i.dst().and_then(|d| plan.instead.get(&d)).unwrap_or(i).clone();
            if let (true, Inst::Call { callee, name, args, .. }) = (plan.puts.contains(&(*b, at)), &mut i) {
                (*callee, *name) = (helpers.bytes_put, BYTES_PUT.into());
                args.truncate(3); // without the place of the error
            }
            map_inst_operands(&mut i, value);
            set_dst(&mut i, |t| temp(value(Value::Temp(t))).expect("a new one"));
            if let Inst::Phi { incoming, .. } = &mut i {
                incoming.iter_mut().for_each(|(p, _)| *p = blocks.get(p).copied().unwrap_or(*p));
            }
            block.insts.push(i);
        }
        let mut t = f.blocks[*b].term.clone().expect("a block that was lowered");
        map_term_operands(&mut t, value);
        go_to(&mut t, place);
        block.term = Some(t);
        copies.push(block);
    }

    // the original: another way in and another way out
    f.ntemps = ntemps;
    f.blocks.extend(copies);
    f.blocks.push(Block { insts: ending, term: Some(Term::Br(exit)) });
    f.blocks.push(Block { insts: Vec::new(), term: Some(Term::Br(l.header)) });
    for b in &leaving {
        go_to(f.blocks[*b].term.as_mut().expect("lowered"), |to| if to == exit { end } else { to });
    }
    for i in &mut f.blocks[exit].insts {
        if let Inst::Phi { dst, incoming, .. } = i {
            incoming.retain(|(p, _)| !l.blocks.contains(p));
            let (_, v) = into_exit.iter().find(|(d, _)| d == dst).expect("made above");
            incoming.push((end, Value::Temp(*v)));
        }
    }
    let results: HashMap<TempId, TempId> = results.into_iter().collect();
    let instead = |v: Value| match v {
        Value::Temp(t) => results.get(&t).map_or(v, |r| Value::Temp(*r)),
        v => v,
    };
    for b in (0..first).filter(|b| !l.blocks.contains(b)) {
        f.blocks[b].insts.iter_mut().for_each(|i| map_inst_operands(i, instead));
        if let Some(t) = &mut f.blocks[b].term {
            map_term_operands(t, instead);
        }
    }

    // the conditions
    let mut insts = Vec::new();
    for step in plan.steps {
        match step {
            Step::Do(i) => insts.push(i),
            Step::Check(cond) => {
                chain += 1;
                f.blocks.push(Block { insts: std::mem::take(&mut insts), term: Some(Term::CondBr { cond, then_bb: chain, else_bb: slow }) });
            }
        }
    }
    f.blocks.push(Block { insts, term: Some(Term::Br(blocks[&l.header])) });
    go_to(f.blocks[before].term.as_mut().expect("lowered"), |to| if to == l.header { start } else { to });
    for (header, from) in [(l.header, slow), (blocks[&l.header], chain)] {
        for i in &mut f.blocks[header].insts {
            if let Inst::Phi { incoming, .. } = i {
                incoming.iter_mut().filter(|(p, _)| *p == before).for_each(|(p, _)| *p = from);
            }
        }
    }
    if start == chain {
        // nothing to check: the original is never used
        super::opt::remove_phi_incoming(f, slow, l.header);
    }
    true
}

fn temp(v: Value) -> Option<TempId> {
    if let Value::Temp(t) = v { Some(t) } else { None }
}

fn go_to(t: &mut Term, to: impl Fn(BlockId) -> BlockId) {
    match t {
        Term::Br(b) => *b = to(*b),
        Term::CondBr { then_bb, else_bb, .. } => {
            *then_bb = to(*then_bb);
            *else_bb = to(*else_bb);
        }
        _ => {}
    }
}

/// Only of what a loop usually leaves: the values of its `phi`, and arithmetic.
fn type_of(f: &Func, t: TempId) -> Option<Ty> {
    f.blocks.iter().flat_map(|b| &b.insts).find(|i| i.dst() == Some(t)).and_then(|i| match i {
        Inst::Phi { ty, .. } | Inst::Bin { ty, .. } | Inst::Neg { ty, .. } | Inst::Cast { to: ty, .. } => Some(*ty),
        Inst::Cmp { .. } | Inst::Not { .. } => Some(Ty::Bool),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use crate::driver::{check_once, run_passes, Passes};

    /// How many loops of `run` were copied without checks, of those of `body`.
    fn copies(params: &str, body: &str) -> usize {
        let source = format!("fn run({params}): int {{\n let s = 0\n {body}\n return s\n}}\nfn main() {{ }}");
        let passes = Passes { opt: true, ssa: true, gvn: false, sccp: false };
        let (mut m, _) = crate::frontend::compile(&source, "<test>").unwrap();
        run_passes(&mut m, &passes).unwrap();
        check_once(&mut m, &passes, 2).unwrap();
        let text = m.to_string();
        let run = text.split("fn ").find(|f| f.starts_with("run$")).unwrap_or(&text);
        run.matches("__fogu_list_item").count() + run.matches("__fogu_bytes_item").count() + run.matches("__fogu_bytes_put").count()
    }

    #[test]
    fn these_need_no_check_inside() {
        for (params, body) in [
            ("l: &list<int>, n: int", "for i in 0..n { s += l[i] }"),
            ("l: &list<int>, n: int", "let i = 0 while i <= n { s += l[i] i += 2 }"),
            ("l: &list<int>, n: int, by: int", "let i = 1 while i < n { s += l[i] i += by }"),
            ("l: &list<int>, n: int", "let i = n while i > 0 { i -= 1 s += l[i] }"),
            ("l: &list<int>, n: int", "let i = n while i != 0 { i -= 1 s += l[i] }"),
            ("l: &list<int>, k: int", "let i = 0 let j = k while i < j { s += l[i] * l[j] i += 1 j -= 1 }"),
            ("l: &list<list<int>>, n: int", "for i in 0..n { for j in i + 1..n { s += l[i][j] } }"),
            ("b: &mut bytes, n: int", "for i in 0..n { b[i] = 1 }"),
        ] {
            assert!(copies(params, body) > 0, "{body}");
        }
    }

    #[test]
    fn these_keep_every_check() {
        for (params, body) in [
            // the list may get longer or be another one
            ("l: &mut list<int>, n: int", "for i in 0..n { s += l[i] l.push(i) }"),
            ("l: &mut list<list<int>>, n: int", "for i in 0..n { s += l[0][i] l[0] = [i] }"),
            // nothing says how far it goes
            ("l: &list<int>, n: int", "let i = n while i != 0 { s += l[i] i = l[i] }"),
            ("l: &list<int>, n: int", "let i = 0 while s < n { s += l[i] i += 1 }"),
            // two that go the same way
            ("l: &list<int>, k: int", "let i = 0 let j = k while i < j { s += l[j] i += 2 j += 1 }"),
            // the two may go past each other, and the end may move away
            ("l: &list<int>, k: int", "let i = 0 let j = k while i != j { s += l[i] i += 1 j -= 1 }"),
            ("l: &list<int>, k: int", "let i = 0 while i != (s & 3) { s += l[i] i += 1 }"),
            // not a byte
            ("b: &mut bytes, n: int", "for i in 0..n { b[i] = i }"),
        ] {
            assert_eq!(copies(params, body), 0, "{body}");
        }
    }
}
