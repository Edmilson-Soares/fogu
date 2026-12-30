//! Fogu IR without the language: random modules, interpreted before and after the passes and run by the JIT,
//! and the mistakes that the verifiers must find. The lowering only produces some of the instructions
//! (its checked arithmetic is made of calls); here all of them reach the passes and the backend.

use super::*;
use fogu::driver::{check_ir, check_owned, run_passes, with_llvm};
use fogu::ir::owned::verify_owned;
use fogu::ir::verify::{verify, verify_promoted};
use fogu::ir::*;
use fogu::types::Ty;

// --------------------------------------------------------------- interpreter

fn wrap(ty: Ty, v: i64) -> i64 {
    if ty == Ty::I32 { v as i32 as i64 } else { v }
}

/// Runs a function of the module, with slots or in SSA. `bool` is 0 or 1.
fn interpret(m: &Module, func: usize, params: &[i64]) -> Result<i64, TrapKind> {
    let f = &m.funcs[func];
    let mut temps: Vec<Option<i64>> = vec![None; f.ntemps];
    let mut slots: Vec<Option<i64>> = vec![None; f.slots.len()];
    let (mut block, mut previous) = (0, usize::MAX);
    for _ in 0..1_000_000 {
        let b = &f.blocks[block];
        let read = |temps: &[Option<i64>], v: &Value| match v {
            Value::Temp(t) => temps[*t].unwrap_or_else(|| panic!("%t{t} has no value\n{f}")),
            Value::Param(p) => params[*p],
            Value::ConstInt(n, _) => *n,
            Value::ConstBool(b) => i64::from(*b),
            v => panic!("not generated: {v}"),
        };
        // the `phi` of a block all read the values of the predecessor at the same time
        let phis: Vec<(TempId, i64)> = b
            .insts
            .iter()
            .filter_map(|i| {
                let Inst::Phi { dst, incoming, .. } = i else { return None };
                let (_, v) = incoming.iter().find(|(p, _)| *p == previous).expect("a phi entry for each predecessor");
                Some((*dst, read(&temps, v)))
            })
            .collect();
        for (dst, v) in phis {
            temps[dst] = Some(v);
        }
        for i in &b.insts {
            let v = match i {
                Inst::Phi { .. } => continue,
                Inst::Store { slot, val } => {
                    slots[*slot] = Some(read(&temps, val));
                    continue;
                }
                Inst::Load { slot, .. } => slots[*slot].expect("a written slot"),
                Inst::Bin { op, ty, lhs, rhs, .. } => {
                    let (l, r) = (read(&temps, lhs), read(&temps, rhs));
                    let v = match op {
                        BinKind::Add => l.wrapping_add(r),
                        BinKind::Sub => l.wrapping_sub(r),
                        BinKind::Mul => l.wrapping_mul(r),
                        BinKind::Div => l.checked_div(r).expect("a guarded division"),
                        BinKind::Rem => l.checked_rem(r).expect("a guarded remainder"),
                    };
                    wrap(*ty, v)
                }
                Inst::Cmp { op, lhs, rhs, .. } => {
                    let (l, r) = (read(&temps, lhs), read(&temps, rhs));
                    i64::from(match op {
                        CmpKind::Eq => l == r,
                        CmpKind::Ne => l != r,
                        CmpKind::Lt => l < r,
                        CmpKind::Le => l <= r,
                        CmpKind::Gt => l > r,
                        CmpKind::Ge => l >= r,
                    })
                }
                Inst::Neg { ty, val, .. } => wrap(*ty, read(&temps, val).wrapping_neg()),
                Inst::Not { val, .. } => 1 - read(&temps, val),
                Inst::Cast { to, val, .. } => wrap(*to, read(&temps, val)),
                Inst::Call { callee, args, .. } => {
                    let args: Vec<i64> = args.iter().map(|a| read(&temps, a)).collect();
                    interpret(m, *callee, &args)?
                }
            };
            if let Some(d) = i.dst() {
                temps[d] = Some(v);
            }
        }
        previous = block;
        block = match b.term.as_ref().expect("a terminator") {
            Term::Ret(v) => return Ok(v.as_ref().map_or(0, |v| read(&temps, v))),
            Term::Trap(k) => return Err(*k),
            Term::Br(b) => *b,
            Term::CondBr { cond, then_bb, else_bb } => if read(&temps, cond) == 1 { *then_bb } else { *else_bb },
            Term::Unreachable => panic!("reached `unreachable`\n{f}"),
        };
    }
    panic!("does not end\n{f}");
}

// ----------------------------------------------------------------- generator

