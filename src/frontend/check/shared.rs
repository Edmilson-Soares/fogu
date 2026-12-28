//! The `shared struct`s of the standard library, as `sync.Mutex`. Each one is a channel with a name: it is
//! shared, counted and freed as every channel. Inside its methods `self` is that channel, of the type that
//! `new` made, and the parameters without a type are of the `T` of `Name<T>`.

use super::*;

/// The type of `Name` or `Name<T>`. Without a `T`, the channel is of `int`.
pub fn named(id: u32, name: TypeName, argument: Option<Type>) -> Option<Type> {
    if name.shared != Some(argument.is_some()) {
        return None;
    }
    Some(of(id, name.name, argument))
}

fn of(id: u32, name: &str, argument: Option<Type>) -> Type {
    let name = argument.map_or(name.to_string(), |t| format!("{name}<{}>", t.name()));
    Type::Chan(intern(Type::Named(id, Box::leak(name.into_boxed_str()), intern(argument.unwrap_or(Type::Int)))))
}

/// A method as a function; `new` has no `self`.
pub fn method(st: &Struct, f: &Function) -> Function {
    let mut f = f.clone();
    if !f.name.starts_with("new") {
        f.params.insert(0, Param { name: "self".into(), ty: None, needs: None, default: None, rest: false, span: f.span });
    }
    f.name = format!("{}.{}", st.name, f.name);
    f
}

impl Checker<'_> {
    /// `sync.Mutex()`; `None` if it is another kind of struct.
    pub(super) fn new_shared(&mut self, fr: &mut Frame, name: &str, args: &[Expr], span: Span) -> Option<R<TExpr>> {
        let (bare, argument) = name.split_once('<').map_or((name, None), |(bare, t)| (bare, t.strip_suffix('>')));
        let id = self.names.iter().position(|n| n.name == bare && n.shared.is_some())?;
        if self.is_worker(id) {
            return Some(self.make_worker(fr, id, args, span));
        }
        Some(self.make_shared(fr, id, argument, args, span))
    }

    fn make_shared(&mut self, fr: &mut Frame, id: usize, argument: Option<&str>, args: &[Expr], span: Span) -> R<TExpr> {
        let info = &self.structs[id];
        let (name, new, other) = (info.name, info.ctor, info.methods.get("new_to").map(|m| m.0));
        let item = match argument.map(|t| named_type(t, &self.names)) {
            None => None,
            Some(Some(Type::Str)) => Some(Type::String),
            Some(Some(t)) if self.names[id].shared == Some(true) && is_item(t) => Some(t),
            Some(_) => return fail(format!("'{name}' does not take that type"), span),
        };
        let takes = |f: &usize| self.prog.functions[*f].params.len() == args.len();
        let Some(f) = [new, other].into_iter().flatten().find(takes) else {
            let first = new.map_or(0, |f| self.prog.functions[f].params.len());
            return fail(format!("'{name}' takes {first} argument(s), got {}", args.len()), span);
        };
        let made = self.call_shared(fr, f, None, item, args, span)?;
        let Type::Chan(item) = made.ty else { unreachable!("`new` gives a channel") };
        Ok(TExpr { ty: of(id as u32, name, self.names[id].shared.filter(|g| *g).map(|_| *item)), ..made })
    }

    /// `mutex.lock()`.
    pub(super) fn shared_method(&mut self, fr: &mut Frame, object: TExpr, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        let ty = object.ty;
        let (this, id, item) = self.channel_inside(object);
        // what the calls of a worker do is not for the program
        let name = match name.strip_prefix('$') {
            Some(name) => name,
            None if self.is_worker(id) && name == "call" => return self.worker_call(fr, TExpr { ty, ..this }, args, span),
            None if self.is_worker(id) && matches!(name, "enter" | "leave") => "",
            None => name,
        };
        let find = |name: &str| self.structs[id].methods.get(name).map(|m| m.0);
        let takes = |f: usize| self.prog.functions[f].params.len() - 1;
        let Some(first) = find(name) else {
            return fail(format!("'{}' has no method '{name}'", self.structs[id].name), span);
        };
        let Some(f) = [Some(first), find(&format!("{name}_to"))].into_iter().flatten().find(|f| takes(*f) == args.len()) else {
            return fail(format!("'{name}' takes {} argument(s), got {}", takes(first), args.len()), span);
        };
        let item = self.names[id].shared.filter(|generic| *generic).map(|_| item);
        self.call_shared(fr, f, Some(this), item, args, span)
    }

    /// `mutex.locked` calls `get_locked`.
    pub(super) fn shared_field(&mut self, object: TExpr, name: &str, span: Span) -> R<TExpr> {
        let (this, id, _) = self.channel_inside(object);
        let Some(&(f, _)) = self.structs[id].methods.get(&format!("get_{name}")) else {
            return fail(format!("'{}' has no field '{name}'", self.structs[id].name), span);
        };
        self.call_shared(&mut Frame::default(), f, Some(this), None, &[], span)
    }

    /// The channel that the value is, its struct and the type of the items.
    fn channel_inside(&self, object: TExpr) -> (TExpr, usize, Type) {
        let object = self.follow(object);
        let Type::Chan(Type::Named(id, _, item)) = object.ty else { unreachable!("checked: a shared struct") };
        let (ty, span) = (Type::Chan(item), object.span);
        let kind = if is_place(&object) { TKind::CloneOpt(Box::new(object)) } else { object.kind };
        (TExpr { kind, ty, span }, *id as usize, **item)
    }

    /// The arguments have a new owner, as those of a task.
    fn call_shared(&mut self, fr: &mut Frame, f: usize, this: Option<TExpr>, item: Option<Type>, args: &[Expr], span: Span) -> R<TExpr> {
        let function = self.prog.functions[f].clone();
        let skip = usize::from(this.is_some());
        let mut values: Vec<TExpr> = this.into_iter().collect();
        for (p, a) in function.params.iter().skip(skip).zip(args) {
            let v = match (&p.ty, item) {
                (Some(t), _) => {
                    let want = annotation(t, &self.names)?;
                    if want == Type::Int && p.name == "ms" { self.milliseconds(fr, a)? } else { self.value_as(fr, a, want)? }
                }
                (None, Some(t)) => self.value_as(fr, a, t)?,
                (None, None) => self.value(fr, a)?,
            };
            let v = if v.ty == Type::Str && p.ty.is_none() { owned(v) } else { v };
            if !is_item(v.ty) && p.ty.is_none() {
                return fail(format!("'{}' cannot keep a {}", function.name, v.ty.name()), a.span);
            }
            values.push(v);
        }
        let types = values.iter().zip(&function.params).map(|(v, p)| p.ty.as_ref().map_or(Ok(v.ty), |t| annotation(t, &self.names)));
        let types = types.collect::<R<Vec<_>>>()?;
        let (id, ret) = self.instantiate(f, types, span).map_err(|d| {
            if self.is_standard(d.span) { Diagnostic::new(format!("invalid arguments for '{}': {}", function.name, d.message), span) } else { d }
        })?;
        Ok(TExpr { kind: TKind::Call(id, values), ty: ret, span })
    }
}

