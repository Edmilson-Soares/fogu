//! An error that a call gave is read before its variable gets another one: `last = save(i)` in a loop would keep only
//! the error of the last turn. The first statement that mentions a new error is judged where it is declared
//! (`unchecked_error`); here the program is followed as it runs, through the loops.
//!
//! What is refused is lost for sure in a turn of the loop: where two paths meet, an error is unread if it is so in
//! both, because they may depend on one another. Only from one turn to the next is it enough that one path has it.

use super::check::*;
use super::own::contains;
use crate::diag::{Diagnostic, Span};
use std::collections::HashMap;

type R<T> = Result<T, Diagnostic>;
/// The variables with an error that nobody has read, and where it came from; nothing if this place is never reached.
type Unread = Option<HashMap<usize, Span>>;

fn meet(a: Unread, b: Unread) -> Unread {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            a.retain(|l, _| b.contains_key(l));
            Some(a)
        }
        (a, b) => a.or(b),
    }
}

#[derive(Default)]
struct Loop {
    breaks: Unread,
    /// What each `continue` leaves for the next turn.
    turns: HashMap<usize, Span>,
}

struct Walk<'a> {
    f: &'a TFunction,
    loops: Vec<Loop>,
}

/// The first error of each function.
pub fn check(p: &TProgram) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for f in p.functions.iter().chain(std::iter::once(&p.main)) {
        if f.locals.iter().any(|l| l.1 == Type::Error) {
            found.extend(Walk { f, loops: Vec::new() }.stmts(&f.body, Some(HashMap::new())).err());
        }
    }
    found
}

impl Walk<'_> {
    fn reads(&self, now: &mut Unread, e: &TExpr) {
        if let Some(now) = now.as_mut().filter(|n| !n.is_empty()) {
            now.retain(|l, _| {
                !contains(e, &|k| matches!(k, TKind::Load(Place::Local(x)) | TKind::Move(Place::Local(x)) | TKind::AddrOf(Place::Local(x)) if x == l))
            });
        }
    }

    /// `p` gets the value of `e`; a variable that a function keeps may be read there.
    fn write(&self, now: &mut Unread, p: Place, e: &TExpr) {
        let (Some(now), Place::Local(l)) = (now, p) else { return };
        now.remove(&l);
        let given = matches!(e.kind, TKind::Call(..) | TKind::CallValue(..) | TKind::Recv(_));
        if given && self.f.locals[l].1 == Type::Error && !self.f.boxed.contains(&l) {
            now.insert(l, e.span);
        }
    }

    fn stmts(&mut self, body: &[TStmt], mut now: Unread) -> R<Unread> {
        for s in body {
            now = self.stmt(s, now)?;
        }
        Ok(now)
    }

    fn stmt(&mut self, s: &TStmt, mut now: Unread) -> R<Unread> {
        match s {
            TStmt::Store(p, e) => {
                self.reads(&mut now, e);
                self.write(&mut now, *p, e);
            }
            TStmt::Assign(p, e) => {
                self.reads(&mut now, e);
                if let (Some(now), Place::Local(l)) = (&now, p) {
                    if let Some(from) = now.get(l) {
                        let name = &self.f.locals[*l].0;
                        let message = format!("the error '{name}' is replaced before it is checked: check it first, or write '_' to discard it");
                        let which = if *from == e.span { "each turn of the loop replaces the error of the one before" } else { "the error of line {line} is lost here" };
                        return Err(Diagnostic::new(message, e.span).with_note_at(which.to_string(), *from));
                    }
                }
                self.write(&mut now, *p, e);
            }
            TStmt::StorePair(v, error, call) => {
                self.reads(&mut now, call);
                for p in v.iter().chain([error]) {
                    self.write(&mut now, *p, call);
                }
            }
            TStmt::Drop { places, .. } => {
                if let Some(now) = &mut now {
                    now.retain(|l, _| !places.contains(&Place::Local(*l)));
                }
            }
            TStmt::Poke(a, b) | TStmt::SetField(a, _, b) | TStmt::Send(a, b) => {
                self.reads(&mut now, a);
                self.reads(&mut now, b);
            }
            TStmt::SetIndex(a, b, c) => [a, b, c].into_iter().for_each(|e| self.reads(&mut now, e)),
            TStmt::Print(args) => args.iter().for_each(|e| self.reads(&mut now, e)),
            TStmt::Expr(e) | TStmt::Spawn(e) | TStmt::Discard(e) => self.reads(&mut now, e),
            TStmt::If(c, a, b) => {
                self.reads(&mut now, c);
                let first = self.stmts(a, now.clone())?;
                let second = self.stmts(b, now)?;
                now = meet(first, second);
            }
            TStmt::Loop { cond, body, step } => {
                let Some(mut head) = now else { return Ok(None) };
                loop {
                    let mut turn = Some(head.clone());
                    cond.iter().for_each(|c| self.reads(&mut turn, c));
                    let mut out = cond.as_ref().and(turn.clone());
                    self.loops.push(Loop::default());
                    let end = self.stmts(body, turn);
                    let left = self.loops.pop().expect("pushed above");
                    let mut next = left.turns;
                    next.extend(end?.unwrap_or_default());
                    let next = self.stmts(step, Some(next))?.unwrap_or_default();
                    let known = head.len();
                    for (l, from) in next {
                        head.entry(l).or_insert(from);
                    }
                    if head.len() == known {
                        out = meet(out, left.breaks);
                        return Ok(out);
                    }
                }
            }
            TStmt::Break => {
                if let Some(l) = self.loops.last_mut() {
                    l.breaks = meet(l.breaks.take(), now);
                }
                return Ok(None);
            }
            TStmt::Continue => {
                if let Some(l) = self.loops.last_mut() {
                    l.turns.extend(now.unwrap_or_default());
                }
                return Ok(None);
            }
            TStmt::Return(..) | TStmt::ReturnPair(..) => return Ok(None),
            TStmt::Select { cases, default } => {
                for c in cases {
                    match &c.op {
                        TOp::Receive(e, _) | TOp::Task(e) | TOp::Timeout(e) => self.reads(&mut now, e),
                        TOp::Send(a, b) => {
                            self.reads(&mut now, a);
                            self.reads(&mut now, b);
                        }
                    }
                }
                let mut after = None;
                for body in cases.iter().map(|c| &c.body).chain(default) {
                    let end = self.stmts(body, now.clone())?;
                    after = meet(after, end);
                }
                now = after;
            }
        }
        Ok(now)
    }
}
