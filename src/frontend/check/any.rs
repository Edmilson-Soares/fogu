//! `any` in the checker: what goes in and out of it, and its operations, which are calls of the runtime.

use super::super::cores::{statements, Part};
use super::*;

/// Can a value of this type be part of an `any`?
pub(super) fn convertible(t: Type) -> bool {
    match t {
        Type::Ref(..) | Type::Ptr(..) | Type::Fallible(_) | Type::Unit => false,
        Type::Optional(t) | Type::List(t) | Type::Array(t, _) => convertible(*t),
        Type::Map(k, v) => *k == Type::String && convertible(*v),
        Type::Fn(f) => {
            let ret = match f.ret {
                Type::Fallible(t) => *t,
                t => t,
            };
            f.params.iter().all(|t| extractable(*t)) && (ret == Type::Unit || convertible(ret))
        }
        _ => true,
    }
}

/// Can it come out of one? A struct only as a reference: it stays there.
pub(super) fn extractable(t: Type) -> bool {
    match t {
        Type::Ref(_, t) => matches!(*t, Type::Struct(..)),
        Type::Struct(..) | Type::Ptr(..) | Type::Fallible(_) | Type::Unit | Type::Unknown => false,
        Type::Optional(t) | Type::List(t) | Type::Array(t, _) => !matches!(*t, Type::Ref(..)) && extractable(*t),
        Type::Map(k, v) => *k == Type::String && extractable(*v),
        Type::Fn(f) => {
            let ret = match f.ret {
                Type::Fallible(t) => *t,
                t => t,
            };
            f.params.iter().all(|t| convertible(*t)) && (ret == Type::Unit || (extractable(ret) && ret != Type::Str))
        }
        _ => true,
    }
}

/// Is there an `any` in values of this type? Those of a struct do not count.
fn has_any(t: Type) -> bool {
    match t {
        Type::Any => true,
        Type::Optional(t) | Type::List(t) | Type::Array(t, _) | Type::Map(_, t) | Type::Fallible(t) => has_any(*t),
        Type::Fn(f) => has_any(f.ret) || f.params.iter().any(|t| has_any(*t)),
        _ => false,
    }
}

pub(super) fn optional(t: Type) -> Type {
    if t == Type::Any { t } else { Type::Optional(intern(t)) }
}

pub(super) fn nil(span: Span) -> TExpr {
    TExpr { kind: TKind::Nil, ty: Type::Any, span }
}

pub(super) fn into_any(e: TExpr, span: Span) -> R<TExpr> {
    let e = match e.ty {
        Type::Any => return Ok(e),
        Type::Ref(_, t) => TExpr { span: e.span, kind: TKind::Deref(Box::new(e)), ty: *t },
        _ => e,
    };
    if !convertible(e.ty) {
        return fail(format!("a value of type {} cannot be part of an any", e.ty.name()), span);
    }
    Ok(TExpr { kind: TKind::ToAny(Box::new(e)), ty: Type::Any, span })
}

/// Checked when the program runs. What comes out is a copy with its own owner.
pub(super) fn from_any(e: TExpr, want: Type, span: Span) -> R<TExpr> {
    let made = |ty| TExpr { kind: TKind::FromAny(Box::new(e.clone()), String::new(), want == Type::Str), ty, span };
    match want {
        Type::Str => Ok(made(Type::String)),
        Type::Ref(_, t) if matches!(*t, Type::Struct(..)) => Ok(made(want)),
        Type::Ref(false, t) if extractable(*t) => Ok(TExpr { kind: TKind::TempRef(Box::new(made(*t))), ty: want, span }),
        t if extractable(t) => Ok(made(t)),
        Type::Struct(..) => Err(Diagnostic::new(format!("type mismatch: expected {}, got any", want.name()), span)
            .with_note(format!("the struct stays in the any: take a reference to it, '&{0}' or '&mut {0}'", want.name()))),
        _ => fail(format!("type mismatch: expected {}, got any", want.name()), span),
    }
}

/// A function that takes or gives an `any` where the same one with other types is expected, or the opposite.
pub(super) fn adapted(e: &TExpr, want: Type, span: Span) -> Option<R<TExpr>> {
    let (Type::Fn(a), Type::Fn(b)) = (e.ty, want) else { return None };
    if a.params.len() != b.params.len() || !convertible(e.ty) || !extractable(want) || !(has_any(e.ty) || has_any(want)) {
        return None;
    }
    Some(into_any(e.clone(), span).and_then(|e| from_any(e, want, span)))
}