/// Builds one function of random, but always valid, IR with its variables in slots.
struct Builder {
    rng: Rng,
    f: Func,
    cur: BlockId,
    /// Temporaries already defined that dominate the current block.
    known: Vec<(Value, Ty)>,
    /// Exit of each loop around the current block.
    exits: Vec<BlockId>,
    /// Variables that expressions use (the loop counters are not among them).
    vars: usize,
    calls: bool,
}

const VARS: [Ty; 5] = [Ty::I32, Ty::I64, Ty::Bool, Ty::I32, Ty::I64];

impl Builder {
    /// `fn name(params) -> i32`; with `calls`, it may call `helper`.
    fn function(name: &str, params: &[Ty], calls: bool, seed: u64) -> Func {
        let f = Func {
            name: name.into(),
            external: false,
            live: Vec::new(),
            fallible: false,
            params: params.to_vec(),
            ret: Ty::I32,
            slots: Vec::new(),
            slot_names: Vec::new(),
            ntemps: 0,
            blocks: vec![Block::default()],
        };
        let mut b = Builder { rng: Rng::new(seed), f, cur: 0, known: Vec::new(), exits: Vec::new(), vars: 0, calls };
        for (i, ty) in VARS.into_iter().enumerate() {
            let val = if params.get(i) == Some(&ty) { Value::Param(i) } else { b.constant(ty) };
            b.variable(ty, val);
        }
        b.vars = VARS.len();
        b.statements(3);
        // the result depends on all the numeric variables
        let mut sum = Value::ConstInt(0, Ty::I32);
        for (slot, ty) in VARS.into_iter().enumerate().filter(|v| v.1 != Ty::Bool) {
            let mut v = b.define(ty, |dst| Inst::Load { dst, slot });
            if ty == Ty::I64 {
                v = b.define(Ty::I32, |dst| Inst::Cast { dst, from: Ty::I64, to: Ty::I32, val: v });
            }
            sum = b.bin(BinKind::Mul, Ty::I32, sum, Value::ConstInt(31, Ty::I32));
            sum = b.bin(BinKind::Add, Ty::I32, sum, v);
        }
        b.end(Term::Ret(Some(sum)));
        b.f
    }

    fn variable(&mut self, ty: Ty, val: Value) -> SlotId {
        let slot = self.f.slots.len();
        self.f.slots.push(ty);
        self.f.slot_names.push(format!("v{slot}"));
        self.emit(Inst::Store { slot, val });
        slot
    }

    fn emit(&mut self, i: Inst) {
        self.f.blocks[self.cur].insts.push(i);
    }

    fn define(&mut self, ty: Ty, make: impl FnOnce(TempId) -> Inst) -> Value {
        let dst = self.f.ntemps;
        self.f.ntemps += 1;
        self.emit(make(dst));
        self.known.push((Value::Temp(dst), ty));
        Value::Temp(dst)
    }

    fn bin(&mut self, op: BinKind, ty: Ty, lhs: Value, rhs: Value) -> Value {
        self.define(ty, |dst| Inst::Bin { dst, op, ty, lhs, rhs })
    }

    fn cmp(&mut self, op: CmpKind, ty: Ty, lhs: Value, rhs: Value) -> Value {
        self.define(Ty::Bool, |dst| Inst::Cmp { dst, op, ty, lhs, rhs })
    }

    fn block(&mut self) -> BlockId {
        self.f.blocks.push(Block::default());
        self.f.blocks.len() - 1
    }

    fn end(&mut self, t: Term) {
        self.f.blocks[self.cur].term = Some(t);
    }

    fn constant(&mut self, ty: Ty) -> Value {
        match ty {
            Ty::Bool => Value::ConstBool(self.rng.one_in(2)),
            Ty::I32 => Value::ConstInt(self.rng.pick(&[0, 1, 1, 2, 7, -1, i32::MAX as i64, i32::MIN as i64]), ty),
            _ => Value::ConstInt(self.rng.pick(&[0, 1, 1, 2, 7, -1, 1 << 31, (1 << 32) + 1, i64::MAX, i64::MIN]), ty),
        }
    }

    fn operand(&mut self, ty: Ty) -> Value {
        match self.rng.below(5) {
            0 => self.constant(ty),
            1 | 2 => {
                let of_type: Vec<SlotId> = (0..self.vars).filter(|&s| self.f.slots[s] == ty).collect();
                let slot = self.rng.pick(&of_type);
                self.define(ty, |dst| Inst::Load { dst, slot })
            }
            _ => {
                let of_type: Vec<Value> = self.known.iter().filter(|k| k.1 == ty).map(|k| k.0).collect();
                if of_type.is_empty() { self.constant(ty) } else { self.rng.pick(&of_type) }
            }
        }
    }

