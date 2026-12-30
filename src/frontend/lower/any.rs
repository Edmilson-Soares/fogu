//! `any` in the IR: an integer, whose meaning only the runtime knows (`runtime/any.rs`). For each type that
//! goes in or comes out there is a function, generated when it is needed.

use super::*;

pub(super) const NIL: i64 = 2;
/// The function that shows the runtime each `any` that a function keeps.
const SEE: &str = "$see$fn";
/// Instead of the number of a closure: the object keeps an `any` with the function.
const DYNAMIC: i64 = -1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Conversion {
    To,
    From,
    /// Calls a function with the arguments and the result as `any`.
    Call,
    /// Reads or changes a field of a struct, and calls its methods.
    Access,
    Methods,
    /// Shows each `any` of a struct.
    See,
    /// Receives from a channel in an `any`: a new `any`, or 0 when it is closed.
    Receive,
}

/// Can a value of this type be made from an `any`? A struct only goes by reference, so a list, map or
/// optional of structs cannot.
pub(super) fn comes_out(t: Type) -> bool {
    match t {
        Type::Struct(..) | Type::Ref(..) | Type::Ptr(..) | Type::Unit | Type::Unknown => false,
        // the keys of a map in an `any` are text
        Type::Map(k, _) if *k != Type::String => false,
        Type::List(t) | Type::Array(t, _) | Type::Map(_, t) | Type::Optional(t) => comes_out(*t),
        Type::Union(members) => members.iter().all(|t| comes_out(*t)),
        // a function that comes out of an `any` turns its result into the type, and its arguments into `any`
        Type::Fn(f) => {
            f.params.iter().all(|p| goes_in(*p))
                && match f.ret {
                    Type::Unit => true,
                    Type::Fallible(t) => *t == Type::Unit || comes_out(*t),
                    t => comes_out(t),
                }
        }
        _ => true,
    }
}


/// An argument of a function that goes into an `any` comes out of one: a reference to a struct does too.
fn argument_comes_out(t: Type) -> bool {
    t == Type::Any || matches!(t, Type::Ref(_, s) if matches!(*s, Type::Struct(..))) || comes_out(t)
}

/// Can a value of this type go into an `any`? A function only if its arguments come out of one, since it
/// is called with `any` arguments; what does not is a function that stops the program when it is called.
fn goes_in(t: Type) -> bool {
    match t {
        Type::Map(k, _) if *k != Type::String => false,
        Type::List(t) | Type::Array(t, _) | Type::Map(_, t) | Type::Optional(t) => goes_in(*t),
        Type::Union(members) => members.iter().all(|t| goes_in(*t)),
        Type::Fn(f) => f.params.iter().all(|p| argument_comes_out(*p)) && goes_in(match f.ret { Type::Fallible(t) => *t, t => t }),
        // it would be a copy, and what the function changes would be lost
        Type::Ref(..) | Type::Ptr(..) => false,
        _ => true,
    }
}

/// Which member takes each kind of value, by the names of `typeof`. An `int` may be a `float`, if the union has
/// no whole number.
fn by_kind(members: &[Type]) -> Vec<(&'static [&'static str], Type)> {
    let first = |f: &dyn Fn(Type) -> bool| members.iter().copied().find(|t| f(*t));
    let int = first(&|t| t == Type::Int).or(first(&|t| t.is_int()));
    let float = first(&|t| t == Type::Float).or(first(&|t| t == Type::F32));
    let kinds: [(&'static [&'static str], Option<Type>); 11] = [
        (&["int"], int.or(float)),
        (&["float"], float),
        (&["bool"], first(&|t| t == Type::Bool)),
        (&["str"], first(&|t| t == Type::String).or(first(&|t| t == Type::Char))),
        (&["duration"], first(&|t| t == Type::Duration)),
        (&["buffer"], first(&|t| t == Type::Bytes)),
        (&["error"], first(&|t| t == Type::Error)),
        (&["list"], first(&|t| matches!(t, Type::List(_) | Type::Array(..)))),
        (&["map"], first(&|t| matches!(t, Type::Map(..)))),
        (&["fn"], first(&|t| matches!(t, Type::Fn(_)))),
        (&["chan"], first(&|t| matches!(t, Type::Chan(_)))),
    ];
    kinds.into_iter().filter_map(|(names, t)| Some((names, t?))).collect()
}