/// An operation of the runtime, which only looks at its arguments.
pub(super) fn any_call(name: &'static str, args: Vec<TExpr>, ty: Type, span: Span) -> TExpr {
    // a local variable keeps its reference meanwhile
    let seen = |e: TExpr| match e.kind {
        TKind::CloneOpt(inner) if inner.ty == Type::Any && matches!(inner.kind, TKind::Load(Place::Local(_))) => *inner,
        kind => TExpr { kind, ..e },
    };
    TExpr { kind: TKind::AnyCall(name, args.into_iter().map(seen).collect()), ty, span }
}

/// What comes before the first `?.` of `a?.b.c`, seen from the end.
pub(super) fn chained(e: &Expr) -> Option<&Expr> {
    let mut object = match &e.kind {
        ExprKind::Field(o, _) | ExprKind::Index(o, _) | ExprKind::MethodCall(o, ..) | ExprKind::CallValue(o, _) => o,
        _ => return None,
    };
    loop {
        object = match &object.kind {
            ExprKind::Try(before) => return Some(before),
            ExprKind::Field(o, _) | ExprKind::Index(o, _) | ExprKind::MethodCall(o, ..) | ExprKind::CallValue(o, _) => o,
            _ => return None,
        };
    }
}

pub(super) fn number(v: i64, span: Span) -> TExpr {
    TExpr { kind: TKind::Int(v), ty: Type::Int, span }
}
fn text(s: &str, span: Span) -> TExpr {
    TExpr { kind: TKind::Str(s.to_string()), ty: Type::Str, span }
}
fn not(e: TExpr) -> TExpr {
    TExpr { span: e.span, kind: TKind::Not(Box::new(e)), ty: Type::Bool }
}

/// A hidden variable, for a value that is used more than once, and how it is read.
pub(super) fn hidden(fr: &mut Frame, span: Span) -> (usize, TExpr) {
    let local = fr.locals.len();
    fr.locals.push(("$held".into(), Type::Any));
    let load = TExpr { kind: TKind::Load(Place::Local(local)), ty: Type::Any, span };
    (local, TExpr { kind: TKind::CloneOpt(Box::new(load)), ty: Type::Any, span })
}
/// The hidden variable has `v` while `body` uses it.
pub(super) fn hold(local: usize, v: TExpr, body: TExpr) -> TExpr {
    TExpr { ty: body.ty, span: body.span, kind: TKind::Bind(local, Box::new(v), Box::new(body)) }
}

pub(super) fn truthy(e: TExpr) -> TExpr {
    let span = e.span;
    any_call("truthy", vec![e], Type::Bool, span)
}

pub(super) fn field(object: TExpr, name: &str, span: Span) -> TExpr {
    any_call("field", vec![object, text(name, span)], Type::Any, span)
}

/// An operator with an `any` on at least one side.
pub(super) fn binary(op: BinOp, a: TExpr, b: TExpr, span: Span) -> R<TExpr> {
    use BinOp::*;
    if matches!(op, Eq | Ne) {
        let nil = |e: &TExpr| matches!(e.kind, TKind::Nil);
        let same = if nil(&a) || nil(&b) {
            any_call("is_nil", vec![into_any(if nil(&a) { b } else { a }, span)?], Type::Bool, span)
        } else {
            any_call("equal", vec![into_any(a, span)?, into_any(b, span)?], Type::Bool, span)
        };
        return Ok(if op == Eq { same } else { not(same) });
    }
    let (a, b) = (into_any(a, span)?, into_any(b, span)?);
    let order = [Lt, Le, Gt, Ge].iter().position(|o| *o == op);
    Ok(match order {
        Some(n) => any_call("compare", vec![a, b, number(n as i64, span)], Type::Bool, span),
        None => {
            let symbol = if op == Pow { '^' } else { op.symbol().chars().next().expect("an operator") };
            any_call("binary", vec![a, b, number(symbol as i64, span)], Type::Any, span)
        }
    })
}

/// `int(x)` and the others, with an `any`.
pub(super) fn convert(name: &str, target: Option<Type>, a: TExpr, span: Span) -> R<TExpr> {
    let made = |op, ty| any_call(op, vec![a.clone()], ty, span);
    let v = match (name, target) {
        ("len", _) => made("len", Type::Int),
        ("typeof", _) => made("typeof", Type::Str),
        (_, Some(Type::Str | Type::String)) => made("str", Type::String),
        (_, Some(t)) if t.is_int() => made("convert_int", Type::Int),
        (_, Some(t)) if t.is_float() => made("convert_float", Type::Float),
        (_, Some(t)) => return from_any(a, t, span),
        _ => return fail(format!("'{name}' does not take any"), span),
    };
    Ok(match target {
        Some(to) if !to.is_text() && to != v.ty => TExpr { kind: TKind::Convert(Box::new(v)), ty: to, span },
        _ => v,
    })
}