    fn compute(&mut self, ty: Ty) -> Value {
        if ty == Ty::Bool {
            return match self.rng.below(5) {
                0 => {
                    let val = self.operand(ty);
                    self.define(ty, |dst| Inst::Not { dst, val })
                }
                1 => {
                    let (l, r) = (self.operand(ty), self.operand(ty));
                    let op = self.rng.pick(&[CmpKind::Eq, CmpKind::Ne]);
                    self.cmp(op, ty, l, r)
                }
                _ => {
                    let ty = self.rng.pick(&[Ty::I32, Ty::I64]);
                    let (l, r) = (self.operand(ty), self.operand(ty));
                    let op = self.rng.pick(&[CmpKind::Eq, CmpKind::Ne, CmpKind::Lt, CmpKind::Le, CmpKind::Gt, CmpKind::Ge]);
                    self.cmp(op, ty, l, r)
                }
            };
        }
        match self.rng.below(10) {
            0 => {
                let val = self.operand(ty);
                self.define(ty, |dst| Inst::Neg { dst, ty, val })
            }
            1 => {
                let from = if ty == Ty::I32 { Ty::I64 } else { Ty::I32 };
                let val = self.operand(from);
                self.define(ty, |dst| Inst::Cast { dst, from, to: ty, val })
            }
            2 | 3 => self.division(ty),
            4 if self.calls && ty == Ty::I32 => {
                let args = vec![self.operand(Ty::I32), self.operand(Ty::I64)];
                self.define(ty, |dst| Inst::Call { dst: Some(dst), callee: HELPER, name: "helper".into(), args })
            }
            _ => {
                let (l, r) = (self.operand(ty), self.operand(ty));
                let op = self.rng.pick(&[BinKind::Add, BinKind::Sub, BinKind::Mul]);
                self.bin(op, ty, l, r)
            }
        }
    }

    /// `a / b` or `a % b`, after the guards that lead to `trap`.
    fn division(&mut self, ty: Ty) -> Value {
        let a = self.operand(ty);
        let b = if self.rng.one_in(4) { self.operand(ty) } else { Value::ConstInt(self.rng.pick(&[2, 3, 7, -1]), ty) };
        let min = if ty == Ty::I32 { i32::MIN as i64 } else { i64::MIN };
        let (zero, not_zero, minus_one, overflow, ok) = (self.block(), self.block(), self.block(), self.block(), self.block());
        let cond = self.cmp(CmpKind::Eq, ty, b, Value::ConstInt(0, ty));
        self.end(Term::CondBr { cond, then_bb: zero, else_bb: not_zero });
        self.f.blocks[zero].term = Some(Term::Trap(TrapKind::DivByZero));
        self.f.blocks[overflow].term = Some(Term::Trap(TrapKind::DivOverflow));
        self.cur = not_zero;
        let cond = self.cmp(CmpKind::Eq, ty, b, Value::ConstInt(-1, ty));
        self.end(Term::CondBr { cond, then_bb: minus_one, else_bb: ok });
        self.cur = minus_one;
        let cond = self.cmp(CmpKind::Eq, ty, a, Value::ConstInt(min, ty));
        self.known.pop(); // `minus_one` does not dominate `ok`
        self.end(Term::CondBr { cond, then_bb: overflow, else_bb: ok });
        self.cur = ok;
        let op = self.rng.pick(&[BinKind::Div, BinKind::Rem]);
        self.bin(op, ty, a, b)
    }

    /// Runs `body` in block `b`; what it defines is not known after it.
    fn inside(&mut self, b: BlockId, body: impl FnOnce(&mut Builder)) {
        let mark = self.known.len();
        self.cur = b;
        body(self);
        self.known.truncate(mark);
    }

    fn statements(&mut self, depth: usize) {
        for _ in 0..1 + self.rng.below(4) {
            match if depth == 0 { 0 } else { self.rng.below(8) } {
                6 => {
                    let cond = self.compute(Ty::Bool);
                    let (then_bb, else_bb, end) = (self.block(), self.block(), self.block());
                    self.end(Term::CondBr { cond, then_bb, else_bb });
                    for (b, empty) in [(then_bb, false), (else_bb, self.rng.one_in(2))] {
                        self.inside(b, |s| {
                            if !empty {
                                s.statements(depth - 1);
                            }
                            s.end(Term::Br(end));
                        });
                    }
                    self.cur = end;
                }
                7 => self.repeat(depth),
                5 if !self.exits.is_empty() => {
                    // `if c { break }`
                    let cond = self.compute(Ty::Bool);
                    let next = self.block();
                    self.end(Term::CondBr { cond, then_bb: *self.exits.last().unwrap(), else_bb: next });
                    self.cur = next;
                }
                _ => {
                    let slot = self.rng.below(self.vars);
                    let val = self.compute(self.f.slots[slot]);
                    self.emit(Inst::Store { slot, val });
                }
            }
        }
    }

