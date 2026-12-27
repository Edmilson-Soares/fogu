//! Which tasks may run on any core (`fogu_spawn_free`): those whose functions reach nothing that the whole
//! program shares. The others stay on the first core, where only one runs at a time, so that no program
//! has a data race. When it is not certain, the task stays.

use super::check::{Place, TExpr, TKind, TOp, TProgram, TStmt, Type};
use std::collections::HashSet;

/// The native functions whose state belongs to each core, or has locks. The modules with files, processes
/// and signals are not here, nor is what the program declares in C.
const FREE: &[&str] = &["fogu_bytes_", "fogu_text_", "fogu_json_", "fogu_cli_", "fogu_math_", "fogu_crypto_", "fogu_time_", "fogu_net_", "fogu_http_", "fogu_tls_", "fogu_io_print", "fogu_toml_", "fogu_regex_", "fogu_log_", "fogu_csv_", "fogu_sync_"];

#[derive(Default)]
struct Reach {
    shared: bool,
    calls: HashSet<usize>,
    /// Types of the functions that it calls as values.
    values: HashSet<Type>,
}

pub struct Free {
    functions: Vec<bool>,
    /// The types of function whose values may all leave.
    values: HashSet<Type>,
}

impl Free {
    /// May the task of this call run on any core?
    pub fn task(&self, call: &TExpr) -> bool {
        match &call.kind {
            TKind::Call(f, _) => self.functions[*f],
            TKind::CallValue(f, _) => self.values.contains(&f.ty),
            _ => false,
        }
    }
}

pub fn free(p: &TProgram) -> Free {
    let constant = constants(p);
    let mut all: Vec<Reach> = p
        .functions
        .iter()
        .map(|f| {
            let mut r = Reach::default();
            statements(&f.body, &mut |part| reach(part, p, &constant, &mut r));
            r
        })
        .collect();
    // until nothing changes: a function shares what those that it calls share
    loop {
        let blocked: HashSet<Type> = p.closures.iter().filter(|c| all[c.function].shared).map(|c| c.ty).collect();
        let next: Vec<usize> = (0..all.len())
            .filter(|&i| !all[i].shared && (all[i].calls.iter().any(|&c| all[c].shared) || !all[i].values.is_disjoint(&blocked)))
            .collect();
        if next.is_empty() {
            let values = p.closures.iter().map(|c| c.ty).filter(|t| !blocked.contains(t)).collect();
            return Free { functions: all.iter().map(|r| !r.shared).collect(), values };
        }
        next.into_iter().for_each(|i| all[i].shared = true);
    }
}

enum Part<'a> {
    Expr(&'a TExpr),
    Write(Place),
}

fn reach(part: Part, p: &TProgram, constant: &HashSet<usize>, r: &mut Reach) {
    let global = |place: &Place| matches!(place, Place::Global(g) if !constant.contains(g));
    match part {
        Part::Write(place) => r.shared |= matches!(place, Place::Global(_)),
        Part::Expr(e) => match &e.kind {
            TKind::Load(place) => r.shared |= global(place),
            TKind::Move(place) | TKind::AddrOf(place) => r.shared |= matches!(place, Place::Global(_)),
            TKind::Extern(i, _) => r.shared |= !FREE.iter().any(|f| p.externs[*i].name.starts_with(f)),
            TKind::Call(f, _) | TKind::New(_, Some((f, _))) => {
                r.calls.insert(*f);
            }
            TKind::CallValue(f, _) => {
                r.values.insert(f.ty);
            }
            _ => {}
        },
    }
}

/// The globals that never change: those of `const`, which cannot change inside either, and those with a
/// simple value that only `main` writes, once and outside a loop.
fn constants(p: &TProgram) -> HashSet<usize> {
    let mut writes = vec![0; p.globals.len()];
    let mut count = |place: Place, by: usize| {
        if let Place::Global(g) = place {
            writes[g] += by;
        }
    };
    for f in &p.functions {
        statements(&f.body, &mut |part| match part {
            Part::Write(place) => count(place, 2),
            Part::Expr(TExpr { kind: TKind::AddrOf(place) | TKind::Move(place), .. }) => count(*place, 2),
            _ => {}
        });
    }
    fn main(body: &[TStmt], by: usize, count: &mut dyn FnMut(Place, usize)) {
        for s in body {
            if let TStmt::Loop { body, step, .. } = s {
                main(body, 2, count);
                main(step, 2, count);
                continue;
            }
            statements(std::slice::from_ref(s), &mut |part| match part {
                Part::Write(place) => count(place, by),
                Part::Expr(TExpr { kind: TKind::AddrOf(place) | TKind::Move(place), .. }) => count(*place, 2),
                _ => {}
            });
        }
    }
    main(&p.main.body, 1, &mut count);
    (0..p.globals.len()).filter(|g| p.fixed.contains(g) || (writes[*g] <= 1 && !p.globals[*g].is_owned())).collect()
}

/// Every expression and every write of the statements, also of what is inside them.
fn statements(body: &[TStmt], see: &mut dyn FnMut(Part)) {
    for s in body {
        match s {
            TStmt::Store(p, e) | TStmt::Assign(p, e) => {
                see(Part::Write(*p));
                expression(e, see);
            }
            TStmt::Poke(a, b) | TStmt::SetField(a, _, b) | TStmt::Send(a, b) => {
                expression(a, see);
                expression(b, see);
            }
            TStmt::SetIndex(a, b, c) => [a, b, c].into_iter().for_each(|e| expression(e, see)),
            TStmt::Print(args) => args.iter().for_each(|e| expression(e, see)),
            TStmt::Expr(e) | TStmt::Discard(e) => expression(e, see),
            TStmt::If(c, a, b) => {
                expression(c, see);
                statements(a, see);
                statements(b, see);
            }
            TStmt::Loop { cond, body, step } => {
                cond.iter().for_each(|e| expression(e, see));
                statements(body, see);
                statements(step, see);
            }
            TStmt::Return(e, _) => e.iter().for_each(|e| expression(e, see)),
            TStmt::ReturnPair(v, e, _) => {
                v.iter().for_each(|e| expression(e, see));
                expression(e, see);
            }
            TStmt::StorePair(v, error, call) => {
                v.iter().for_each(|p| see(Part::Write(*p)));
                see(Part::Write(*error));
                expression(call, see);
            }
            // the new task is judged by itself; here are only its arguments
            TStmt::Spawn(call) => match &call.kind {
                TKind::Call(_, args) => args.iter().for_each(|e| expression(e, see)),
                TKind::CallValue(f, args) => {
                    expression(f, see);
                    args.iter().for_each(|e| expression(e, see));
                }
                _ => expression(call, see),
            },
            TStmt::Select { cases, default } => {
                for case in cases {
                    match &case.op {
                        TOp::Receive(c, p) => {
                            see(Part::Write(*p));
                            expression(c, see);
                        }
                        TOp::Send(c, v) => {
                            expression(c, see);
                            expression(v, see);
                        }
                        TOp::Timeout(e) | TOp::Task(e) => expression(e, see),
                    }
                    statements(&case.body, see);
                }
                default.iter().for_each(|b| statements(b, see));
            }
            TStmt::Drop { .. } | TStmt::Break | TStmt::Continue => {}
        }
    }
}

fn expression(e: &TExpr, see: &mut dyn FnMut(Part)) {
    see(Part::Expr(e));
    super::own::children(e).into_iter().for_each(|c| expression(c, see));
}