/// The methods that only a map or a list of `any` has: those that change it, and those that give a new value.
const CHANGING: &[&str] = &["set", "clear", "insert", "remove", "shift", "unshift"];
const COPYING: &[&str] = &["entries", "merge", "deepClone", "deep_clone"];

impl Checker<'_> {
    fn list_any(&mut self, fr: &mut Frame, items: &[Expr], span: Span) -> R<TExpr> {
        let items = items.iter().map(|a| self.value_as(fr, a, Type::Any)).collect::<R<Vec<_>>>()?;
        Ok(TExpr { kind: TKind::ListNew(items), ty: Type::List(&Type::Any), span })
    }

    /// `f(args)`, where `f` is an `any`.
    pub(super) fn any_value_call(&mut self, fr: &mut Frame, f: TExpr, args: &[Expr], span: Span) -> R<TExpr> {
        let args = self.list_any(fr, args, span)?;
        Ok(any_call("call", vec![f, args], Type::Any, span))
    }

    pub(super) fn any_method(&mut self, fr: &mut Frame, object: TExpr, name: &str, args: &[Expr], span: Span) -> R<TExpr> {
        let args = self.list_any(fr, args, span)?;
        Ok(any_call("method", vec![object, text(name, span), args], Type::Any, span))
    }

    /// A method that the typed maps and lists do not have: the answer is an `any`, or the variable is.
    pub(super) fn dynamic_method(&mut self, fr: &mut Frame, object: &Expr, obj: &TExpr, name: &str, args: &[Expr], span: Span) -> Option<R<TExpr>> {
        if COPYING.contains(&name) && convertible(obj.ty) && matches!(obj.ty, Type::Map(..)) {
            // a copy: what is moved here would be lost to the program
            let copy = into_any(copy_of(obj.clone()), span);
            return Some(copy.and_then(|v| self.any_method(fr, v, name, args, span)));
        }
        self.loosen_for(fr, object, name);
        None
    }

    pub(super) fn loosen_for(&mut self, fr: &Frame, object: &Expr, method: &str) {
        if CHANGING.contains(&method) {
            self.loosen(fr, object);
        }
    }

    /// Something does not fit in the list or map of a `let` without a type: the variable is an `any`, and
    /// the program is checked again. The error stays if this is not its cause.
    pub(super) fn loosen(&mut self, fr: &Frame, object: &Expr) {
        let mut root = object;
        while let ExprKind::Field(o, _) | ExprKind::Index(o, _) = &root.kind {
            root = o;
        }
        let ExprKind::Var(name) = &root.kind else { return };
        if let Some(Var { ty, decl: Some(decl), .. }) = self.variable(fr, name) {
            if matches!(ty, Type::List(_) | Type::Map(..) | Type::Struct(..)) && convertible(ty) {
                self.promote(decl, Type::Any);
            }
        }
    }

    pub(super) fn loosen_variable(&mut self, fr: &Frame, e: &Expr) {
        if matches!(e.kind, ExprKind::Var(_)) {
            self.loosen(fr, e);
        }
    }

    /// `typeof(v) == "list"`: also the name that the type has in Fogu 0.8 is correct.
    pub(super) fn is_kind(&mut self, fr: &mut Frame, asked: &Expr, v: &Expr, name: &str, op: BinOp, span: Span) -> R<TExpr> {
        self.examine(v);
        let found = self.value(fr, v)?.ty;
        let kind = match found.inner_ref() {
            Type::List(_) | Type::Array(..) => "list",
            Type::Map(..) => "map",
            Type::Struct(..) => "struct",
            Type::Chan(_) => "chan",
            Type::Fn(_) => "fn",
            Type::Bytes => "buffer",
            t if t.is_text() => "str",
            t if t.is_int() => "int",
            t if t.is_float() => "float",
            _ => "",
        };
        if kind == name {
            return Ok(TExpr { kind: TKind::Bool(op == BinOp::Eq), ty: Type::Bool, span });
        }
        let asked = self.value(fr, asked)?;
        self.binary(op, asked, text(name, span), span)
    }

    /// The variable of this declaration is of type `to`, and the program is checked again.
    pub(super) fn promote(&mut self, decl: Span, to: Type) {
        self.promoted.insert(decl, to);
    }

    pub(super) fn promotion(&self, decl: Span) -> Option<Type> {
        self.promoted.of(decl)
    }

    /// `f(&mut m)`, where `f` wants a `map<str, int>`: so is the variable, if it has no type of its own.
    /// But not one that is an `any` because it has a second name or values of several types: the reference
    /// would change a copy, which the other names would not see.
    pub(super) fn promote_to(&mut self, fr: &Frame, e: &Expr, want: Type) -> R<()> {
        let (ExprKind::Ref(_, variable), Type::Ref(_, to @ (Type::List(_) | Type::Map(..)))) = (&e.kind, want) else { return Ok(()) };
        let ExprKind::Var(name) = &variable.kind else { return Ok(()) };
        if let Some(Var { ty: Type::Any, decl: Some(decl), .. }) = self.variable(fr, name) {
            // an `any` that is not a literal of its own (`let b = a`, `let x = s.l`) is shared with what it
            // came from
            if self.promoted.made_any(decl) || !self.fresh.contains(&decl) {
                return fail(
                    format!(
                        "'{name}' is an any (it has a second name, or values of several types), and a '{}' would change a copy of it: give the parameter the type any",
                        want.name()
                    ),
                    e.span,
                );
            }
            self.promote(decl, *to);
        }
        Ok(())
    }

    /// The program asks what `e` is.
    pub(super) fn examine(&mut self, e: &Expr) {
        if let ExprKind::Var(name) = &e.kind {
            self.examined.insert(name.clone());
        }
    }

    /// `value_as` for what goes into a list or map.
    pub(super) fn value_into(&mut self, fr: &mut Frame, object: &Expr, value: &Expr, want: Type) -> R<TExpr> {
        let v = self.value_as(fr, value, want).inspect_err(|_| self.loosen(fr, object))?;
        // an `any` put into a list or map whose type was inferred may hold anything: so may the list, as in
        // 0.8.9, instead of a conversion that fails when the program runs
        if matches!(v.kind, TKind::FromAny(..)) {
            self.loosen(fr, object);
        }
        Ok(v)
    }

    /// The elements of a literal and their type: that of the first one if all are like it, and `any` if
    /// they are not.
    fn elements(&mut self, fr: &mut Frame, items: &[&Expr]) -> R<(Vec<TExpr>, Type)> {
        // these have the type of the others
        let open = |e: &Expr| match &e.kind {
            ExprKind::Nil => true,
            ExprKind::List(v) => v.is_empty(),
            ExprKind::Map(v) => v.is_empty(),
            _ => false,
        };
        let mut values = Vec::new();
        for e in items {
            values.push(if open(e) { None } else { Some(self.value(fr, e)?) });
        }
        let first = values.iter().flatten().next().map_or(Type::Any, |v| if v.ty == Type::Str { Type::String } else { v.ty });
        let nil = items.iter().any(|e| matches!(e.kind, ExprKind::Nil));
        let elem = if nil && !matches!(first, Type::Optional(_)) { optional(first) } else { first };
        if matches!(elem, Type::Ref(..)) {
            return fail("a list or map cannot hold references", items[0].span);
        }
        let mut same = Vec::new();
        for (e, v) in items.iter().zip(&values) {
            match self.element(fr, e, v.as_ref(), elem)? {
                Some(v) => same.push(v),
                None => break,
            }
        }
        if same.len() == items.len() {
            return Ok((same, elem));
        }
        let all = items.iter().zip(values).map(|(e, v)| match v {
            Some(v) => self.inside(fr, e, v),
            None => self.value_as(fr, e, Type::Any),
        });
        Ok((all.collect::<R<_>>()?, Type::Any))
    }

    /// An element as `elem`, or `None` if it is of another type.
    fn element(&mut self, fr: &mut Frame, e: &Expr, v: Option<&TExpr>, elem: Type) -> R<Option<TExpr>> {
        let Some(v) = v else {
            let fits = matches!(
                (&e.kind, elem),
                (_, Type::Any) | (ExprKind::Nil, Type::Optional(_)) | (ExprKind::List(_), Type::List(_) | Type::Bytes) | (ExprKind::Map(_), Type::Map(..))
            );
            return if fits { self.value_as(fr, e, elem).map(Some) } else { Ok(None) };
        };
        if v.ty == elem || elem == Type::Any || v.ty == Type::Unknown || elem == Type::Unknown {
            return coerce(v.clone(), elem, e.span).map(Some);
        }
        if v.ty.is_text() && elem.inner() == Type::String {
            // a view is an error here too: it has to be copied
            return self.value_as(fr, e, elem).map(Some);
        }
        if elem.inner() == v.ty {
            return coerce(v.clone(), elem, e.span).map(Some);
        }
        // a literal adopts the type of the first one: `[u8(1), 2]`, `[[1.5], [u]]`
        let adopts = match (&e.kind, elem.inner()) {
            (ExprKind::List(_), Type::List(_) | Type::Array(..) | Type::Bytes) | (ExprKind::Map(_), Type::Map(..)) => !has_any(v.ty),
            (ExprKind::Int(_), t) => t.is_int(),
            (ExprKind::Float(_), t) => t.is_float(),
            (ExprKind::Str(_), t) => t == Type::Char,
            (ExprKind::Neg(_) | ExprKind::Binary(..), t) => t.is_number() && v.ty.is_number() && t.is_float() == v.ty.is_float(),
            _ => false,
        };
        if !adopts {
            if convertible(v.ty) && convertible(elem) {
                return Ok(None);
            }
            return coerce(v.clone(), elem, e.span).map(Some);
        }
        let depth = self.depth;
        let adopted = self.value_as(fr, e, elem).ok();
        self.depth = depth;
        Ok(adopted)
    }

    pub(super) fn list_literal(&mut self, fr: &mut Frame, items: &[Expr], span: Span) -> R<TExpr> {
        let (items, elem) = self.elements(fr, &items.iter().collect::<Vec<_>>())?;
        let list = TExpr { kind: TKind::ListNew(items), ty: Type::List(intern(elem)), span };
        if elem == Type::Any { into_any(list, span) } else { Ok(list) }
    }

    pub(super) fn map_literal(&mut self, fr: &mut Frame, entries: &[(Expr, Expr)], span: Span) -> R<TExpr> {
        let key = match entries.first() {
            Some((k, _)) => self.value(fr, k)?.ty,
            None => Type::Str,
        };
        if !(key.is_text() || key == Type::Char || key == Type::Bool || key.is_int() || key == Type::Any) {
            return fail(format!("a map key cannot be {}", key.name()), span);
        }
        let (read, held) = if key.is_text() || key == Type::Any { (Type::Str, Type::String) } else { (key, key) };
        let keys = entries.iter().map(|(k, _)| self.value_as(fr, k, read)).collect::<R<Vec<_>>>()?;
        let mut ty = Type::Any;
        if held == Type::String {
            let mut values = Vec::new();
            for (_, v) in entries {
                let v = match self.any_literal(fr, v) {
                    Some(made) => made?,
                    None => self.value(fr, v)?,
                };
                // a reference or a pointer: this one is a map of the language
                if !convertible(v.ty) {
                    ty = Type::Unknown;
                    break;
                }
                values.push(v);
            }
            if ty == Type::Any {
                let mut all = Vec::new();
                for ((key, v), (_, e)) in keys.into_iter().zip(values).zip(entries) {
                    all.push((key, self.inside(fr, e, v)?));
                }
                return into_any(TExpr { kind: TKind::MapNew(all), ty: Type::Map(&Type::String, &Type::Any), span }, span);
            }
        }
        let (values, elem) = self.elements(fr, &entries.iter().map(|(_, v)| v).collect::<Vec<_>>())?;
        let ty = Type::Map(intern(held), intern(elem));
        Ok(TExpr { kind: TKind::MapNew(keys.into_iter().zip(values).collect()), ty, span })
    }

    /// `v`, which is `e`, as part of an `any`. The list of a variable is then in two places: it is an `any` too.
    fn inside(&mut self, fr: &Frame, e: &Expr, v: TExpr) -> R<TExpr> {
        self.share(fr, e, v.ty)?;
        into_any(v, e.span)
    }

    /// The variable `e` is about to have a second name: it is an `any` too, if nothing says its type.
    pub(super) fn share(&mut self, fr: &Frame, e: &Expr, ty: Type) -> R<()> {
        let ExprKind::Var(name) = &e.kind else { return Ok(()) };
        self.loosen(fr, e);
        let given = matches!(ty, Type::Ref(_, t) if t.is_compound());
        if given && self.variable(fr, name).is_some_and(|v| v.inferred) {
            // the function is checked again with this parameter as an `any`
            self.examine(e);
            return fail(format!("'{name}' is only borrowed here, and an any keeps what it has: write the type any for the parameter '{name}' (`{name}: any`) to share it, as Fogu 0.8 does"), e.span);
        }
        Ok(())
    }

    /// The structs that are in an `any` somewhere in the program, and their methods, which any part of it may call.
    pub(super) fn classes(&mut self, main: &[TStmt]) -> HashMap<u32, Class> {
        fn structs(t: Type, all: &[StructInfo], found: &mut Vec<u32>) {
            match t {
                Type::Struct(i, _) if !found.contains(&i) => {
                    found.push(i);
                    all[i as usize].fields.iter().for_each(|f| structs(f.1, all, found));
                }
                Type::Optional(t) | Type::List(t) | Type::Array(t, _) | Type::Map(_, t) | Type::Fallible(t) => structs(*t, all, found),
                Type::Fn(f) => {
                    let ret = if let Type::Fallible(t) = f.ret { *t } else { f.ret };
                    structs(ret, all, found);
                }
                _ => {}
            }
        }
        let mut classes = HashMap::new();
        let mut found = Vec::new();
        let infos = self.structs.clone();
        let see = |body: &[TStmt], found: &mut Vec<u32>| {
            statements(body, &mut |part| {
                if let Part::Expr(TExpr { kind: TKind::ToAny(e), .. }) = part {
                    structs(e.ty, &infos, found);
                }
            });
        };
        see(main, &mut found);
        let mut looked = 0;
        loop {
            while looked < self.functions.len() {
                see(&self.functions[looked].body, &mut found);
                looked += 1;
            }
            let Some(&id) = found.iter().find(|i| !classes.contains_key(*i)) else { return classes };
            let info = &infos[id as usize];
            let mut methods: Vec<_> = info.methods.iter().map(|(name, &(f, mutable))| (name.clone(), f, mutable)).collect();
            methods.sort();
            let mut class = Class { fields: info.fields.iter().map(|f| f.0.clone()).collect(), methods: Vec::new() };
            for (name, f, mutable) in methods {
                let params = self.prog.functions[f].params.clone();
                let types = params.iter().skip(1).map(|p| p.ty.as_ref().map_or(Ok(Type::Any), |t| annotation(t, &self.names)));
                let Ok(mut types) = types.collect::<R<Vec<_>>>() else { continue };
                types.insert(0, Type::Ref(mutable, intern(Type::Struct(id, info.name))));
                let callable = types.iter().skip(1).all(|t| extractable(*t));
                // what only works with other types has an error when it is called
                if let Some((function, _)) = callable.then(|| self.instantiate(f, types, params[0].span).ok()).flatten() {
                    let value = if let Type::Fallible(t) = self.functions[function].ret { *t } else { self.functions[function].ret };
                    if value == Type::Unit || convertible(value) {
                        class.methods.push(Method { name, function, mutable });
                    }
                }
            }
            classes.insert(id, class);
        }
    }

    /// A list or a map where an `any` is expected.
    pub(super) fn any_literal(&mut self, fr: &mut Frame, e: &Expr) -> Option<R<TExpr>> {
        let made = match &e.kind {
            ExprKind::Nil => return Some(Ok(nil(e.span))),
            ExprKind::List(items) => self.list_any(fr, items, e.span),
            ExprKind::Map(entries) => entries
                .iter()
                .map(|(k, v)| Ok((self.value_as(fr, k, Type::Str)?, self.value_as(fr, v, Type::Any)?)))
                .collect::<R<Vec<_>>>()
                .map(|all| TExpr { kind: TKind::MapNew(all), ty: Type::Map(&Type::String, &Type::Any), span: e.span }),
            _ => return None,
        };
        Some(made.and_then(|v| into_any(v, e.span)))
    }

    /// `e`, in which `before` is what comes before a `?.`: `nil` if that is `nil`, as a whole.
    pub(super) fn chain(&mut self, fr: &mut Frame, e: &Expr, before: &Expr) -> R<TExpr> {
        self.examine(before);
        let v = self.expr(fr, before)?;
        if let Type::Optional(_) = v.ty {
            let message = format!(
                "'?.' is for an any; on a {} it is not supported yet: test it with 'if x != nil {{ ... }}', inside which it is a {}",
                v.ty.name(),
                v.ty.inner().name()
            );
            return fail(message, before.span);
        }
        if v.ty != Type::Any {
            fr.tried.push((before.span, v));
            let whole = self.expr(fr, e);
            fr.tried.pop();
            return whole;
        }
        let v = if is_place(&v) { copy_of(v) } else { v };
        let (local, held) = hidden(fr, e.span);
        fr.tried.push((before.span, held.clone()));
        let whole = self.value(fr, e);
        fr.tried.pop();
        let none = any_call("is_nil", vec![held], Type::Bool, e.span);
        let whole = into_any(whole?, e.span)?;
        let chosen = TKind::Ternary(Box::new(none), Box::new(nil(e.span)), Box::new(whole));
        Ok(hold(local, v, TExpr { kind: chosen, ty: Type::Any, span: e.span }))
    }

    /// The arguments, also those that are not in the call: `nil` where it can be, and the default values of a
    /// struct: `fn get(url: str, options: Options)` takes `get(url)`.
    pub(super) fn with_missing(&self, params: &[Param], args: &[Expr], span: Span) -> R<Vec<Expr>> {
        let mut all = args.to_vec();
        for p in params.iter().skip(args.len()) {
            let want = match &p.ty {
                Some(t) => annotation(t, &self.names)?,
                None => Type::Any,
            };
            let kind = match want.inner_ref() {
                Type::Any | Type::Optional(_) => ExprKind::Nil,
                Type::Struct(id, _) if self.structs[id as usize].ctor.is_none() => ExprKind::Map(Vec::new()),
                _ => break,
            };
            all.push(Expr { kind, span });
        }
        Ok(all)
    }

    /// A map where a struct is expected: a literal is checked here, and an `any` when the program runs.
    pub(super) fn options(&mut self, fr: &mut Frame, e: &Expr, want: Type) -> Option<R<TExpr>> {
        let (reference, Type::Struct(id, name)) = (matches!(want, Type::Ref(..)), want.inner_ref()) else { return None };
        if matches!(want, Type::Ref(true, _)) {
            return None;
        }
        let made = match &e.kind {
            ExprKind::Map(entries) => self.struct_literal(fr, id, name, entries, e.span),
            ExprKind::New(..) | ExprKind::Ref(..) | ExprKind::Nil => return None,
            _ => {
                let v = match self.value(fr, e) {
                    Ok(v) if v.ty == Type::Any => v,
                    _ => return None,
                };
                if reference && (self.structs[id as usize].ctor.is_some() || !convertible(want.inner_ref())) {
                    return None;
                }
                if reference {
                    return Some(self.struct_or_map(fr, id, name, v, want, e.span));
                }
                self.struct_from_any(fr, id, name, v, e.span)
            }
        };
        Some(made.map(|v| if reference { TExpr { span: v.span, kind: TKind::TempRef(Box::new(v)), ty: want } } else { v }))
    }

    /// The struct that is in the `any`, or a new one with what its map says.
    fn struct_or_map(&mut self, fr: &mut Frame, id: u32, name: &str, v: TExpr, want: Type, span: Span) -> R<TExpr> {
        let (local, held) = hidden(fr, span);
        let is_struct = any_call("is_struct", vec![held.clone()], Type::Bool, span);
        let made = into_any(self.struct_from_any(fr, id, name, held.clone(), span)?, span)?;
        let either = TExpr { kind: TKind::Ternary(Box::new(is_struct), Box::new(held), Box::new(made)), ty: Type::Any, span };
        from_any(hold(local, v, either), want, span)
    }

    fn no_constructor(&self, id: u32, name: &str, span: Span) -> R<()> {
        if self.structs[id as usize].ctor.is_some() {
            return fail(format!("'{name}' has a constructor: use 'new {name}(...)'"), span);
        }
        Ok(())
    }

    /// `{ timeout: 500 }` as a struct; the other fields have their default values.
    fn struct_literal(&mut self, fr: &mut Frame, id: u32, name: &str, entries: &[(Expr, Expr)], span: Span) -> R<TExpr> {
        self.no_constructor(id, name, span)?;
        let fields = self.structs[id as usize].fields.clone();
        let mut given: Vec<Option<TExpr>> = vec![None; fields.len()];
        for (key, v) in entries {
            let ExprKind::Str(field) = &key.kind else {
                return fail(format!("the names of the fields of '{name}' have to be written"), key.span);
            };
            let Some(k) = fields.iter().position(|f| f.0 == *field) else {
                let names: Vec<_> = fields.iter().map(|f| f.0.as_str()).collect();
                return Err(Diagnostic::new(format!("'{name}' has no field '{field}'"), key.span).with_note(format!("it has: {}", names.join(", "))));
            };
            if given[k].is_some() {
                return fail(format!("'{field}' is repeated"), key.span);
            }
            given[k] = Some(self.value_as(fr, v, fields[k].1)?);
        }
        let mut inits = Vec::new();
        for ((field, ty, default), v) in fields.iter().zip(given) {
            inits.push(match v {
                Some(v) => v,
                None if default.is_none() && !matches!(ty, Type::Optional(_) | Type::Any) => {
                    return fail(format!("'{field}' of '{name}' is missing, and it has no default value"), span);
                }
                None => self.default_value(fr, *ty, default.as_ref(), span)?,
            });
        }
        Ok(TExpr { kind: TKind::New(inits, None), ty: Type::Struct(id, self.structs[id as usize].name), span })
    }

    /// The same, of a map that is only known when the program runs; `nil` is a map without anything.
    fn struct_from_any(&mut self, fr: &mut Frame, id: u32, name: &str, v: TExpr, span: Span) -> R<TExpr> {
        self.no_constructor(id, name, span)?;
        let fields = self.structs[id as usize].fields.clone();
        let names: Vec<_> = fields.iter().map(|f| f.0.as_str()).collect();
        let checked = any_call("options", vec![v, text(name, span), text(&names.join(", "), span)], Type::Any, span);
        let (local, held) = hidden(fr, span);
        let mut inits = Vec::new();
        for (field, ty, default) in &fields {
            if !extractable(*ty) {
                return fail(format!("'{name}' cannot come from a map that is only known when the program runs: '{field}' is {}", ty.name()), span);
            }
            let key = text(field, span);
            // the program ends here if it is not there
            let mut given = from_any(any_call("option", vec![held.clone(), key.clone(), text(name, span)], Type::Any, span), *ty, span)?;
            if let TKind::FromAny(_, asked, _) = &mut given.kind {
                *asked = field.clone();
            }
            if default.is_none() && !matches!(ty, Type::Optional(_) | Type::Any) {
                inits.push(given);
                continue;
            }
            let has = any_call("has", vec![held.clone(), key], Type::Bool, span);
            let other = self.default_value(fr, *ty, default.as_ref(), span)?;
            inits.push(TExpr { kind: TKind::Ternary(Box::new(has), Box::new(given), Box::new(other)), ty: *ty, span });
        }
        let made = TExpr { kind: TKind::New(inits, None), ty: Type::Struct(id, self.structs[id as usize].name), span };
        Ok(hold(local, checked, made))
    }

    /// `a && b` and `a || b` with an `any`: one of the two values, as in Fogu 0.8.
    pub(super) fn any_logic(&mut self, fr: &mut Frame, op: BinOp, a: TExpr, b: TExpr, span: Span) -> R<TExpr> {
        let b = into_any(b, span)?;
        let choose = |c: TExpr, a: TExpr, b: TExpr| {
            let (yes, no) = if op == BinOp::And { (b, a) } else { (a, b) };
            TExpr { kind: TKind::Ternary(Box::new(c), Box::new(yes), Box::new(no)), ty: Type::Any, span }
        };
        if a.ty == Type::Bool {
            let same = TExpr { kind: TKind::Bool(op == BinOp::Or), ty: Type::Bool, span };
            return Ok(choose(a, into_any(same, span)?, b));
        }
        let a = into_any(a, span)?;
        let (local, held) = hidden(fr, span);
        Ok(hold(local, a, choose(truthy(held.clone()), held, b)))
    }

    /// `v.name = x` and `v.name += x`; `v[key] = x` too, with the key instead of the name.
    pub(super) fn set_any(&mut self, fr: &mut Frame, object: TExpr, key: TExpr, op: Option<BinOp>, value: &Expr, span: Span) -> R<TExpr> {
        let (get, set) = if key.ty == Type::Str { ("field", "set_field") } else { ("index", "set_index") };
        let Some(op) = op else {
            let v = self.value_as(fr, value, Type::Any)?;
            return Ok(any_call(set, vec![object, key, v], Type::Unit, span));
        };
        let v = self.value(fr, value)?;
        // the object and the key are evaluated only once; a name is a constant
        let (outer, o) = hidden(fr, span);
        let (inner, k) = if key.ty == Type::Str {
            (None, key.clone())
        } else {
            let (local, k) = hidden(fr, span);
            (Some(local), k)
        };
        let old = any_call(get, vec![o.clone(), k.clone()], Type::Any, span);
        let new = into_any(binary(op, old, v, span)?, span)?;
        let set = any_call(set, vec![o, k, new], Type::Unit, span);
        Ok(hold(outer, object, match inner {
            Some(local) => hold(local, key, set),
            None => set,
        }))
    }
}

/// The declarations whose variables have another type than that of their value, found by the passes so far.
#[derive(Clone, Default)]
pub(super) struct Promoted {
    /// For each declaration, its types in the order they were found.
    types: HashMap<Span, Vec<Type>>,
    len: usize,
}

impl Promoted {
    pub(super) fn insert(&mut self, decl: Span, to: Type) {
        let types = self.types.entry(decl).or_default();
        if !types.contains(&to) {
            types.push(to);
            self.len += 1;
        }
    }

    /// How many (declaration, type) there are: it only grows.
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// Was the variable of this declaration made an `any`?
    pub(super) fn made_any(&self, decl: Span) -> bool {
        self.types.get(&decl).is_some_and(|types| types.contains(&Type::Any))
    }

    pub(super) fn of(&self, decl: Span) -> Option<Type> {
        let types = self.types.get(&decl)?;
        let has = |t| types.contains(&t).then_some(t);
        // `any` goes first: a variable with a second name is shared, also if a `&mut` asked for a type
        let written = types.iter().find(|t| !matches!(t, Type::Any | Type::String)).copied();
        has(Type::Any).or(written).or(has(Type::String))
    }
}
