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
        let (this, id, item) = self.channel_inside(object);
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

/// May a channel have it?
fn is_item(t: Type) -> bool {
    !matches!(t, Type::Ref(..) | Type::Ptr(..) | Type::Error | Type::Optional(_) | Type::Fallible(_) | Type::Task(_) | Type::Unit)
}