    /// A loop of up to 4 iterations.
    fn repeat(&mut self, depth: usize) {
        let counter = self.variable(Ty::I32, Value::ConstInt(0, Ty::I32));
        let (head, body, exit) = (self.block(), self.block(), self.block());
        self.end(Term::Br(head));
        self.cur = head;
        let n = Value::ConstInt(self.rng.below(5) as i64, Ty::I32);
        let i = self.define(Ty::I32, |dst| Inst::Load { dst, slot: counter });
        let cond = self.cmp(CmpKind::Lt, Ty::I32, i, n);
        self.end(Term::CondBr { cond, then_bb: body, else_bb: exit });
        self.exits.push(exit);
        self.inside(body, |s| {
            s.statements(depth - 1);
            let i = s.define(Ty::I32, |dst| Inst::Load { dst, slot: counter });
            let val = s.bin(BinKind::Add, Ty::I32, i, Value::ConstInt(1, Ty::I32));
            s.emit(Inst::Store { slot: counter, val });
            s.end(Term::Br(head));
        });
        self.exits.pop();
        self.cur = exit;
    }
}

/// Functions of the random module.
const HELPER: usize = 0;
const RANDOM: usize = 1;
const MAIN: usize = 2;

/// Arguments of each run of `random`: `(i32, i64, bool)`.
const ARGS: [[i64; 3]; 4] = [[0, 0, 0], [5, -3, 1], [-1, i64::MIN, 1], [i32::MIN as i64, 1 << 40, 0]];

/// `helper`, `random`, which may call it, and a `main` that combines the runs of `random` that do not trap.
fn random_module(seed: u64) -> (Module, Vec<Result<i64, TrapKind>>) {
    let helper = Builder::function("helper", &[Ty::I32, Ty::I64], false, seed);
    let random = Builder::function("random", &[Ty::I32, Ty::I64, Ty::Bool], true, seed.rotate_left(32));
    let mut m = Module { funcs: vec![helper, random], strings: vec![], files: vec![] };
    let results: Vec<_> = ARGS.iter().map(|a| interpret(&m, RANDOM, a)).collect();
    let (mut insts, mut sum) = (Vec::new(), Value::ConstInt(0, Ty::I32));
    for (a, _) in ARGS.iter().zip(&results).filter(|(_, r)| r.is_ok()) {
        let dst = insts.len();
        let args = vec![Value::ConstInt(a[0], Ty::I32), Value::ConstInt(a[1], Ty::I64), Value::ConstBool(a[2] == 1)];
        let thirty_one = Value::ConstInt(31, Ty::I32);
        insts.push(Inst::Call { dst: Some(dst), callee: RANDOM, name: "random".into(), args });
        insts.push(Inst::Bin { dst: dst + 1, op: BinKind::Mul, ty: Ty::I32, lhs: sum, rhs: thirty_one });
        insts.push(Inst::Bin { dst: dst + 2, op: BinKind::Add, ty: Ty::I32, lhs: Value::Temp(dst + 1), rhs: Value::Temp(dst) });
        sum = Value::Temp(dst + 2);
    }
    m.funcs.push(Func {
        name: "main".into(),
        external: false,
        live: Vec::new(),
        fallible: false,
        params: vec![],
        ret: Ty::I32,
        slots: vec![],
        slot_names: vec![],
        ntemps: insts.len(),
        blocks: vec![Block { insts, term: Some(Term::Ret(Some(sum))) }],
    });
    (m, results)
}