impl FnLower<'_> {
    /// The function of this type; `body` writes it the first time.
    fn conversion(&mut self, what: Conversion, t: Type, params: Vec<Ty>, body: impl FnOnce(&mut FnLower) -> Value) -> usize {
        if let Some(&id) = self.m.conversions.get(&(what, t)) {
            return id;
        }
        let id = self.m.funcs.len();
        // registered before its body: a type may refer to itself
        self.m.conversions.insert((what, t), id);
        let name = if what == Conversion::See { "$shown$" } else { "$any$" };
        self.generate_with(&format!("{name}{id}"), params, Ty::I64, |l| {
            let result = body(l);
            l.terminate(Term::Ret(Some(result)));
        });
        id
    }

    fn call_conversion(&mut self, callee: usize, v: Value) -> Value {
        let dst = self.temp();
        let name = self.m.funcs[callee].name.clone();
        self.emit(Inst::Call { dst: Some(dst), callee, name, args: vec![v] });
        Value::Temp(dst)
    }

    /// One value or another, as 64 bits or text.
    fn choose(&mut self, c: Value, ty: Ty, yes: impl FnOnce(&mut Self) -> Value, no: impl FnOnce(&mut Self) -> Value) -> Value {
        let slot = self.slot(ty, "$either");
        let (a, b, end) = (self.new_block(), self.new_block(), self.new_block());
        self.terminate(Term::CondBr { cond: c, then_bb: a, else_bb: b });
        self.cur = a;
        let val = yes(self);
        self.emit(Inst::Store { slot, val });
        self.terminate(Term::Br(end));
        self.cur = b;
        let val = no(self);
        self.emit(Inst::Store { slot, val });
        self.terminate(Term::Br(end));
        self.cur = end;
        self.load(slot)
    }

    fn flag(&mut self, v: Value) -> Value {
        self.cmp(CmpKind::Ne, Ty::I64, v, Value::ConstInt(0, Ty::I64))
    }

    /// A value that the program still has, as an `any`.
    pub(super) fn to_any(&mut self, t: Type, v: Value) -> Value {
        match t {
            Type::Any => self.copy(t, v),
            // the call gave the value, and left the error apart
            Type::Fallible(inner) => {
                let error = self.rt("fogu_err_take", &[], Ty::Str, vec![]);
                let failed = self.present(Type::Error, error.clone());
                self.choose(
                    failed,
                    Ty::I64,
                    |l| {
                        if inner.is_owned() {
                            l.free(*inner, v.clone());
                        }
                        l.wrap(Type::Error, error)
                    },
                    |l| l.wrap(*inner, v.clone()),
                )
            }
            Type::Float | Type::F32 => self.rt("fogu_any_float", &[Ty::F64], Ty::I64, vec![v]),
            Type::Bool => {
                let v = self.rt("__fogu_b2i", &[Ty::Bool], Ty::I64, vec![v]);
                self.rt("fogu_any_bool", &[Ty::I64], Ty::I64, vec![v])
            }
            Type::Char => {
                let s = self.convert(t, Type::String, v);
                self.wrap(Type::String, s)
            }
            Type::Sized(IntKind::U64 | IntKind::Usize) => self.rt("fogu_any_uint", &[Ty::I64], Ty::I64, vec![v]),
            Type::Duration => self.rt("fogu_any_duration", &[Ty::I64], Ty::I64, vec![v]),
            Type::Int | Type::Sized(_) => self.rt("fogu_any_int", &[Ty::I64], Ty::I64, vec![v]),
            Type::Optional(inner) => {
                let some = self.present(t, v.clone());
                let boxed = t.is_boxed_optional();
                self.choose(
                    some,
                    Ty::I64,
                    |l| {
                        let v = if boxed { l.peek(*inner, v) } else { v };
                        l.to_any(*inner, v)
                    },
                    |_| Value::ConstInt(NIL, Ty::I64),
                )
            }
            Type::Union(members) => {
                let callee = self.conversion(Conversion::To, t, vec![Ty::I64], |l| {
                    let slot = l.slot(Ty::I64, "$any");
                    let tag = l.peek_raw(Value::Param(0));
                    l.switch(tag, members, |l, m| {
                        let at = l.field_addr(Value::Param(0), 1);
                        let v = l.peek(m, at);
                        let val = l.to_any(m, v);
                        l.emit(Inst::Store { slot, val });
                    });
                    l.load(slot)
                });
                self.call_conversion(callee, v)
            }
            Type::Str => {
                let s = self.copy(Type::String, v);
                self.wrap(Type::String, s)
            }
            Type::String | Type::Error | Type::Bytes | Type::Fn(_) | Type::Chan(_) | Type::Struct(..) => {
                let own = self.copy(t, v);
                self.wrap(t, own)
            }
            Type::List(_) | Type::Array(..) | Type::Map(..) => {
                let callee = self.conversion(Conversion::To, t, vec![Ty::I64], |l| {
                    let from = Value::Param(0);
                    match t {
                        Type::Map(key, item) => {
                            let new = l.rt("fogu_map_new", &[Ty::I64], Ty::I64, vec![Value::ConstInt(1, Ty::I64)]);
                            l.entries(from, *key, (*item, Type::Any), new.clone(), |l, v| l.to_any(*item, v));
                            l.wrap(Type::Map(&Type::String, &Type::Any), new)
                        }
                        _ => {
                            let item = t.element().expect("a list");
                            let new = l.elements(from, item, Type::Any, |l, v| l.to_any(item, v));
                            l.wrap(Type::List(&Type::Any), new)
                        }
                    }
                });
                self.call_conversion(callee, v)
            }
            t => unreachable!("checked: {} cannot be an any", t.name()),
        }
    }

    /// The same, of a value that nothing else has: text, bytes, and lists and maps of `any` go inside as they are.
    pub(super) fn wrap(&mut self, t: Type, v: Value) -> Value {
        let name = match t {
            Type::Any => return v,
            Type::String => "fogu_any_text",
            Type::Error => "fogu_any_error",
            Type::Bytes => "fogu_any_bytes",
            Type::List(Type::Any) => "fogu_any_list",
            Type::Map(Type::String, Type::Any) => "fogu_any_map",
            Type::Fn(signature) => {
                let call = self.dynamic_entry(t);
                self.closure_drop();
                self.closure_see();
                let [call, end, see] = [call.as_str(), "$drop$fn", SEE].map(|f| self.address(f));
                let arity = Value::ConstInt(signature.params.len() as i64, Ty::I64);
                return self.rt("fogu_any_function", &[Ty::I64; 5], Ty::I64, vec![v, arity, call, end, see]);
            }
            Type::Chan(item) => {
                let (_, end) = self.chan_function(*item);
                let end = self.address(&end);
                let name = self.m.string(&t.name());
                let receive = self.conversion(Conversion::Receive, t, vec![Ty::I64; 3], |l| {
                    let optional = if *item == Type::Any { Type::Any } else { Type::Optional(Box::leak(Box::new(*item))) };
                    let v = l.receive(Value::Param(0), optional);
                    let some = l.present(optional, v.clone());
                    l.choose(
                        some,
                        Ty::I64,
                        |l| {
                            let a = l.to_any(optional, v.clone());
                            l.free(optional, v.clone());
                            a
                        },
                        |_| Value::ConstInt(0, Ty::I64),
                    )
                });
                let receive = self.m.funcs[receive].name.clone();
                let receive = self.address(&receive);
                let params = [Ty::I64, Ty::Str, Ty::I64, Ty::I64];
                return self.rt("fogu_any_channel", &params, Ty::I64, vec![v, name, end, receive]);
            }
            Type::Struct(id, _) => return self.wrap_struct(id, t, v),
            _ => {
                let r = self.to_any(t, v.clone());
                if t.is_owned() {
                    self.free(t, v);
                }
                return r;
            }
        };
        self.rt(name, &[ir_ty(t)], Ty::I64, vec![v])
    }

    /// The `any` as this member of the union `whole`, in its cell.
    fn member_from(&mut self, whole: Type, member: Type, asked: &str, v: Value, slot: SlotId) {
        self.m.asked = asked.to_string();
        self.m.union = Some(whole.name());
        let v = self.from_any(member, v);
        let val = self.make_cell(member, v);
        self.emit(Inst::Store { slot, val });
    }

    fn address(&mut self, function: &str) -> Value {
        self.rt(&format!("__fogu_fnaddr.{function}"), &[], Ty::I64, vec![])
    }

    /// A new list with each element as `body` gives it.
    fn elements(&mut self, from: Value, item: Type, to: Type, body: impl FnOnce(&mut FnLower, Value) -> Value) -> Value {
        let n = self.rt("__fogu_list_len", &[Ty::I64], Ty::I64, vec![from.clone()]);
        let new = self.rt("fogu_list_new", &[Ty::I64], Ty::I64, vec![n]);
        let list = new.clone();
        self.each(from, |l, _, addr| {
            let v = l.peek(item, addr);
            let v = body(l, v);
            let addr = l.rt("__fogu_list_grow", &[Ty::I64], Ty::I64, vec![list]);
            l.poke(to, addr, v);
        });
        new
    }

    /// Puts in the map `new`, whose keys are text, what `from` has, with each value as `body` gives it.
    fn entries(&mut self, from: Value, from_key: Type, (item, to): (Type, Type), new: Value, body: impl FnOnce(&mut FnLower, Value) -> Value) {
        self.count("fogu_map_len", from.clone(), |l, i| {
            let mut key = l.map_key(from.clone(), from_key, i.clone());
            if from_key != Type::String {
                key = l.convert(from_key, Type::String, key);
            }
            let raw = l.raw(Type::String, &key);
            let addr = l.map_value_at(from, i);
            let v = l.peek(item, addr);
            let v = body(l, v);
            let addr = l.rt("fogu_map_put", &[Ty::I64, Ty::I64], Ty::I64, vec![new, raw]);
            l.poke(to, addr, v);
            if from_key != Type::String {
                l.free(Type::String, key);
            }
        });
    }

    /// A value of type `t` with its own owner; the program ends if the `any` has something else.
    pub(super) fn from_any(&mut self, t: Type, v: Value) -> Value {
        let asked = std::mem::take(&mut self.m.asked);
        // the text of a list or map is `str` where it was written so; it is kept as `String`
        let inside = asked.starts_with(" for an element") || asked.starts_with(" for a value");
        let whole = self.m.union.take();
        let name = if let Some(whole) = whole { whole } else if (std::mem::take(&mut self.m.written_str) || inside) && t == Type::String { "str".to_string() } else { t.name() };
        let wanted = self.m.string(&format!("{name}{asked}"));
        let one = [Ty::I64, Ty::Str];
        match t {
            Type::Any => self.copy(t, v),
            Type::Float | Type::F32 => {
                if t == Type::F32 {
                    let f = self.rt("fogu_any_to_float32", &one, Ty::F64, vec![v, wanted]);
                    self.rt("__fogu_fround", &[Ty::F64], Ty::F64, vec![f])
                } else {
                    self.rt("fogu_any_to_float", &one, Ty::F64, vec![v, wanted])
                }
            }
            Type::Bool => {
                let b = self.rt("fogu_any_to_bool", &one, Ty::I64, vec![v, wanted]);
                self.flag(b)
            }
            Type::Duration => self.rt("fogu_any_to_duration", &one, Ty::I64, vec![v, wanted]),
            Type::Char => self.rt("fogu_any_to_char", &one, Ty::I64, vec![v, wanted]),
            Type::Int | Type::Sized(_) => {
                let (lo, hi) = match t {
                    Type::Sized(IntKind::U64 | IntKind::Usize) => (0, i64::MAX),
                    Type::Sized(k) if !k.is_whole() => (k.range().0 as i64, k.range().1 as i64),
                    _ => (i64::MIN, i64::MAX),
                };
                let range = [lo, hi].map(|n| Value::ConstInt(n, Ty::I64));
                let [lo, hi] = range;
                self.rt("fogu_any_to_int", &[Ty::I64, Ty::I64, Ty::I64, Ty::Str], Ty::I64, vec![v, lo, hi, wanted])
            }
            Type::Str | Type::String => self.rt("fogu_any_to_text", &one, Ty::Str, vec![v, wanted]),
            Type::Error => self.rt("fogu_any_to_error", &one, Ty::Str, vec![v, wanted]),
            Type::Bytes => self.rt("fogu_any_to_bytes", &one, Ty::I64, vec![v, wanted]),
            Type::Optional(inner) => {
                let nil = self.rt("fogu_any_is_nil", &[Ty::I64], Ty::I64, vec![v.clone()]);
                let nil = self.flag(nil);
                self.choose(
                    nil,
                    ir_ty(t),
                    |l| l.none(*inner),
                    |l| {
                        l.m.asked = asked;
                        let v = l.from_any(*inner, v);
                        if !t.is_boxed_optional() {
                            return v;
                        }
                        let cell = l.rt("fogu_cell_new", &[], Ty::I64, vec![]);
                        l.poke(*inner, cell.clone(), v);
                        cell
                    },
                )
            }
            // the member of the kind that the value has; if there is none, the first one says what was expected
            Type::Union(members) => {
                let kind = self.rt("fogu_any_typeof", &[Ty::I64], Ty::Str, vec![v.clone()]);
                let slot = self.slot(Ty::I64, "$member");
                let end = self.new_block();
                for (names, member) in by_kind(members) {
                    for name in names {
                        let name = self.m.string(name);
                        let same = self.binary(BinOp::Eq, Type::Str, kind.clone(), name);
                        let (yes, next) = (self.new_block(), self.new_block());
                        self.terminate(Term::CondBr { cond: same, then_bb: yes, else_bb: next });
                        self.cur = yes;
                        self.member_from(t, member, &asked, v.clone(), slot);
                        self.terminate(Term::Br(end));
                        self.cur = next;
                    }
                }
                self.member_from(t, members[0], &asked, v, slot);
                self.terminate(Term::Br(end));
                self.cur = end;
                self.load(slot)
            }
            Type::Fn(signature) => {
                let count = Value::ConstInt(signature.params.len() as i64, Ty::I64);
                let f = self.rt("fogu_any_to_function", &[Ty::I64, Ty::I64, Ty::Str], Ty::I64, vec![v, count, wanted]);
                let object = self.rt("fogu_struct_new", &[Ty::I64], Ty::I64, vec![Value::ConstInt(3, Ty::I64)]);
                for (k, v) in [Value::ConstInt(DYNAMIC, Ty::I64), Value::ConstInt(1, Ty::I64), f].into_iter().enumerate() {
                    let addr = self.field_addr(object.clone(), k);
                    self.poke_raw(addr, v);
                }
                object
            }
            Type::Ref(changes, target) => {
                let name = self.m.string(&target.name());
                let changes = Value::ConstInt(changes.into(), Ty::I64);
                self.rt("fogu_any_borrow", &[Ty::I64, Ty::I64, Ty::Str], Ty::I64, vec![v, changes, name])
            }
            Type::Chan(_) => {
                let channel = self.rt("fogu_any_to_channel", &one, Ty::I64, vec![v, wanted]);
                self.copy(t, channel)
            }
            Type::List(_) | Type::Array(..) | Type::Map(..) => {
                let callee = self.conversion(Conversion::From, t, vec![Ty::I64], |l| {
                    let v = Value::Param(0);
                    let wanted = l.m.string(&texts(t));
                    match t {
                        Type::Map(_, item) => {
                            let from = l.rt("fogu_any_to_map", &one, Ty::I64, vec![v, wanted]);
                            let new = l.rt("fogu_map_new", &[Ty::I64], Ty::I64, vec![Value::ConstInt(1, Ty::I64)]);
                            let of = format!(" for a value of {}", texts(t));
                            l.entries(from, Type::String, (Type::Any, *item), new.clone(), |l, v| {
                                l.m.asked = of.clone();
                                l.from_any(*item, v)
                            });
                            new
                        }
                        Type::Array(item, n) => {
                            let n = Value::ConstInt(n as i64, Ty::I64);
                            let from = l.rt("fogu_any_to_array", &[Ty::I64, Ty::I64, Ty::Str], Ty::I64, vec![v, n, wanted]);
                            let of = format!(" for an element of {}", texts(t));
                            l.elements(from, Type::Any, *item, |l, v| {
                                l.m.asked = of.clone();
                                l.from_any(*item, v)
                            })
                        }
                        _ => {
                            let item = t.element().expect("a list");
                            let from = l.rt("fogu_any_to_list", &one, Ty::I64, vec![v, wanted]);
                            let of = format!(" for an element of {}", texts(t));
                            l.elements(from, Type::Any, item, |l, v| {
                                l.m.asked = of.clone();
                                l.from_any(item, v)
                            })
                        }
                    }
                });
                self.call_conversion(callee, v)
            }
            t => unreachable!("checked: {} does not come out of an any", t.name()),
        }
    }

    /// `fogu_any_...`, which only looks at its arguments.
    pub(super) fn any_call(&mut self, name: &str, args: &[TExpr], ret: Type) -> Value {
        let mark = self.held.len();
        let values: Vec<Value> = args.iter().map(|a| self.operand(a)).collect();
        self.held.truncate(mark);
        let params: Vec<Ty> = args.iter().map(|a| ir_ty(a.ty)).collect();
        let out = if ret == Type::Bool { Ty::I64 } else { ir_ty(ret) };
        let r = self.rt(&format!("fogu_any_{name}"), &params, out, values.clone());
        for (a, v) in args.iter().zip(values) {
            self.release(a, v);
        }
        if ret == Type::Bool { self.flag(r) } else { r }
    }

    // ---- functions ----

    /// The function that the runtime calls for a value of type `ty`: it has the object and the address of
    /// the arguments, which it takes.
    fn dynamic_entry(&mut self, ty: Type) -> String {
        let Type::Fn(signature) = ty else { unreachable!("a function") };
        let (callee, call) = self.closure_call(ty);
        let id = self.conversion(Conversion::Call, ty, vec![Ty::I64, Ty::I64], |l| {
            l.call_with(callee, call, Value::Param(0), Value::Param(1), &signature.params, signature.ret)
        });
        self.m.funcs[id].name.clone()
    }

    /// Calls `callee` with `first` and the arguments that are at `given`; its result is an `any`.
    fn call_with(&mut self, callee: usize, name: String, first: Value, given: Value, params: &[Type], ret: Type) -> Value {
        if let Some(p) = params.iter().find(|p| !argument_comes_out(**p)) {
            // a function that takes a struct, not a reference to one: an `any` has no struct to give it
            let message = format!("this function takes {}, which does not come out of an any: call it where its type is known", p.name());
            let message = self.m.string(&message);
            self.rt("fogu_die_error", &[Ty::Str], Ty::Unit, vec![message]);
            return Value::ConstInt(NIL, Ty::I64);
        }
        let mut args = vec![first];
        let (mut texts, mut references) = (Vec::new(), Vec::new());
        for (k, &p) in params.iter().enumerate() {
            let addr = self.field_addr(given.clone(), k);
            let given = self.peek(Type::Any, addr);
            if p == Type::Any {
                args.push(given);
                continue;
            }
            let v = self.from_any(p, given.clone());
            self.free(Type::Any, given);
            match p {
                Type::Str => texts.push(v.clone()),
                Type::Ref(..) => references.push(v.clone()),
                _ => {}
            }
            args.push(v);
        }
        let dst = (ir_ty(ret) != Ty::Unit).then(|| self.temp());
        self.emit(Inst::Call { dst, callee, name, args });
        let (value, fallible) = match ret {
            Type::Fallible(t) => (*t, true),
            t => (t, false),
        };
        let nil = Value::ConstInt(NIL, Ty::I64);
        let result = dst.map_or(nil, |v| self.wrap(value, Value::Temp(v)));
        texts.into_iter().for_each(|s| self.free(Type::String, s));
        for v in references {
            self.rt("fogu_any_returned", &[Ty::I64], Ty::Unit, vec![v]);
        }
        if !fallible {
            return result;
        }
        let error = self.rt("fogu_err_take", &[], Ty::Str, vec![]);
        let error = self.wrap(Type::Error, error);
        let pair = self.rt("fogu_any_pair", &[Ty::I64, Ty::I64], Ty::I64, vec![result.clone(), error.clone()]);
        self.free(Type::Any, result);
        self.free(Type::Any, error);
        pair
    }

    // ---- structs ----

    fn wrap_struct(&mut self, id: u32, t: Type, v: Value) -> Value {
        let class = self.m.classes[&id].clone();
        let types = self.m.fields[id as usize].clone();
        let access = self.conversion(Conversion::Access, t, vec![Ty::I64; 3], |l| {
            for (k, &field) in types.iter().enumerate() {
                let next = l.when(Value::Param(1), k as i64);
                let addr = l.field_addr(Value::Param(0), k);
                let old = l.peek(field, addr.clone());
                let read = l.cmp(CmpKind::Eq, Ty::I64, Value::Param(2), Value::ConstInt(0, Ty::I64));
                let (reads, writes) = (l.new_block(), l.new_block());
                l.terminate(Term::CondBr { cond: read, then_bb: reads, else_bb: writes });
                l.cur = reads;
                let mut v = l.to_any(field, old.clone());
                if field.is_compound() {
                    v = l.rt("fogu_any_copy", &[Ty::I64], Ty::I64, vec![v]);
                }
                l.terminate(Term::Ret(Some(v)));
                l.cur = writes;
                if !comes_out(field) {
                    let message = if matches!(field, Type::Fn(_)) || matches!(field, Type::Map(k, _) if *k != Type::String) {
                        l.m.string(&format!("a field that is {} only changes where its type is known", field.name()))
                    } else {
                        l.m.string("the field of a struct that has a struct only changes in a method")
                    };
                    l.rt("fogu_die_error", &[Ty::Str], Ty::Unit, vec![message]);
                } else {
                    let v = l.from_any(field, Value::Param(2));
                    l.free(Type::Any, Value::Param(2));
                    if field.is_owned() {
                        l.free(field, old);
                    }
                    l.poke(field, addr, v);
                }
                l.terminate(Term::Ret(Some(Value::ConstInt(NIL, Ty::I64))));
                l.cur = next;
            }
            Value::ConstInt(NIL, Ty::I64)
        });
        let methods = class.methods.clone();
        let call = self.conversion(Conversion::Methods, t, vec![Ty::I64; 3], |l| {
            for (k, m) in methods.iter().enumerate() {
                let next = l.when(Value::Param(1), k as i64);
                let (params, ret) = (l.signatures[m.function].clone(), l.returns[m.function]);
                let name = l.names[m.function].clone();
                let result = l.call_with(m.function, name, Value::Param(0), Value::Param(2), &params[1..], ret);
                l.terminate(Term::Ret(Some(result)));
                l.cur = next;
            }
            Value::ConstInt(NIL, Ty::I64)
        });
        let see = self.struct_see(id, t);
        let [access, call, see] = [access, call, see].map(|f| self.m.funcs[f].name.clone());
        let methods: Vec<String> = class
            .methods
            .iter()
            .map(|m| format!("{}:{}:{}", m.name, self.signatures[m.function].len() - 1, if m.mutable { "m" } else { "" }))
            .collect();
        let [name, fields, methods] = [t.name(), class.fields.join(","), methods.join(",")].map(|s| self.m.string(&s));
        let [access, call, end, see] = [access, call, format!("$drop${id}"), see].map(|f| self.address(&f));
        let params = [Ty::I64, Ty::Str, Ty::Str, Ty::Str, Ty::I64, Ty::I64, Ty::I64, Ty::I64];
        self.rt("fogu_any_struct", &params, Ty::I64, vec![v, name, fields, methods, access, call, end, see])
    }

    /// In the function that calls the values of a type: the one that came out of an `any`.
    pub(super) fn call_dynamic(&mut self, signature: &FnType, number: Value) {
        let next = self.when(number, DYNAMIC);
        let at = self.field_addr(Value::Param(0), 2);
        let f = self.peek(Type::Any, at);
        let n = Value::ConstInt(signature.params.len() as i64, Ty::I64);
        let args = self.rt("fogu_list_new", &[Ty::I64], Ty::I64, vec![n]);
        for (k, &p) in signature.params.iter().enumerate() {
            let v = self.wrap(p, Value::Param(k + 1));
            let addr = self.rt("__fogu_list_grow", &[Ty::I64], Ty::I64, vec![args.clone()]);
            self.poke(Type::Any, addr, v);
        }
        let given = self.rt("fogu_any_call", &[Ty::I64, Ty::I64], Ty::I64, vec![f, args.clone()]);
        self.free(Type::List(&Type::Any), args);
        let ret = match signature.ret {
            Type::Fallible(t) => {
                let value = self.rt("fogu_any_split", &[Ty::I64], Ty::I64, vec![given.clone()]);
                self.free(Type::Any, given.clone());
                let error = self.rt("fogu_err_take", &[], Ty::Str, vec![]);
                let failed = self.present(Type::Error, error.clone());
                let (bad, good) = (self.new_block(), self.new_block());
                self.terminate(Term::CondBr { cond: failed, then_bb: bad, else_bb: good });
                self.cur = bad;
                self.free(Type::Any, value.clone());
                let zero = (*t != Type::Unit).then(|| self.zero(*t));
                self.rt("fogu_err_set", &[Ty::Str], Ty::Unit, vec![error]);
                self.terminate(Term::Ret(zero));
                self.cur = good;
                self.dynamic_result(*t, value)
            }
            t => self.dynamic_result(t, given),
        };
        self.terminate(Term::Ret(ret));
        self.cur = next;
    }

    fn dynamic_result(&mut self, t: Type, v: Value) -> Option<Value> {
        if t != Type::Unit && !comes_out(t) {
            let message = format!("this function gives {}, which does not come out of an any", t.name());
            let message = self.m.string(&message);
            self.rt("fogu_die_error", &[Ty::Str], Ty::Unit, vec![message]);
            self.free(Type::Any, v);
            return Some(self.zero(t));
        }
        let r = (t != Type::Unit).then(|| self.from_any(t, v.clone()));
        self.free(Type::Any, v);
        r
    }

    /// For the runtime to find values that are inside themselves: what the object of a closure keeps. The
    /// closures that it keeps are only named (`fogu_any_seen_closure`), so a long chain is not followed by
    /// recursion, and the runtime counts their references apart.
    fn closure_see(&mut self) {
        if self.m.funcs.iter().any(|f| f.name == SEE) {
            return;
        }
        self.generate(SEE, |l| {
            l.if_some(|l| {
                let at = l.field_addr(Value::Param(0), 0);
                let number = l.peek_raw(at);
                let keepers: Vec<_> = l.m.closures.clone().into_iter().filter(|c| c.kept.iter().any(|t| l.holds_any(*t))).collect();
                for c in keepers {
                    let next = l.when(number.clone(), c.function as i64);
                    for (k, &kept) in c.kept.iter().enumerate() {
                        let at = l.field_addr(Value::Param(0), 2 + k);
                        l.show_inside(kept, at);
                    }
                    l.terminate(Term::Br(next));
                    l.cur = next;
                }
                let next = l.when(number, DYNAMIC);
                l.show(2);
                l.terminate(Term::Br(next));
                l.cur = next;
            });
        });
    }

    /// In `$drop$fn`, of an object that still has references.
    pub(super) fn closure_lost(&mut self) {
        self.closure_see();
        let see = self.address(SEE);
        self.rt("fogu_any_lost", &[Ty::I64, Ty::I64], Ty::Unit, vec![Value::Param(0), see]);
    }

    fn show(&mut self, field: usize) {
        let at = self.field_addr(Value::Param(0), field);
        self.rt("fogu_any_seen", &[Ty::I64], Ty::Unit, vec![at]);
    }

    /// The function that shows each `any` of a struct, also those in its lists, maps, optionals, structs
    /// and functions: freezing a `const` and the collector of cycles go through them.
    fn struct_see(&mut self, id: u32, t: Type) -> usize {
        let types = self.m.fields[id as usize].clone();
        self.conversion(Conversion::See, t, vec![Ty::I64], |l| {
            for (k, &field) in types.iter().enumerate() {
                let at = l.field_addr(Value::Param(0), k);
                l.show_inside(field, at);
            }
            Value::ConstInt(NIL, Ty::I64)
        })
    }

    /// May a value of this type have an `any` inside? A function only if a closure of its type keeps one,
    /// or if functions come out of an `any`.
    pub(super) fn holds_any(&self, t: Type) -> bool {
        self.m.free.kept(t)
    }

    /// Shows the runtime each `any` in the value of type `t` that is at `at`.
    fn show_inside(&mut self, t: Type, at: Value) {
        if !self.holds_any(t) {
            return;
        }
        let nonzero = |l: &mut Self, v: Value, body: &mut dyn FnMut(&mut Self, Value)| {
            let some = l.cmp(CmpKind::Ne, Ty::I64, v.clone(), Value::ConstInt(0, Ty::I64));
            let (yes, end) = (l.new_block(), l.new_block());
            l.terminate(Term::CondBr { cond: some, then_bb: yes, else_bb: end });
            l.cur = yes;
            body(l, v);
            l.terminate(Term::Br(end));
            l.cur = end;
        };
        match t {
            Type::Any => {
                self.rt("fogu_any_seen", &[Ty::I64], Ty::Unit, vec![at]);
            }
            Type::Optional(inner) if t.is_boxed_optional() => {
                let cell = self.peek_raw(at);
                nonzero(self, cell, &mut |l, cell| l.show_inside(*inner, cell));
            }
            Type::Optional(inner) => self.show_inside(*inner, at),
            Type::Union(members) => {
                let cell = self.peek_raw(at);
                nonzero(self, cell, &mut |l, cell| {
                    let tag = l.peek_raw(cell.clone());
                    l.switch(tag, members, |l, m| {
                        let at = l.field_addr(cell.clone(), 1);
                        l.show_inside(m, at);
                    })
                });
            }
            Type::List(item) | Type::Array(item, _) => {
                let list = self.peek_raw(at);
                nonzero(self, list, &mut |l, list| l.each(list, |l, _, addr| l.show_inside(*item, addr)));
            }
            Type::Map(_, item) => {
                let map = self.peek_raw(at);
                nonzero(self, map, &mut |l, map| {
                    l.count("fogu_map_len", map.clone(), |l, i| {
                        let addr = l.map_value_at(map, i);
                        l.show_inside(*item, addr);
                    })
                });
            }
            Type::Struct(id, _) => {
                let handle = self.peek_raw(at);
                nonzero(self, handle, &mut |l, handle| {
                    let see = l.struct_see(id, t);
                    l.call_conversion(see, handle);
                });
            }
            Type::Fn(_) => {
                self.closure_see();
                let object = self.peek_raw(at);
                let see = self.address(SEE);
                self.rt("fogu_any_seen_closure", &[Ty::I64, Ty::I64], Ty::Unit, vec![object, see]);
            }
            _ => {}
        }
    }

    /// The end of `main`, before the report of what is still alive.
    pub(super) fn end_of_any(&mut self) {
        if self.m.cycles {
            self.rt("fogu_any_end", &[], Ty::Unit, vec![]);
        }
    }

    /// In the function that frees a function: the `any` that it keeps.
    pub(super) fn drop_dynamic(&mut self, number: Value) {
        let next = self.when(number, DYNAMIC);
        let at = self.field_addr(Value::Param(0), 2);
        let f = self.peek(Type::Any, at);
        self.free(Type::Any, f);
        self.terminate(Term::Br(next));
        self.cur = next;
    }
}
