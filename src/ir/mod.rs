//! Fogu IR: our own intermediate representation (CFG of basic blocks,
//! variables in memory "slots", single-assignment temporaries).
//!
//! Semantics defined by the IR itself (not by LLVM):
//! - `add/sub/mul/neg` and casts wrap (two's complement);
//! - `div/rem` assume divisor != 0 and not being `MIN / -1`; the lowering emits
//!   the guards that lead to `trap` (so `div/rem` are pure and removable);
//! - the IR can be in two forms: with variables in slots (`load`/`store`, output of the
//!   lowering) or in SSA (`phi`, after `ssa::mem2reg`); `phi` always comes at the start
//!   of the block and has one incoming entry per predecessor;
//! - `undef` exists in the model but the compiler never produces it: the language requires
//!   initialisation and `mem2reg` refuses reads without a definition; `verify_promoted` rejects it;
//! - structural property of the CFG: each edge `A -> B` is unique and corresponds to exactly
//!   one entry `[A: v]` in the `phi` of B; any transformation that creates, removes or redirects
//!   an edge updates those `phi` in the same step (see `remove_phi_incoming` in `opt`);
//! - `condbr c, X, X` (two equal targets) is not valid: it is normalised to `br X`, so
//!   that each CFG edge corresponds to exactly one `phi` entry;
//! - `trap` terminates the program with a message and exit code 101.

pub mod cfg;
pub mod gvn;
pub mod sccp;
pub mod metrics;
pub mod once;
pub mod opt;
pub mod owned;
pub mod ssa;
pub mod verify;

use crate::types::Ty;
use std::fmt;

pub type TempId = usize;
pub type BlockId = usize;
pub type SlotId = usize;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Temp(TempId),
    Param(usize),
    ConstInt(i64, Ty),
    ConstBool(bool),
    /// Index into `Module::strings`.
    Str(usize),
    /// Undefined value of the given type (variable not initialised on some path).
    Undef(Ty),
    /// Result of a call without a value; never used.
    Unit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinKind {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpKind {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CmpKind {
    /// The same question about `b` and `a`.
    pub fn swapped(self) -> CmpKind {
        match self {
            CmpKind::Lt => CmpKind::Gt,
            CmpKind::Le => CmpKind::Ge,
            CmpKind::Gt => CmpKind::Lt,
            CmpKind::Ge => CmpKind::Le,
            same => same,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrapKind {
    DivByZero,
    DivOverflow,
}

#[derive(Debug, Clone)]
pub enum Inst {
    Bin { dst: TempId, op: BinKind, ty: Ty, lhs: Value, rhs: Value },
    /// `ty` is the type of the operands; the result is bool.
    Cmp { dst: TempId, op: CmpKind, ty: Ty, lhs: Value, rhs: Value },
    Neg { dst: TempId, ty: Ty, val: Value },
    Not { dst: TempId, val: Value },
    Cast { dst: TempId, from: Ty, to: Ty, val: Value },
    Load { dst: TempId, slot: SlotId },
    Store { slot: SlotId, val: Value },
    /// Only in SSA: one (predecessor, value) pair per incoming edge.
    Phi { dst: TempId, ty: Ty, incoming: Vec<(BlockId, Value)> },
    /// `dst` is `None` when the function returns no value or the result is not used.
    Call { dst: Option<TempId>, callee: usize, name: String, args: Vec<Value> },
}

#[derive(Debug, Clone)]
pub enum Term {
    Ret(Option<Value>),
    Br(BlockId),
    CondBr { cond: Value, then_bb: BlockId, else_bb: BlockId },
    Trap(TrapKind),
    Unreachable,
}

#[derive(Debug, Clone, Default)]
pub struct Block {
    pub insts: Vec<Inst>,
    pub term: Option<Term>,
}

#[derive(Debug, Clone)]
pub struct Func {
    pub name: String,
    /// `extern fn`: no blocks.
    pub external: bool,
    /// It returns `(T, error)`: the generated function gives the error beside its value.
    pub fallible: bool,
    pub params: Vec<Ty>,
    pub ret: Ty,
    /// For the parameters that are the address of a value: how many bytes are there for sure. 0, or no entry, for the others.
    /// After them, the same of what the function gives.
    pub live: Vec<u32>,
    pub slots: Vec<Ty>,
    pub slot_names: Vec<String>,
    pub ntemps: usize,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone)]
pub struct Module {
    pub funcs: Vec<Func>,
    /// String literals (UTF-8, without the final NUL).
    pub strings: Vec<String>,
    /// The files of `fogu:embedded`, as `driver::embedded` packs them; empty if there are none.
    pub files: Vec<u8>,
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Temp(t) => write!(f, "%t{t}"),
            Value::Param(p) => write!(f, "%p{p}"),
            Value::ConstInt(n, _) => write!(f, "{n}"),
            Value::ConstBool(b) => write!(f, "{b}"),
            Value::Str(i) => write!(f, "str#{i}"),
            Value::Undef(_) => write!(f, "undef"),
            Value::Unit => write!(f, "()"),
        }
    }
}

impl fmt::Display for Inst {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Inst::Bin { dst, op, ty, lhs, rhs } => {
                write!(f, "%t{dst} = {} {ty} {lhs}, {rhs}", format!("{op:?}").to_lowercase())
            }
            Inst::Cmp { dst, op, ty, lhs, rhs } => {
                write!(f, "%t{dst} = cmp {} {ty} {lhs}, {rhs}", format!("{op:?}").to_lowercase())
            }
            Inst::Neg { dst, ty, val } => write!(f, "%t{dst} = neg {ty} {val}"),
            Inst::Not { dst, val } => write!(f, "%t{dst} = not {val}"),
            Inst::Cast { dst, from, to, val } => write!(f, "%t{dst} = cast {from} {val} to {to}"),
            Inst::Phi { dst, ty, incoming } => {
                let a: Vec<String> = incoming.iter().map(|(b, v)| format!("[bb{b}: {v}]")).collect();
                write!(f, "%t{dst} = phi {ty} {}", a.join(", "))
            }
            Inst::Load { dst, slot } => write!(f, "%t{dst} = load s{slot}"),
            Inst::Store { slot, val } => write!(f, "store s{slot}, {val}"),
            Inst::Call { dst, name, args, .. } => {
                let a: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                match dst {
                    Some(d) => write!(f, "%t{d} = call {name}({})", a.join(", ")),
                    None => write!(f, "call {name}({})", a.join(", ")),
                }
            }
        }
    }
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Term::Ret(Some(v)) => write!(f, "ret {v}"),
            Term::Ret(None) => write!(f, "ret"),
            Term::Br(b) => write!(f, "br bb{b}"),
            Term::CondBr { cond, then_bb, else_bb } => {
                write!(f, "condbr {cond}, bb{then_bb}, bb{else_bb}")
            }
            Term::Trap(k) => write!(f, "trap {k:?}"),
            Term::Unreachable => write!(f, "unreachable"),
        }
    }
}