#[test]
fn passes_keep_the_meaning_of_random_ir() {
    let (mut folded, mut constants, mut numbered, mut traps, mut good) = (0, 0, 0, 0, 0);
    for case in 0..200u64 {
        let (base, want) = random_module(0x9E3779B97F4A7C15u64.wrapping_mul(case + 1));
        check_ir(&base, "generation").unwrap_or_else(|e| panic!("case {case}: {e}\n{base}"));
        traps += want.iter().filter(|r| r.is_err()).count();
        good += want.iter().filter(|r| r.is_ok()).count();
        let main = interpret(&base, MAIN, &[]).unwrap();
        for (i, c) in CONFIGS.iter().enumerate() {
            let mut m = base.clone();
            let report = run_passes(&mut m, &c.passes).unwrap_or_else(|e| panic!("case {case} {c:?}: {e}\n{base}"));
            folded += report.opt_slots.map_or(0, |s| s.folded);
            constants += report.sccp.map_or(0, |s| s.constants);
            numbered += report.gvn.map_or(0, |s| s.total());
            for (args, want) in ARGS.iter().zip(&want) {
                assert_eq!(&interpret(&m, RANDOM, args), want, "case {case} {c:?} {args:?}\n{base}\n=>\n{m}");
            }
            // the backend, in one of the configurations
            if i == case as usize % CONFIGS.len() {
                let got = with_llvm(&m, c.opt, |m, _| fogu::codegen::llvm::jit_main(m, c.opt)).unwrap();
                assert_eq!(i64::from(got), main, "case {case} {c:?}: JIT\n{base}\n=>\n{m}");
            }
        }
    }
    // each pass had something to do
    assert!(folded > 500 && constants > 200 && numbered > 50, "{folded} {constants} {numbered}");
    assert!(traps >= 20 && good >= 200, "{traps} {good}");
}

// ---------------------------------------------------------------- verifiers

fn c(n: i64) -> Value {
    Value::ConstInt(n, Ty::I32)
}

fn add(dst: TempId, lhs: Value, rhs: Value) -> Inst {
    Inst::Bin { dst, op: BinKind::Add, ty: Ty::I32, lhs, rhs }
}

/// `if p { y = x + 1 } else { y = x }`, in SSA.
fn diamond() -> Module {
    let block = |insts, term| Block { insts, term: Some(term) };
    let phi = Inst::Phi { dst: 2, ty: Ty::I32, incoming: vec![(1, Value::Temp(1)), (2, Value::Temp(0))] };
    let f = Func {
        name: "f".into(),
        external: false,
        live: Vec::new(),
        fallible: false,
        params: vec![Ty::Bool, Ty::I32],
        ret: Ty::I32,
        slots: vec![],
        slot_names: vec![],
        ntemps: 4,
        blocks: vec![
            block(vec![add(0, Value::Param(1), c(2))], Term::CondBr { cond: Value::Param(0), then_bb: 1, else_bb: 2 }),
            block(vec![add(1, Value::Temp(0), c(1))], Term::Br(3)),
            block(vec![], Term::Br(3)),
            block(vec![phi], Term::Ret(Some(Value::Temp(2)))),
        ],
    };
    Module { funcs: vec![f], strings: vec![], files: vec![] }
}