// ---- sync.Worker ----
//
// `w.call(a, b)` is a call of this function, which the checker writes with the types of the arguments:
//
//     fn($w, $0, $1) {
//         if !$w.enter() { return nil, error("the worker is closed", "CLOSED") }
//         defer $w.leave()
//         return <-(fg work($0, $1)), nil
//     }
//
// The task runs beside the first core (`fogu_spawn_worker`). Which function it is, is in the type of the worker.

const CLOSED: &str = "the worker is closed";

impl Checker<'_> {
    fn is_worker(&self, id: usize) -> bool {
        self.is_standard(self.struct_span(id)) && super::super::modules::demangle(self.names[id].name).rsplit('.').next() == Some("Worker")
    }

    fn struct_span(&self, id: usize) -> Span {
        self.structs[id].ctor.map_or(Span::default(), |f| self.prog.functions[f].span)
    }

    fn make_worker(&mut self, fr: &mut Frame, id: usize, args: &[Expr], span: Span) -> R<TExpr> {
        let note = "sync.Worker(work), where 'work' is a function of the program, or sync.Worker((n) => n * 2)";
        let refused = |message: String, at: Span| Err(Diagnostic::new(message, at).with_note(note));
        let [work] = args else {
            return refused(format!("a worker is made of one function, got {} argument(s)", args.len()), span);
        };
        let (name, work) = match &work.kind {
            ExprKind::Str(_) | ExprKind::Template(_) => {
                return refused("a worker is made of a function, and not of a file or of code: import what the file has".into(), work.span)
            }
            ExprKind::Var(n) => match self.inner(fr, n) {
                Some(i) => (n.clone(), Expr { kind: ExprKind::Lambda(Box::new((*i.function).clone())), span: i.function.span }),
                None if self.named_function(fr, n).is_some() => (super::super::modules::demangle(n), work.clone()),
                None => return refused(format!("a worker is made of a function, and '{n}' is a variable, or does not exist"), work.span),
            },
            ExprKind::Lambda(_) => ("fn".to_string(), work.clone()),
            _ => return refused("a worker is made of a function that the compiler knows".into(), work.span),
        };
        if let ExprKind::Lambda(f) = &work.kind {
            let (used, _) = self.around(fr, Inner { function: Rc::new((**f).clone()), depth: fr.scopes.len() - 1 })?;
            if let Some((name, _)) = used.first() {
                return Err(Diagnostic::new(format!("a worker cannot keep '{name}', a variable of the function around it"), span)
                    .with_note("give it as an argument of the call"));
            }
        }
        // the same function is the same type
        let same = |w: &Expr| match (&w.kind, &work.kind) {
            (ExprKind::Var(a), ExprKind::Var(b)) => a == b,
            (ExprKind::Lambda(a), ExprKind::Lambda(b)) => a.span == b.span,
            _ => false,
        };
        let name = match self.workers.iter().find(|w| same(&w.1)) {
            Some(w) => w.0,
            None => {
                let mut name = format!("Worker({name})");
                while self.workers.iter().any(|w| w.0 == name) {
                    name.push('\'');
                }
                let name: &'static str = Box::leak(name.into_boxed_str());
                self.workers.push((name, work));
                name
            }
        };
        let new = self.structs[id].ctor.expect("a worker has a `new`");
        let made = self.call_shared(fr, new, None, None, &[], span)?;
        Ok(TExpr { ty: Type::Chan(intern(Type::Named(id as u32, name, intern(Type::Int)))), ..made })
    }

    fn worker_call(&mut self, fr: &mut Frame, this: TExpr, args: &[Expr], span: Span) -> R<TExpr> {
        let Type::Chan(Type::Named(_, name, _)) = this.ty else { unreachable!("checked: a worker") };
        let Some(work) = self.workers.iter().find(|w| w.0 == *name).map(|w| w.1.clone()) else {
            return Err(Diagnostic::new("the function of this worker is not known here", span).with_note("leave the type out: the compiler takes it from sync.Worker(...)"));
        };
        let f = match &work.kind {
            ExprKind::Var(n) => self.prog.functions[self.prog.functions.iter().position(|f| f.name == *n).expect("it was there")].clone(),
            ExprKind::Lambda(f) => (**f).clone(),
            _ => unreachable!("one of these two"),
        };
        if f.params.iter().any(|p| p.rest) {
            return fail("the function of a worker cannot take '...': give it a list", span);
        }
        let shown = if f.name == "fn" { "this function".to_string() } else { super::super::modules::demangle(&f.name) };
        let (values, types) = self.task_arguments(fr, &shown, &f, args, span)?;
        let types: Vec<Type> = types.into_iter().filter(|t| *t != ABSENT).collect();
        if values.iter().any(|v| v.ty == Type::Unknown) {
            return Ok(TExpr { kind: TKind::Nil, ty: Type::Unknown, span });
        }
        let var = |n: String| Expr { kind: ExprKind::Var(n), span };
        let given: Vec<Expr> = (0..values.len()).map(|i| var(format!("${i}"))).collect();
        let call = match &work.kind {
            ExprKind::Var(n) => ExprKind::Call(n.clone(), given),
            _ => ExprKind::CallValue(Box::new(work), given),
        };
        // nothing of the function around it is seen
        let mut alone = Frame { scopes: vec![HashMap::new()], ..Frame::default() };
        for (i, t) in types.iter().enumerate() {
            alone.scopes[0].insert(format!("${i}"), Var { mutable: false, place: Place::Local(i), ty: *t, decl: None, outer: false, constant: false });
            alone.locals.push((format!("${i}"), *t));
        }
        let call = Expr { kind: call, span };
        let ret = self.work(&mut alone, &call)?.ty;
        let answer = Expr { kind: ExprKind::Recv(Box::new(Expr { kind: ExprKind::Work(Box::new(call)), span })), span };
        let stmt = |kind| Stmt { kind, span };
        let nil = || Expr { kind: ExprKind::Nil, span };
        let method = |n: &str| Expr { kind: ExprKind::MethodCall(Box::new(var("$w".into())), n.into(), Vec::new()), span };
        let text = |t: &str| Expr { kind: ExprKind::Str(t.into()), span };
        let closed = Expr { kind: ExprKind::Call("error".into(), vec![text(CLOSED), text("CLOSED")]), span };
        let single = matches!(ret, Type::Unit | Type::Error);
        let refused = if single { StmtKind::Return(Some(closed)) } else { StmtKind::ReturnPair(nil(), closed) };
        let mut body = vec![
            stmt(StmtKind::If { cond: Expr { kind: ExprKind::Not(Box::new(method("$enter"))), span }, then: vec![stmt(refused)], els: Vec::new() }),
            stmt(StmtKind::Defer { body: vec![stmt(StmtKind::Expr(method("$leave")))], call: true }),
        ];
        match ret {
            Type::Unit => body.extend([stmt(StmtKind::Expr(answer)), stmt(StmtKind::Return(Some(nil())))]),
            Type::Error => body.push(stmt(StmtKind::Return(Some(answer)))),
            Type::Fallible(_) => body.extend([
                stmt(StmtKind::LetPair { value: "$v".into(), error: "$e".into(), mutable: false, init: answer }),
                stmt(StmtKind::ReturnPair(var("$v".into()), var("$e".into()))),
            ]),
            _ => body.push(stmt(StmtKind::ReturnPair(answer, nil()))),
        }
        let param = |name: String| Param { name, ty: None, needs: None, default: None, rest: false, span };
        let params = std::iter::once("$w".to_string()).chain((0..values.len()).map(|i| format!("${i}"))).map(param).collect();
        let f = Function { name: "fn".into(), params, ret: None, needs: None, body, short: false, span };
        let place = FnType { params: std::iter::once(this.ty).chain(types).collect(), ret: Type::Unknown };
        let mut blank = Frame { scopes: vec![HashMap::new()], ..Frame::default() };
        let made = self.lambda(&mut blank, &f, Some(&place), false, span)?;
        let (TKind::Closure(id, _), Type::Fn(t)) = (made.kind, made.ty) else { unreachable!("a function that keeps nothing") };
        Ok(TExpr { kind: TKind::Call(id, std::iter::once(this).chain(values).collect()), ty: t.ret, span })
    }

    /// The call that the task of a worker makes.
    pub(super) fn work(&mut self, fr: &mut Frame, call: &Expr) -> R<TExpr> {
        let ExprKind::CallValue(f, args) = &call.kind else { return self.spawn(fr, call, true) };
        let ExprKind::Lambda(f) = &f.kind else { unreachable!("written by the compiler") };
        let values = args.iter().map(|a| self.value(fr, a)).collect::<R<Vec<_>>>()?;
        let place = FnType { params: values.iter().map(|v| v.ty).collect(), ret: Type::Unknown };
        let mut blank = Frame { scopes: vec![HashMap::new()], ..Frame::default() };
        let made = self.lambda(&mut blank, f, Some(&place), false, f.span)?;
        let (TKind::Closure(id, _), Type::Fn(t)) = (made.kind, made.ty) else { unreachable!("a function that keeps nothing") };
        Ok(TExpr { kind: TKind::Call(id, values), ty: t.ret, span: call.span })
    }
}

/// What a worker runs reaches nothing that the whole program shares: it runs at the same time as the rest.
pub(super) fn alone(p: &TProgram) -> R<()> {
    use super::super::cores::{free, statements, Part};
    let free = free(p);
    let mut wrong = None;
    for f in p.functions.iter().chain(std::iter::once(&p.main)) {
        statements(&f.body, &mut |part| {
            if let Part::Expr(TExpr { kind: TKind::Spawn(call, name, true), .. }) = part {
                if !free.task(call) && wrong.is_none() {
                    wrong = Some((name.clone(), call.span));
                }
            }
        });
    }
    let Some((name, span)) = wrong else { return Ok(()) };
    let shown = if name == "fn" { "this function".to_string() } else { format!("'{name}'") };
    Err(Diagnostic::new(format!("{shown} cannot run in a worker: it uses something that the whole program shares"), span)
        .with_note("a variable outside the functions that can change, a file, a process, or an any: give it what it needs as arguments"))
}

/// May a channel have it?
fn is_item(t: Type) -> bool {
    !matches!(t, Type::Ref(..) | Type::Ptr(..) | Type::Error | Type::Optional(_) | Type::Fallible(_) | Type::Task(_) | Type::Unit)
}