impl fmt::Display for Func {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let params: Vec<String> =
            self.params.iter().enumerate().map(|(i, t)| format!("{t} %p{i}")).collect();
        let sig = format!("{}({}) -> {}", self.name, params.join(", "), self.ret);
        if self.external {
            return writeln!(f, "extern fn {sig}");
        }
        writeln!(f, "fn {sig} {{")?;
        for (i, (t, n)) in self.slots.iter().zip(&self.slot_names).enumerate() {
            writeln!(f, "  slot s{i}: {t}  ; {n}")?;
        }
        for (i, b) in self.blocks.iter().enumerate() {
            writeln!(f, "bb{i}:")?;
            for inst in &b.insts {
                writeln!(f, "  {inst}")?;
            }
            if let Some(t) = &b.term {
                writeln!(f, "  {t}")?;
            }
        }
        writeln!(f, "}}")
    }
}

impl fmt::Display for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, s) in self.strings.iter().enumerate() {
            writeln!(f, "string str#{i} = {s:?}")?;
        }
        if !self.strings.is_empty() {
            writeln!(f)?;
        }
        for (i, func) in self.funcs.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{func}")?;
        }
        Ok(())
    }
}

// ---------- utilities shared by verifier, SSA and optimiser ----------

impl Inst {
    pub fn dst(&self) -> Option<TempId> {
        match self {
            Inst::Bin { dst, .. }
            | Inst::Cmp { dst, .. }
            | Inst::Neg { dst, .. }
            | Inst::Not { dst, .. }
            | Inst::Cast { dst, .. }
            | Inst::Load { dst, .. }
            | Inst::Phi { dst, .. } => Some(*dst),
            Inst::Call { dst, .. } => *dst,
            Inst::Store { .. } => None,
        }
    }

    pub fn operands(&self) -> Vec<Value> {
        let mut v = Vec::new();
        let mut c = self.clone();
        map_inst_operands(&mut c, |x| {
            v.push(x);
            x
        });
        v
    }
}

impl Term {
    pub fn operands(&self) -> Vec<Value> {
        match self {
            Term::Ret(Some(v)) => vec![*v],
            Term::CondBr { cond, .. } => vec![*cond],
            _ => vec![],
        }
    }

    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Term::Br(b) => vec![*b],
            Term::CondBr { then_bb, else_bb, .. } => vec![*then_bb, *else_bb],
            _ => vec![],
        }
    }
}

pub(crate) fn map_inst_operands(i: &mut Inst, mut f: impl FnMut(Value) -> Value) {
    match i {
        Inst::Bin { lhs, rhs, .. } | Inst::Cmp { lhs, rhs, .. } => {
            *lhs = f(*lhs);
            *rhs = f(*rhs);
        }
        Inst::Neg { val, .. }
        | Inst::Not { val, .. }
        | Inst::Cast { val, .. }
        | Inst::Store { val, .. } => *val = f(*val),
        Inst::Load { .. } => {}
        Inst::Phi { incoming, .. } => {
            for (_, v) in incoming {
                *v = f(*v);
            }
        }
        Inst::Call { args, .. } => {
            for a in args {
                *a = f(*a);
            }
        }
    }
}

pub(crate) fn map_term_operands(t: &mut Term, mut f: impl FnMut(Value) -> Value) {
    match t {
        Term::Ret(Some(v)) => *v = f(*v),
        Term::CondBr { cond, .. } => *cond = f(*cond),
        _ => {}
    }
}

/// Follows the chain of `temp -> value` substitutions to a final value.
pub(crate) fn resolve(repl: &std::collections::HashMap<TempId, Value>, mut v: Value) -> Value {
    while let Value::Temp(t) = v {
        match repl.get(&t) {
            Some(n) => v = *n,
            None => break,
        }
    }
    v
}