type Damage = (&'static str, fn(&mut Func));

#[test]
fn the_verifier_rejects_each_kind_of_invalid_ir() {
    verify(&diamond()).unwrap();
    verify_promoted(&diamond()).unwrap();
    let damages: [Damage; 34] = [
        // graph
        ("block has no terminator", |f| f.blocks[2].term = None),
        ("branch to nonexistent block bb9", |f| f.blocks[1].term = Some(Term::Br(9))),
        ("condbr with identical targets bb1", |f| {
            f.blocks[0].term = Some(Term::CondBr { cond: Value::Param(0), then_bb: 1, else_bb: 1 })
        }),
        ("entry block must have no predecessors", |f| f.blocks[3].term = Some(Term::Br(0))),
        ("bb2: block is unreachable", |f| f.blocks[0].term = Some(Term::Br(1))),
        ("function has no blocks", |f| f.blocks.clear()),
        // types
        ("left operand: expected `i64`, found `i32`", |f| {
            f.blocks[2].insts.push(Inst::Neg { dst: 3, ty: Ty::I64, val: Value::ConstInt(1, Ty::I64) });
            let (lhs, rhs) = (Value::Temp(0), Value::Temp(3));
            f.blocks[2].insts.push(Inst::Cmp { dst: 4, op: CmpKind::Lt, ty: Ty::I64, lhs, rhs })
        }),
        ("returned value: expected `i32`, found `bool`", |f| f.blocks[3].term = Some(Term::Ret(Some(Value::ConstBool(true))))),
        ("`ret` without a value", |f| f.blocks[3].term = Some(Term::Ret(None))),
        ("branch condition: expected `bool`, found `i32`", |f| {
            f.blocks[0].term = Some(Term::CondBr { cond: Value::Temp(0), then_bb: 1, else_bb: 2 })
        }),
        ("constant 1099511627776 does not fit in `i32`", |f| f.blocks[1].insts[0] = add(1, c(1 << 40), c(1))),
        ("parameter %p7 does not exist", |f| f.blocks[1].insts[0] = add(1, Value::Param(7), c(1))),
        ("string str#0 does not exist", |f| f.blocks[1].insts[0] = add(1, Value::Str(0), c(1))),
        ("store to nonexistent slot s3", |f| f.blocks[2].insts.push(Inst::Store { slot: 3, val: c(1) })),
        ("call to `f` with 1 argument(s), expected 2", |f| {
            f.blocks[2].insts.push(Inst::Call { dst: None, callee: 0, name: "f".into(), args: vec![c(1)] })
        }),
        // single definitions and dominance
        ("%t1 is defined more than once", |f| f.blocks[2].insts.push(add(1, c(1), c(1)))),
        ("%t1 (defined in bb1) does not dominate this use", |f| f.blocks[2].insts.push(add(3, Value::Temp(1), c(1)))),
        ("use of undefined %t3", |f| f.blocks[1].insts[0] = add(1, Value::Temp(3), c(1))),
        ("%t3 is used before its definition", |f| {
            f.blocks[0].insts.insert(0, Inst::Neg { dst: 1, ty: Ty::I32, val: Value::Temp(3) });
            f.blocks[0].insts.push(add(3, c(1), c(1)))
        }),
        ("but the predecessors are [1, 2]", |f| {
            let Inst::Phi { incoming, .. } = &mut f.blocks[3].insts[0] else { unreachable!() };
            incoming.pop();
        }),
        ("%t1 (defined in bb1) does not dominate the end of bb2", |f| {
            let Inst::Phi { incoming, .. } = &mut f.blocks[3].insts[0] else { unreachable!() };
            incoming[1].1 = Value::Temp(1);
        }),
        ("phi %t2 is not at the start of the block", |f| f.blocks[3].insts.insert(0, add(3, c(1), c(1)))),
        ("phi %t2 has duplicate incoming blocks", |f| {
            let Inst::Phi { incoming, .. } = &mut f.blocks[3].insts[0] else { unreachable!() };
            incoming.push((1, Value::Temp(1)));
        }),
        ("phi %t3 has no incoming value", |f| f.blocks[0].insts.insert(0, Inst::Phi { dst: 3, ty: Ty::I32, incoming: vec![] })),
        ("phi operand from bb2: expected `i32`, found `bool`", |f| {
            let Inst::Phi { incoming, .. } = &mut f.blocks[3].insts[0] else { unreachable!() };
            incoming[1].1 = Value::Param(0);
        }),
        ("%t9 is outside the function's temporary range", |f| f.blocks[2].insts.push(add(9, c(1), c(1)))),
        ("cast from `i32` to `i32`", |f| {
            f.blocks[2].insts.push(Inst::Cast { dst: 3, from: Ty::I32, to: Ty::I32, val: c(1) })
        }),
        ("operand: expected `bool`, found `i32`", |f| f.blocks[2].insts.push(Inst::Not { dst: 3, val: c(1) })),
        ("arithmetic on non-integer type `bool`", |f| {
            let (lhs, rhs) = (Value::ConstBool(true), Value::ConstBool(true));
            f.blocks[2].insts.push(Inst::Bin { dst: 3, op: BinKind::Add, ty: Ty::Bool, lhs, rhs })
        }),
        ("call names `g` but callee #0 is `f`", |f| {
            f.blocks[2].insts.push(Inst::Call { dst: None, callee: 0, name: "g".into(), args: vec![Value::Param(0), c(1)] })
        }),
        ("argument 0 of `f`: expected `bool`, found `i32`", |f| {
            f.blocks[2].insts.push(Inst::Call { dst: None, callee: 0, name: "f".into(), args: vec![c(1), c(1)] })
        }),
        ("call to nonexistent function #7", |f| {
            f.blocks[2].insts.push(Inst::Call { dst: None, callee: 7, name: "f".into(), args: vec![] })
        }),
        ("8 live bytes at %p1, which is not an address", |f| f.live = vec![0, 8]),
        ("1 slots but 0 slot names", |f| f.slots.push(Ty::I32)),
    ];
    for (message, damage) in damages {
        let mut m = diamond();
        damage(&mut m.funcs[0]);
        let e = verify(&m).expect_err(message);
        assert!(e.contains(message), "expected `{message}` in:\n{e}");
    }
}

/// What is wrong in the module, and not inside one function.
#[test]
fn the_verifier_rejects_each_kind_of_invalid_module() {
    let external = |name: &str| Func { name: name.into(), external: true, slots: vec![], ntemps: 0, blocks: vec![], ..diamond().funcs.remove(0) };
    let with = |f: Func| Module { funcs: vec![diamond().funcs.remove(0), f], ..diamond() };
    verify(&with(external("g"))).unwrap();
    let cases = [
        ("fn `f`: there is another function with this name", with(external("f"))),
        ("`main` must take nothing and return `i32`", with(external("main"))),
        ("external function cannot give an error beside its value", with(Func { fallible: true, ..external("g") })),
        ("external function must have no blocks or slots", with(Func { blocks: diamond().funcs.remove(0).blocks, ..external("g") })),
        ("address of a function that the program does not have", with(external("__fogu_fnaddr.g"))),
    ];
    for (message, m) in cases {
        let e = verify(&m).expect_err(message);
        assert!(e.contains(message), "expected `{message}` in:\n{e}");
    }
}

#[test]
fn the_promoted_verifier_requires_ssa_without_leftovers() {
    let damages: [Damage; 4] = [
        ("1 slot(s) remain after mem2reg", |f| {
            f.slots.push(Ty::I32);
            f.slot_names.push("v".into());
        }),
        ("trivial phi %t3 was not removed", |f| {
            let incoming = vec![(1, Value::Temp(0)), (2, Value::Temp(0))];
            f.blocks[3].insts.insert(0, Inst::Phi { dst: 3, ty: Ty::I32, incoming });
        }),
        ("dead phi %t2 was not removed", |f| f.blocks[3].term = Some(Term::Ret(Some(c(0))))),
        ("undef operand survives mem2reg", |f| f.blocks[3].term = Some(Term::Ret(Some(Value::Undef(Ty::I32))))),
    ];
    for (message, damage) in damages {
        let mut m = diamond();
        damage(&mut m.funcs[0]);
        verify(&m).unwrap_or_else(|e| panic!("only the promoted form forbids it: {e}"));
        let e = verify_promoted(&m).expect_err(message);
        assert!(e.contains(message), "expected `{message}` in:\n{e}");
    }
}

// --------------------------------------------------------------- ownership

/// The promoted level, and then that of ownership.
fn verify_all(m: &Module) -> Result<(), String> {
    verify_promoted(m).and_then(|_| check_owned(m, "the damage"))
}

/// The calls that free a value and nothing else, in the functions of a program.
fn frees(m: &Module) -> Vec<(usize, BlockId, usize)> {
    let mut all = Vec::new();
    for (f, func) in m.funcs.iter().enumerate() {
        for (b, block) in func.blocks.iter().enumerate() {
            for (i, inst) in block.insts.iter().enumerate() {
                let Inst::Call { name, args, .. } = inst else { continue };
                let one = ["fogu_str_drop", "fogu_bytes_free", "fogu_list_free", "fogu_map_free", "fogu_struct_drop", "fogu_cell_drop"];
                let frees = one.contains(&name.as_str()) || name.starts_with("$drop$") && name != "$drop$fn" || name.starts_with("drop$list$");
                if frees && matches!(args[0], Value::Temp(_) | Value::Param(_)) {
                    all.push((f, b, i));
                }
            }
        }
    }
    all
}

const OWNERS: &str = r#"
struct Item {
    name = ""
    parts: list<int> = []
}

fn item(n: int): Item {
    let i = new Item()
    i.name = "item " + str(n)
    i.parts = [n, n + 1]
    return i
}

fn keep(s: String): bool {
    print(s)
    return len(s) > 3
}

fn main() {
    let count = 0
    let last = item(0)
    for n in 1..4 {
        if keep("n" + str(n * 1000)) {
            count += 1
        }
        last = item(n)
        const data = bytes([n, 2])
        print(len(data))
    }
    const text = "a" + str(count)
    if count > 2 {
        keep(text)
    }
    print(last.name, last.parts)
}
"#;

fn owners() -> Module {
    let m = compile(OWNERS, &Passes::default());
    verify_all(&m).unwrap_or_else(|e| panic!("{e}\n{m}"));
    m
}

/// A pass that repeats a call that frees, or that moves a use after it, would give a program that corrupts its memory.
#[test]
fn a_value_freed_twice_or_used_after_that_is_refused() {
    let good = owners();
    let places = frees(&good);
    assert!(places.len() > 10, "{places:?}\n{good}");
    for (f, b, i) in places {
        let mut m = good.clone();
        let insts = &mut m.funcs[f].blocks[b].insts;
        let again = insts[i].clone();
        insts.insert(i + 1, again);
        let e = verify_all(&m).expect_err("freed twice");
        assert!(e.contains("[owned]") && e.contains("is freed again"), "{e}\n{m}");

        // the same value, read after it was freed
        let mut m = good.clone();
        let Inst::Call { args, .. } = &m.funcs[f].blocks[b].insts[i] else { unreachable!() };
        let peek = m.funcs.iter().position(|f| f.name == "__fogu_peek.i64.contents" || f.name == "__fogu_peek.i64.handle").unwrap();
        let length = m.funcs.iter().position(|f| f.name == "fogu_str_len").unwrap();
        let args = vec![args[0]];
        let Inst::Call { callee, .. } = &m.funcs[f].blocks[b].insts[i] else { unreachable!() };
        let callee = if m.funcs[*callee].params[0] == Ty::Str { length } else { peek };
        let read = Inst::Call { dst: None, callee, name: m.funcs[callee].name.clone(), args };
        m.funcs[f].blocks[b].insts.insert(i + 1, read);
        let e = verify_all(&m).expect_err("used after it was freed");
        assert!(e.contains("is used after it was freed"), "{e}\n{m}");
    }
}

/// A pass that takes a call that frees away leaves memory that nobody frees. Only for the values that the function made
/// and that never left their temporary: the others are not followed.
#[test]
fn a_value_that_nobody_frees_is_refused() {
    let good = owners();
    let mut seen = 0;
    for (f, b, i) in frees(&good) {
        let mut m = good.clone();
        m.funcs[f].blocks[b].insts.remove(i);
        let errs = verify_owned(&m);
        assert!(errs.iter().all(|e| e.msg.contains("is not freed when") || e.msg.contains("is made again, in a loop")), "{errs:?}\n{m}");
        seen += usize::from(!errs.is_empty());
    }
    assert!(seen >= 4, "{seen}\n{good}");
}

/// The value of `f`, made in the first block and freed as each case says, in the graph of `diamond`.
#[test]
fn ownership_is_followed_through_the_graph() {
    const MAKE: usize = 1;
    const FREE: usize = 2;
    let external = |name: &str, params: &[Ty], ret| Func {
        name: name.into(),
        external: true,
        live: vec![],
        fallible: false,
        params: params.to_vec(),
        ret,
        slots: vec![],
        slot_names: vec![],
        ntemps: 0,
        blocks: vec![],
    };
    let make = |dst| Inst::Call { dst: Some(dst), callee: MAKE, name: "fogu_struct_new".into(), args: vec![Value::ConstInt(1, Ty::I64)] };
    let free = |v| Inst::Call { dst: None, callee: FREE, name: "fogu_struct_drop".into(), args: vec![v] };
    let zero = Value::ConstInt(0, Ty::I64);
    let phi = |dst, a, b| Inst::Phi { dst, ty: Ty::I64, incoming: vec![(1, a), (2, b)] };
    let t = Value::Temp;
    let check = |insts: [Vec<Inst>; 4], cond: Value| {
        let blocks = insts.into_iter().zip([
            Term::CondBr { cond, then_bb: 1, else_bb: 2 },
            Term::Br(3),
            Term::Br(3),
            Term::Ret(None),
        ]);
        let f = Func {
            params: vec![Ty::Bool],
            external: false,
            ntemps: 4,
            blocks: blocks.map(|(insts, term)| Block { insts, term: Some(term) }).collect(),
            ..external("f", &[], Ty::Unit)
        };
        let funcs = vec![f, external("fogu_struct_new", &[Ty::I64], Ty::I64), external("fogu_struct_drop", &[Ty::I64], Ty::Unit)];
        verify_all(&Module { funcs, strings: vec![], files: vec![] })
    };
    let p = Value::Param(0);
    let refused = |r: Result<(), String>, message: &str| {
        let e = r.expect_err(message);
        assert!(e.contains(message), "expected `{message}` in:\n{e}");
    };
    // once in each path; and moved in one of them, where the variable has nil
    check([vec![make(0)], vec![free(t(0))], vec![free(t(0))], vec![]], p).unwrap();
    check([vec![make(0)], vec![free(t(0))], vec![], vec![phi(1, zero, t(0)), free(t(1))]], p).unwrap();
    // only if there is one
    let some = Inst::Cmp { dst: 1, op: CmpKind::Ne, ty: Ty::I64, lhs: t(0), rhs: zero };
    check([vec![make(0), some], vec![free(t(0))], vec![], vec![]], t(1)).unwrap();
    refused(check([vec![make(0)], vec![free(t(0))], vec![], vec![]], p), "%t0 is not freed when the function returns");
    refused(check([vec![make(0)], vec![free(t(0))], vec![], vec![free(t(0))]], p), "%t0 is freed again");
    refused(check([vec![make(0)], vec![free(t(0))], vec![], vec![phi(1, t(0), t(0)), free(t(1))]], p), "trivial phi");
    refused(check([vec![make(0), make(2)], vec![free(t(0))], vec![free(t(2))], vec![phi(1, t(0), t(2)), free(t(1))]], p), "%t1 is freed again");
    refused(check([vec![make(0)], vec![], vec![], vec![]], p), "%t0 is not freed when the function returns");
}
