//! Typed AST -> Fogu IR.
//!
//! The IR gains no new instructions. Checked arithmetic, `float`s and
//! globals are calls to `__fogu_*` functions, which the backend generates inline; since they
//! are calls, the Fogu IR passes never remove or fold them.

mod any;

use super::ast::BinOp;
use super::check::*;

use crate::diag::Span;
use crate::ir::*;
use crate::types::Ty;
use std::collections::{HashMap, HashSet};

/// Can computing `e` run code that changes or frees a value made before? What is not listed here can.
fn disturbs(e: &TExpr) -> bool {
    use TKind::*;
    let quiet = |k: &TKind| {
        matches!(
            k,
            Int(_) | Float(_) | Bool(_) | Str(_) | Nil | Load(_) | Move(_) | Neg(_) | Not(_) | Binary(..) | Ternary(..)
                | Convert(_) | Len(_) | Deref(_) | Field(..) | Index(..) | KeyAt(..) | MapGet(..) | Contains(..) | ListNew(_)
                | MapNew(_) | Keys(_) | Values(_) | Copy(_) | CloneOpt(_) | Some(_) | Unwrap(_) | Coalesce(..) | IsSome(_)
                | ErrorCode(_) | ErrorMessage(_) | Wrap(_) | IsCase(..) | CaseEq(..) | TypeName(_) | ToAny(_)
        )
    };
    super::own::contains(e, &|k| !quiet(k))
}

/// A key read from a variable is only borrowed, and a function called by the value could free it.
fn copies_key(k: &TExpr, value: &TExpr) -> bool {
    k.ty.is_text() && is_place(k) && disturbs(value)
}

/// Type code in the names of the memory and FFI helpers.
fn code(t: Type) -> &'static str {
    match t {
        Type::Int | Type::Duration => "i64",
        Type::Sized(k) => k.name(),
        Type::Float => "f64",
        Type::F32 => "f32",
        Type::Char => "u32",
        Type::Bool => "b",
        Type::Str | Type::String | Type::Error => "s",
        Type::Fallible(t) => code(*t),
        Type::Chan(_) | Type::Task(_) | Type::Fn(_) | Type::Any => "i64",
        Type::Optional(inner) if inner.is_owned() => code(*inner),
        Type::Optional(_) => "i64",
        Type::Ref(..) | Type::Ptr(..) => "p",
        Type::Struct(..) | Type::List(_) | Type::Array(..) | Type::Map(..) | Type::Bytes | Type::Union(_) => "i64",
        Type::Unit | Type::Named(..) | Type::Unknown => "v",
    }
}

/// What the memory of a value of this type has, for LLVM (`tag` in `src/codegen/helpers.rs`): a write to one of these is
/// never a write to another. `contents` may be any of them.
fn kept_as(t: Type) -> &'static str {
    match (t, code(t)) {
        (Type::Fallible(t), _) => kept_as(*t),
        // a `nil` whose type was not needed, too
        (Type::Ptr(..) | Type::Ref(..) | Type::Optional(Type::Unknown), _) | (_, "v") => "contents",
        (_, "f64" | "f32") => "float",
        (_, "s") => "text",
        (Type::Int | Type::Duration | Type::Sized(_) | Type::Char | Type::Bool, _) => "number",
        _ => "handle",
    }
}

/// The bytes that are there for sure at the address that a value of this type is, for LLVM: 0 if it is not one, or may
/// be nil.
fn live_bytes(t: Type, structs: &[Vec<Type>]) -> u32 {
    match t {
        // length, capacity, items
        Type::List(_) | Type::Array(..) | Type::Bytes => 24,
        Type::Struct(id, _) => structs[id as usize].len() as u32 * 8,
        // where the handle is
        Type::Ref(_, Type::List(_) | Type::Array(..) | Type::Bytes | Type::Struct(..)) => 8,
        _ => 0,
    }
}

/// In C, for `__fogu_offset`.
fn size_of(t: Type) -> &'static str {
    match code(t) {
        "b" | "i8" | "u8" => "1",
        "i16" | "u16" => "2",
        "i32" | "u32" | "f32" => "4",
        "p" | "s" | "usize" | "isize" => "p",
        _ => "8",
    }
}

fn target(t: Type) -> Type {
    match t {
        Type::Ref(_, to) | Type::Ptr(_, to) => *to,
        t => unreachable!("checked: {} is not a pointer", t.name()),
    }
}

fn ir_ty(t: Type) -> Ty {
    match t {
        // all integers and `char` take 64 bits in the IR; the range is checked
        // addresses travel as integers
        Type::Int | Type::Sized(_) | Type::Char | Type::Duration | Type::Ref(..) | Type::Ptr(..) | Type::Struct(..) | Type::List(_) | Type::Array(..) | Type::Map(..) | Type::Bytes | Type::Chan(_) | Type::Task(_) | Type::Union(_) | Type::Fn(_) | Type::Any => Ty::I64,
        Type::Float | Type::F32 => Ty::F64,
        Type::Bool => Ty::Bool,
        Type::Str | Type::String | Type::Error => Ty::Str,
        Type::Fallible(t) => ir_ty(*t),
        // a `T?` of an owned value is the value itself (0 is `nil`); the others, a cell
        Type::Optional(inner) if inner.is_owned() => ir_ty(*inner),
        Type::Optional(_) => Ty::I64,
        Type::Unit | Type::Named(..) | Type::Unknown => Ty::Unit,
    }
}

struct Module_ {
    funcs: Vec<Func>,
    externs: HashMap<String, usize>,
    strings: Vec<String>,
    string_ids: HashMap<String, usize>,
    globals: Vec<Ty>,
    /// What `known` found.
    known: HashMap<usize, TExpr>,
    owned_globals: HashSet<usize>,
    /// Functions generated per list type: free and print.
    list_drops: HashMap<Type, usize>,
    list_prints: HashMap<Type, usize>,
    map_drops: HashMap<Type, usize>,
    /// The functions that copy structs, lists and maps, and the fields of each struct.
    copies: HashMap<Type, usize>,
    fields: Vec<Vec<Type>>,
    /// What each type has for `any`.
    conversions: HashMap<(any::Conversion, Type), usize>,
    classes: HashMap<u32, Class>,
    /// For the next error of a value that comes out of an `any`: " for 'timeout'".
    asked: String,
    /// The union that the next value out of an `any` is for: errors say it, and not the member.
    union: Option<String>,
    /// For the same error: the program wrote `str`, which is a `String` once it comes out.
    written_str: bool,
    /// The types asked about in `recursive`.
    recursive: HashMap<Type, bool>,
    free: super::cores::Free,
    /// May the program make a cycle of `any` values? If not, it has no collector.
    cycles: bool,
    map_prints: HashMap<Type, usize>,
    chan_drops: HashMap<Type, usize>,
    /// The functions that are values, and for each type the function that calls them.
    closures: Vec<Closure>,
    calls: HashMap<Type, usize>,
    closure_drop: Option<usize>,
    closure_copy: Option<usize>,
    /// Task entry function, per launched function.
    tasks: HashMap<(usize, bool), String>,
    /// The functions that free a result that nobody received, by its type.
    results: HashMap<Type, String>,
    /// The tags of the members of unions that have no fixed one, and the functions of each union type.
    tags: HashMap<Type, i64>,
    unions: HashMap<(UnionFn, Type), usize>,
}

/// What the compiler writes for each union type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum UnionFn {
    Drop,
    Print,
    Text,
    Equal,
}

/// The tag of a member of a union: the same in every union, so a smaller union is the same value in a larger
/// one. The runtime knows text and bytes by theirs.
fn fixed_tag(t: Type) -> Option<i64> {
    use IntKind::*;
    Some(match t {
        Type::Int => 1,
        Type::Sized(k) => match k {
            I8 => 2,
            I16 => 3,
            I32 => 4,
            U8 => 5,
            U16 => 6,
            U32 => 7,
            U64 => 8,
            Usize => 9,
            Isize => 10,
        },
        Type::Float => 11,
        Type::F32 => 12,
        Type::Char => 13,
        Type::Bool => 14,
        Type::String => 15,
        Type::Bytes => 16,
        Type::Duration => 17,
        _ => return None,
    })
}

impl Module_ {
    fn tag(&mut self, t: Type) -> i64 {
        if let Some(n) = fixed_tag(t) {
            return n;
        }
        let next = 64 + self.tags.len() as i64;
        *self.tags.entry(t).or_insert(next)
    }

    fn external(&mut self, name: &str, params: &[Ty], ret: Ty) -> usize {
        if let Some(&i) = self.externs.get(name) {
            return i;
        }
        self.funcs.push(Func {
            name: name.to_string(),
            external: true,
            fallible: false,
                live: Vec::new(),
            params: params.to_vec(),
            ret,
            slots: Vec::new(),
            slot_names: Vec::new(),
            ntemps: 0,
            blocks: Vec::new(),
        });
        self.externs.insert(name.to_string(), self.funcs.len() - 1);
        self.funcs.len() - 1
    }

    /// The types of the values that one of type `t` may own.
    fn parts(&self, t: Type) -> Vec<Type> {
        match t {
            Type::Optional(t) | Type::List(t) | Type::Array(t, _) | Type::Map(_, t) | Type::Chan(t) => vec![*t],
            Type::Union(members) => members.to_vec(),
            Type::Struct(i, _) => self.fields[i as usize].clone(),
            Type::Fn(_) => self.closures.iter().flat_map(|c| c.kept.clone()).collect(),
            _ => Vec::new(),
        }
    }

    /// May a value of this type have another of the same type inside, to any depth?
    fn recursive(&mut self, t: Type) -> bool {
        if let Some(&known) = self.recursive.get(&t) {
            return known;
        }
        // one function frees all the functions that are values
        let same = |part: Type| part == t || matches!((part, t), (Type::Fn(_), Type::Fn(_)));
        let mut seen = HashSet::new();
        let mut next = self.parts(t);
        let mut found = false;
        while let Some(part) = next.pop().filter(|_| !found) {
            found = same(part);
            if seen.insert(part) {
                next.extend(self.parts(part));
            }
        }
        self.recursive.insert(t, found);
        found
    }

    fn string(&mut self, s: &str) -> Value {
        if let Some(&i) = self.string_ids.get(s) {
            return Value::Str(i);
        }
        self.strings.push(s.to_string());
        self.string_ids.insert(s.to_string(), self.strings.len() - 1);
        Value::Str(self.strings.len() - 1)
    }
}

/// The `const` numbers, `bool` and texts of the top level whose value is written there: each use is the value.
fn known(p: &TProgram) -> HashMap<usize, TExpr> {
    fn value(e: &TExpr, known: &HashMap<usize, TExpr>) -> Option<TKind> {
        Some(match &e.kind {
            k @ (TKind::Int(_) | TKind::Float(_) | TKind::Bool(_) | TKind::Str(_)) => k.clone(),
            TKind::Load(Place::Global(g)) => known.get(g)?.kind.clone(),
            TKind::Neg(a) => match value(a, known)? {
                TKind::Int(n) => TKind::Int(n.checked_neg()?),
                TKind::Float(n) => TKind::Float(-n),
                _ => return None,
            },
            // what does not fit is left for the program to say
            TKind::Binary(op, a, b) if e.ty == Type::Int => match (value(a, known)?, value(b, known)?) {
                (TKind::Int(a), TKind::Int(b)) => TKind::Int(match op {
                    BinOp::Add => a.checked_add(b)?,
                    BinOp::Sub => a.checked_sub(b)?,
                    BinOp::Mul => a.checked_mul(b)?,
                    _ => return None,
                }),
                _ => return None,
            },
            _ => return None,
        })
    }
    let mut known = HashMap::new();
    for s in &p.main.body {
        if let TStmt::Store(Place::Global(g), e) = s {
            let ty = p.globals[*g];
            if p.fixed.contains(g) && ty == e.ty && matches!(ty, Type::Int | Type::Float | Type::Bool | Type::Str) {
                if let Some(kind) = value(e, &known) {
                    known.insert(*g, TExpr { kind, ty, span: e.span });
                }
            }
        }
    }
    known
}

/// `place` gives the file and the line of a part of the program, for the messages of its tasks.
pub fn lower(p: &TProgram, place: &dyn Fn(Span) -> String) -> Module {
    let free = super::cores::free(p);
    let mut m = Module_ {
        funcs: Vec::new(),
        externs: HashMap::new(),
        strings: Vec::new(),
        string_ids: HashMap::new(),
        globals: p.globals.iter().map(|t| ir_ty(*t)).collect(),
        known: known(p),
        owned_globals: (0..p.globals.len()).filter(|&g| p.globals[g].is_owned()).collect(),
        list_drops: HashMap::new(),
        list_prints: HashMap::new(),
        map_drops: HashMap::new(),
        copies: HashMap::new(),
        fields: p.structs.clone(),
        conversions: HashMap::new(),
        classes: p.classes.clone(),
        asked: String::new(),
        union: None,
        written_str: false,
        recursive: HashMap::new(),
        cycles: super::cores::cycles(p, &free).is_some(),
        free,
        map_prints: HashMap::new(),
        chan_drops: HashMap::new(),
        closures: p.closures.clone(),
        calls: HashMap::new(),
        closure_drop: None,
        closure_copy: None,
        tasks: HashMap::new(),
        results: HashMap::new(),
        tags: HashMap::new(),
        unions: HashMap::new(),
    };
    let signatures: Vec<Vec<Type>> = p.functions.iter().map(|f| f.params.clone()).collect();
    let returns: Vec<Type> = p.functions.iter().map(|f| f.ret).collect();
    // the user's functions take the first indices; `main` is the next one
    let all: Vec<&TFunction> = p.functions.iter().chain(std::iter::once(&p.main)).collect();
    let names: Vec<String> = all
        .iter()
        .enumerate()
        .map(|(i, f)| if i == p.functions.len() { "main".into() } else { format!("{}${i}", f.name) })
        .collect();
    for (f, name) in all.iter().zip(&names) {
        m.funcs.push(Func {
            name: name.clone(),
            external: false,
            fallible: matches!(f.ret, Type::Fallible(_)),
            live: f.params.iter().chain(std::iter::once(&f.ret)).map(|t| live_bytes(*t, &p.structs)).collect(),
            params: f.params.iter().map(|t| ir_ty(*t)).collect(),
            ret: if name == "main" { Ty::I32 } else { ir_ty(f.ret) },
            slots: (0..f.locals.len())
                .map(|s| if f.boxed.contains(&s) { Ty::I64 } else { ir_ty(f.locals[s].1) })
                .collect(),
            slot_names: f.locals.iter().map(|l| l.0.clone()).collect(),
            ntemps: 0,
            blocks: vec![Block::default()],
        });
    }
    let drops: Vec<usize> = (0..p.structs.len())
        .map(|i| {
            m.funcs.push(Func {
                name: format!("$drop${i}"),
                external: false,
                fallible: false,
                live: Vec::new(),
                params: vec![Ty::I64],
                ret: Ty::Unit,
                slots: Vec::new(),
                slot_names: Vec::new(),
                ntemps: 0,
                blocks: vec![Block::default()],
            });
            m.funcs.len() - 1
        })
        .collect();
    let drop_names: Vec<String> = (0..p.structs.len()).map(|i| format!("$drop${i}")).collect();
    let no_boxed = HashSet::new();
    for (i, fields) in p.structs.iter().enumerate() {
        let shell = m.funcs[drops[i]].clone();
        let mut l = FnLower {
            m: &mut m,
            names: &drop_names,
            signatures: &signatures,
            returns: &returns,
            owned_slots: HashSet::new(),
            boxed: &no_boxed,
            types: Vec::new(),
            externs: &p.externs,
            global_types: &p.globals,
            drops: &drops,
            place,
            span: Span::new(0, 0),
            f: shell,
            cur: 0,
            loops: Vec::new(),
            held: Vec::new(),
            settled: HashMap::new(),
            copying: false,
            ret: None,
        };
        // a struct that was already moved is 0 and is not freed
        let some = l.cmp(CmpKind::Ne, Ty::I64, Value::Param(0), Value::ConstInt(0, Ty::I64));
        let (body, end) = (l.new_block(), l.new_block());
        l.terminate(Term::CondBr { cond: some, then_bb: body, else_bb: end });
        l.cur = body;
        for (k, &t) in fields.iter().enumerate() {
            if t.is_owned() {
                let addr = l.field_addr(Value::Param(0), k);
                let v = l.peek(t, addr);
                l.free(t, v);
            }
        }
        l.rt("fogu_struct_drop", &[Ty::I64], Ty::Unit, vec![Value::Param(0)]);
        l.terminate(Term::Br(end));
        l.cur = end;
        l.terminate(Term::Ret(None));
        let done = l.f;
        m.funcs[drops[i]] = done;
    }
    for (i, tf) in all.iter().enumerate() {
        let shell = m.funcs[i].clone();
        let is_main = i == p.functions.len();
        let owned_slots = (0..tf.locals.len()).filter(|&s| tf.locals[s].1.is_owned()).collect();
        let ret = (!is_main).then_some(tf.ret);
        let mut l = FnLower {
            m: &mut m,
            names: &names,
            signatures: &signatures,
            returns: &returns,
            owned_slots,
            boxed: &tf.boxed,
            types: tf.locals.iter().map(|l| l.1).collect(),
            externs: &p.externs,
            global_types: &p.globals,
            drops: &drops,
            place,
            span: Span::new(0, 0),
            f: shell,
            cur: 0,
            loops: Vec::new(),
            held: Vec::new(),
            settled: HashMap::new(),
            copying: false,
            ret,
        };
        for k in 0..tf.params.len() {
            if l.boxed.contains(&k) {
                l.declare(Place::Local(k), Value::Param(k));
            } else {
                l.emit(Inst::Store { slot: k, val: Value::Param(k) });
            }
        }
        if is_main && l.m.cycles {
            // before the first value of the program
            l.rt("fogu_any_collector", &[], Ty::Unit, vec![]);
        }
        if is_main && recursive(p) {
            l.rt("fogu_stack_watch", &[], Ty::Unit, vec![]);
        }
        if is_main && !p.for_c.is_empty() {
            l.rt("fogu_callback_ready", &[], Ty::Unit, vec![]);
            for (name, f) in &p.for_c {
                let helper = format!("__fogu_for_c.{name}.{}", l.c_signature(*f));
                l.rt(&helper, &[], Ty::Unit, vec![]);
            }
        }
        let own = tf.body.iter().rev().take_while(|s| matches!(s, TStmt::Drop { .. })).count();
        let (work, end) = tf.body.split_at(tf.body.len() - own);
        l.stmts(work);
        if is_main {
            l.rt("fogu_main_leaves", &[], Ty::Unit, vec![]);
        }
        l.stmts(end);
        if is_main {
            l.end_of_any();
            l.rt("fogu_mem_report", &[], Ty::Unit, vec![]);
        }
        let end = if is_main {
            Term::Ret(Some(Value::ConstInt(0, Ty::I32)))
        } else if ir_ty(tf.ret) == Ty::Unit {
            Term::Ret(None)
        } else {
            Term::Unreachable
        };
        for b in &mut l.f.blocks {
            if b.term.is_none() {
                b.term = Some(end.clone());
            }
        }
        crate::ir::opt::remove_unreachable_blocks(&mut l.f);
        let done = l.f;
        m.funcs[i] = done;
    }
    Module { funcs: m.funcs, strings: m.strings, files: Vec::new() }
}

struct FnLower<'a> {
    m: &'a mut Module_,
    names: &'a [String],
    signatures: &'a [Vec<Type>],
    returns: &'a [Type],
    owned_slots: HashSet<usize>,
    boxed: &'a HashSet<usize>,
    types: Vec<Type>,
    externs: &'a [TExtern],
    global_types: &'a [Type],
    /// Free function of each struct.
    drops: &'a [usize],
    place: &'a dyn Fn(Span) -> String,
    /// What is being computed: where a check that fails says that it was.
    span: Span,
    f: Func,
    cur: BlockId,
    /// `(continue, break)` targets.
    loops: Vec<(BlockId, BlockId)>,
    /// Owned values already evaluated and still without an owner in the current statement:
    /// they are freed if a `?` exits midway.
    held: Vec<(Held, Value)>,
    /// Indexes and keys already computed, by the address of their expression: see `settle`.
    settled: HashMap<*const TExpr, Value>,
    /// This is a function that copies: what it leaves for later is made by `fogu_copy_deep`, which called the first.
    copying: bool,
    /// Return type of the function; `None` in `main`.
    ret: Option<Type>,
}

#[derive(Clone, Copy)]
enum Held {
    Owned(Type),
    /// Cell with a borrowed temporary.
    Temp(Type),
    /// Cell that does not own its contents.
    Cell,
}

impl FnLower<'_> {
    fn temp(&mut self) -> TempId {
        self.f.ntemps += 1;
        self.f.ntemps - 1
    }
    fn new_block(&mut self) -> BlockId {
        self.f.blocks.push(Block::default());
        self.f.blocks.len() - 1
    }
    fn emit(&mut self, i: Inst) {
        self.f.blocks[self.cur].insts.push(i);
    }
    fn terminate(&mut self, t: Term) {
        let b = &mut self.f.blocks[self.cur];
        if b.term.is_none() {
            b.term = Some(t);
        }
    }
    fn slot(&mut self, ty: Ty, name: &str) -> SlotId {
        self.f.slots.push(ty);
        self.f.slot_names.push(name.to_string());
        self.f.slots.len() - 1
    }
    fn load(&mut self, slot: SlotId) -> Value {
        let dst = self.temp();
        self.emit(Inst::Load { dst, slot });
        Value::Temp(dst)
    }

    /// Call to a runtime function or to a helper generated by the backend.
    fn rt(&mut self, name: &str, params: &[Ty], ret: Ty, args: Vec<Value>) -> Value {
        if can_end(name) {
            return self.rt_at(name, params, ret, args);
        }
        self.call_rt(name, params, ret, args)
    }

    /// The same, of one that may end the program: the last argument says where in the source, or nothing in the library.
    fn rt_at(&mut self, name: &str, params: &[Ty], ret: Ty, mut args: Vec<Value>) -> Value {
        let place = Some((self.place)(self.span)).filter(|p| !p.starts_with("fogu:"));
        args.push(self.m.string(place.as_deref().unwrap_or_default()));
        self.call_rt(name, &[params, &[Ty::Str]].concat(), ret, args)
    }

    fn call_rt(&mut self, name: &str, params: &[Ty], ret: Ty, args: Vec<Value>) -> Value {
        let callee = self.m.external(name, params, ret);
        let dst = (ret != Ty::Unit).then(|| self.temp());
        self.emit(Inst::Call { dst, callee, name: name.to_string(), args });
        dst.map_or(Value::Unit, Value::Temp)
    }

    fn float(&mut self, v: f64) -> Value {
        self.rt("__fogu_fconst", &[Ty::I64], Ty::F64, vec![Value::ConstInt(v.to_bits() as i64, Ty::I64)])
    }

    fn stmts(&mut self, s: &[TStmt]) {
        s.iter().for_each(|s| self.stmt(s));
    }

    fn stmt(&mut self, s: &TStmt) {
        match s {
            TStmt::Store(place, e) => {
                let val = self.expr(e);
                self.declare(*place, val);
            }
            TStmt::Poke(ptr, value) if added(value, |e| matches!(&e.kind, TKind::Deref(p) if same_place(p, ptr))).is_some() => {
                let more = added(value, |_| true).unwrap();
                let v = self.expr(more);
                let p = self.expr(ptr);
                self.append(p, more, v);
            }
            TStmt::Poke(ptr, value) => {
                let p = self.expr(ptr);
                let v = self.expr(value);
                let to = target(ptr.ty);
                if to.is_owned() {
                    let old = self.peek_at(ptr.ty, p.clone());
                    self.free(to, old);
                }
                self.poke_at(ptr.ty, p, v);
            }
            TStmt::Assign(place, e) if self.owns(*place) && added(e, |e| is_load(e, *place)).is_some() => {
                let more = added(e, |_| true).unwrap();
                let v = self.expr(more);
                let old = self.read(*place);
                let new = self.rt("fogu_str_append", &[Ty::Str, Ty::Str], Ty::Str, vec![old, v.clone()]);
                self.write(*place, new);
                self.release(more, v);
            }
            TStmt::Assign(place, e) => {
                let val = self.expr(e);
                // the new value is computed before freeing the old one
                if self.owns(*place) {
                    let t = match *place {
                        Place::Local(s) => self.types[s],
                        Place::Global(g) => self.global_types[g],
                    };
                    let old = self.read(*place);
                    self.free(t, old);
                    if matches!((place, t), (Place::Local(_), Type::Chan(_))) {
                        // it may be the parameter where the task has its channel
                        self.rt("fogu_task_forget", &[], Ty::Unit, vec![]);
                    }
                }
                self.write(*place, val);
            }
            TStmt::Drop { places, .. } => self.drop_places(places),
            TStmt::SetField(obj, index, value)
                if added(value, |e| matches!(&e.kind, TKind::Field(o, i) if i == index && same_place(o, obj))).is_some() =>
            {
                let more = added(value, |_| true).unwrap();
                let v = self.expr(more);
                let object = self.expr(obj);
                let addr = self.field_addr(object, *index);
                self.append(addr, more, v);
            }
            TStmt::SetField(obj, index, value) => {
                let mark = self.held.len();
                let v = self.operand(value);
                let object = self.expr(obj);
                self.held.truncate(mark);
                let addr = self.field_addr(object, *index);
                if value.ty.is_owned() {
                    let old = self.peek(value.ty, addr.clone());
                    self.free(value.ty, old);
                }
                self.poke(value.ty, addr, v);
            }
            TStmt::SetIndex(obj, index, value) if obj.ty == Type::Bytes => {
                let mark = self.held.len();
                self.settle(obj);
                self.held.truncate(mark);
                let (i, v) = (self.expr(index), self.expr(value));
                let args = vec![self.expr(obj), i, v];
                self.span = index.span;
                self.rt("__fogu_bytes_set", &[Ty::I64, Ty::I64, Ty::I64], Ty::Unit, args);
            }
            TStmt::SetIndex(obj, index, value) => {
                let mark = self.held.len();
                let here = |e: &TExpr| matches!(&e.kind, TKind::Index(o, i) if same_place(o, obj) && same_place(i, index));
                if let Some(old) = changed(value, here) {
                    // `m[k] += 1` looks for the place once
                    let addr = self.at(obj, index);
                    let now = self.peek(old.ty, addr.clone());
                    self.settled.insert(old, now);
                    let v = self.expr(value);
                    return self.poke(value.ty, addr, v);
                }
                let whole = value;
                let more = added(whole, here);
                if let (Some(_), TKind::Binary(_, old, _)) = (more, &whole.kind) {
                    let old = if let TKind::Convert(read) = &old.kind { read } else { old };
                    self.expr(old); // a place that is not there is an error before the value is computed
                }
                let value = more.unwrap_or(whole);
                // from left to right; the container is read and the place is looked up last, because the index and
                // the value can change or free what is there
                self.settle(obj);
                let (addr, v) = if matches!(obj.ty, Type::Map(..)) {
                    let (k, raw) = self.key_before(index, value);
                    let v = self.operand(value);
                    let h = self.expr(obj);
                    let addr = self.rt("fogu_map_put", &[Ty::I64, Ty::I64], Ty::I64, vec![h, raw]);
                    self.release_key(index, value, k);
                    (addr, v)
                } else {
                    let i = self.expr(index);
                    let v = self.operand(value);
                    let h = self.expr(obj);
                    self.span = index.span;
                    (self.rt("__fogu_list_at", &[Ty::I64, Ty::I64], Ty::I64, vec![h, i]), v)
                };
                self.held.truncate(mark);
                if more.is_some() {
                    return self.append(addr, value, v);
                }
                // a new key starts at zero, and freeing zero does nothing
                if value.ty.is_owned() {
                    let old = self.peek(value.ty, addr.clone());
                    self.free(value.ty, old);
                }
                self.poke(value.ty, addr, v);
            }
            TStmt::Print(args) => {
                // all arguments are evaluated before printing
                let mark = self.held.len();
                let vals: Vec<(Type, Value)> = args.iter().map(|a| (a.ty, self.operand(a))).collect();
                self.held.truncate(mark);
                for (i, &(ty, ref v)) in vals.iter().enumerate() {
                    let v = v.clone();
                    if i > 0 {
                        self.rt("fogu_print_space", &[], Ty::Unit, vec![]);
                    }
                    self.print_value(ty, v);
                }
                self.rt("fogu_print_newline", &[], Ty::Unit, vec![]);
                for (a, (_, v)) in args.iter().zip(vals) {
                    self.release(a, v);
                }
            }
            TStmt::Expr(e) => {
                let v = self.expr(e);
                self.release(e, v);
            }
            TStmt::If(cond, a, b) => {
                let c = self.expr(cond);
                let (then_bb, else_bb, end) = (self.new_block(), self.new_block(), self.new_block());
                self.terminate(Term::CondBr { cond: c, then_bb, else_bb });
                self.cur = then_bb;
                self.stmts(a);
                self.terminate(Term::Br(end));
                self.cur = else_bb;
                self.stmts(b);
                self.terminate(Term::Br(end));
                self.cur = end;
            }
            TStmt::Loop { cond, body, step } => {
                let (head, body_bb, step_bb, exit) =
                    (self.new_block(), self.new_block(), self.new_block(), self.new_block());
                self.terminate(Term::Br(head));
                self.cur = head;
                match cond {
                    Some(c) => {
                        let c = self.expr(c);
                        self.terminate(Term::CondBr { cond: c, then_bb: body_bb, else_bb: exit });
                    }
                    None => self.terminate(Term::Br(body_bb)),
                }
                self.cur = body_bb;
                self.loops.push((step_bb, exit));
                self.stmts(body);
                self.loops.pop();
                self.terminate(Term::Br(step_bb));
                self.cur = step_bb;
                self.stmts(step);
                self.terminate(Term::Br(head));
                self.cur = exit;
            }
            TStmt::Break | TStmt::Continue => {
                let (cont, brk) = *self.loops.last().expect("checked: inside a loop");
                self.terminate(Term::Br(if matches!(s, TStmt::Break) { brk } else { cont }));
                self.cur = self.new_block();
            }
            TStmt::ReturnPair(value, error, places) => {
                let mark = self.held.len();
                let v = value.as_ref().map(|e| self.operand(e));
                let err = self.expr(error);
                self.held.truncate(mark);
                self.drop_places(places);
                self.rt("fogu_err_set", &[Ty::Str], Ty::Unit, vec![err]);
                self.terminate(Term::Ret(v));
                self.cur = self.new_block();
            }
            TStmt::StorePair(value, error, call) => {
                let v = self.expr(call);
                // collected right away, before any other call
                let err = self.rt("fogu_err_take", &[], Ty::Str, vec![]);
                if let Some(p) = value {
                    self.declare(*p, v);
                }
                self.declare(*error, err);
            }
            TStmt::Spawn(call) => {
                self.spawn(call, None, false);
            }
            TStmt::Discard(task) => {
                let h = self.expr(task);
                self.rt("fogu_task_discard", &[Ty::I64], Ty::Unit, vec![h]);
            }
            TStmt::Send(channel, value) => {
                let mark = self.held.len();
                // the report of a task that waits for ever counts this reference
                debug_assert!(!is_place(channel), "a channel is read with a reference of its own");
                let h = self.operand(channel);
                let v = self.expr(value);
                self.held.truncate(mark);
                let name = if ir_ty(value.ty) == Ty::Str { "fogu_chan_send_s" } else { "fogu_chan_send" };
                self.rt(name, &[Ty::I64, ir_ty(value.ty)], Ty::Unit, vec![h.clone(), v]);
                self.release(channel, h);
            }
            TStmt::Select { cases, default } => self.select_statement(cases, default.as_ref()),
            TStmt::Return(e, places) => {
                let v = e.as_ref().map(|e| self.expr(e));
                if self.ret.is_none() {
                    self.rt("fogu_main_leaves", &[], Ty::Unit, vec![]);
                }
                self.drop_places(places);
                if self.ret.is_none() {
                    self.end_main();
                } else {
                    self.terminate(Term::Ret(v));
                }
                self.cur = self.new_block();
            }
        }
    }

    /// Launches the task of a call. With the name of the function, its result goes to a handle, which this gives.
    fn spawn(&mut self, call: &TExpr, kept: Option<&str>, work: bool) -> Value {
        let values;
        let (exprs, entry) = match &call.kind {
            TKind::Call(target, exprs) => (exprs, self.task_function(*target, kept.is_some())),
            TKind::CallValue(f, args) => {
                values = std::iter::once((**f).clone()).chain(args.iter().cloned()).collect::<Vec<_>>();
                (&values, self.closure_task(f.ty, kept.is_some()))
            }
            _ => unreachable!("checked: a call"),
        };
        let mark = self.held.len();
        let args: Vec<Value> = exprs.iter().map(|a| self.operand(a)).collect();
        self.held.truncate(mark);
        let n = Value::ConstInt((args.len() + usize::from(kept.is_some())) as i64, Ty::I64);
        let pack = self.rt("fogu_struct_new", &[Ty::I64], Ty::I64, vec![n]);
        for (k, (a, v)) in exprs.iter().zip(args).enumerate() {
            let addr = self.field_addr(pack.clone(), k);
            self.poke(a.ty, addr, v);
        }
        // for the report of a task that waits for ever to send
        let channels = exprs.iter().enumerate().filter(|(k, a)| *k < 63 && matches!(a.ty, Type::Chan(_)));
        let which = channels.fold(0i64, |which, (k, _)| which | 1 << k);
        if which != 0 {
            let place = (self.place)(call.span);
            let place = self.m.string(&place);
            self.rt("fogu_task_place", &[Ty::Str, Ty::I64, Ty::I64], Ty::Unit, vec![place, pack.clone(), Value::ConstInt(which, Ty::I64)]);
        }
        let handle = kept.map(|name| {
            let free = self.result_free(call.ty);
            let origin = format!("task '{name}', launched at {}", (self.place)(call.span));
            let origin = self.m.string(&origin);
            let h = self.rt("fogu_task_new", &[Ty::I64, Ty::Str], Ty::I64, vec![free, origin]);
            let addr = self.field_addr(pack.clone(), exprs.len());
            self.poke_raw(addr, h.clone());
            h
        });
        let address = self.address_of(&entry);
        let name = if work { "fogu_spawn_worker" } else if self.m.free.task(call) { "fogu_spawn_free" } else { "fogu_spawn" };
        self.rt(name, &[Ty::I64, Ty::I64], Ty::Unit, vec![address, pack]);
        handle.unwrap_or(Value::Unit)
    }

    /// The function that frees the result of a task at an address; 0 if there is nothing to free.
    fn result_free(&mut self, ret: Type) -> Value {
        let ty = match ret {
            Type::Fallible(t) => *t,
            t => t,
        };
        // the runtime frees the error
        if !ty.is_owned() || ty == Type::Error {
            return Value::ConstInt(0, Ty::I64);
        }
        let name = match self.m.results.get(&ty) {
            Some(name) => name.clone(),
            None => {
                let name = format!("$result${}", self.m.results.len());
                self.m.results.insert(ty, name.clone());
                self.generate(&name, |l| {
                    let v = l.peek(ty, Value::Param(0));
                    l.free(ty, v);
                });
                name
            }
        };
        self.address_of(&name)
    }

    /// At the end of a task, after the call: its result goes to the handle.
    fn deliver(&mut self, ret: Type, value: Option<Value>, error: Option<Value>, handle: Value) {
        let error = match (error, &value) {
            (Some(error), _) => error,
            (None, Some(v)) if ret == Type::Error => v.clone(),
            _ => self.rt("fogu_str_none", &[], Ty::Str, vec![]),
        };
        if let Some(v) = value.filter(|_| ret != Type::Error) {
            self.poke(ret, handle.clone(), v);
        }
        self.rt("fogu_task_end", &[Ty::I64, Ty::Str], Ty::Unit, vec![handle, error]);
    }

    /// `<-t`: as after a call, the error of a function that can fail is the pending one.
    fn result(&mut self, handle: Value, ret: Type) -> Value {
        self.rt("fogu_task_wait", &[Ty::I64], Ty::Unit, vec![handle.clone()]);
        let v = match ret {
            Type::Error => self.rt("fogu_err_take", &[], Ty::Str, vec![]),
            t if ir_ty(t) == Ty::Unit => Value::Unit,
            t => self.peek(t, handle.clone()),
        };
        self.rt("fogu_task_free", &[Ty::I64], Ty::Unit, vec![handle]);
        v
    }

    /// `main` ends: the process exits with 0.
    fn end_main(&mut self) {
        self.end_of_any();
        self.rt("fogu_mem_report", &[], Ty::Unit, vec![]);
        self.terminate(Term::Ret(Some(Value::ConstInt(0, Ty::I32))));
    }

    fn peek(&mut self, t: Type, addr: Value) -> Value {
        self.rt(&format!("__fogu_peek.{}.{}", code(t), kept_as(t)), &[Ty::I64], ir_ty(t), vec![addr])
    }

    fn poke(&mut self, t: Type, addr: Value, v: Value) {
        self.rt(&format!("__fogu_poke.{}.{}", code(t), kept_as(t)), &[Ty::I64, ir_ty(t)], Ty::Unit, vec![addr, v]);
    }

    /// The same, of something that the program is using: a list, a `bytes` or a struct is there for sure, and LLVM may read
    /// what it has before a check inside a loop.
    fn peek_live(&mut self, t: Type, addr: Value) -> Value {
        let size = live_bytes(t, &self.m.fields);
        if size == 0 || matches!(t, Type::Ref(..)) {
            return self.peek(t, addr);
        }
        self.rt(&format!("__fogu_peek.{}.{}:{size}", code(t), kept_as(t)), &[Ty::I64], ir_ty(t), vec![addr])
    }

    /// A word of 64 bits, whatever the program keeps there.
    fn peek_raw(&mut self, addr: Value) -> Value {
        self.rt("__fogu_peek.i64.contents", &[Ty::I64], Ty::I64, vec![addr])
    }

    fn poke_raw(&mut self, addr: Value, v: Value) {
        self.rt("__fogu_poke.i64.contents", &[Ty::I64, Ty::I64], Ty::Unit, vec![addr, v]);
    }

    /// What a pointer of C points to, which may be anything.
    fn peek_at(&mut self, pointer: Type, addr: Value) -> Value {
        let t = target(pointer);
        if let Type::Ptr(..) = pointer {
            return self.rt(&format!("__fogu_peek.{}.contents", code(t)), &[Ty::I64], ir_ty(t), vec![addr]);
        }
        self.peek(t, addr)
    }

    fn poke_at(&mut self, pointer: Type, addr: Value, v: Value) {
        let t = target(pointer);
        if let Type::Ptr(..) = pointer {
            self.rt(&format!("__fogu_poke.{}.contents", code(t)), &[Ty::I64, ir_ty(t)], Ty::Unit, vec![addr, v]);
        } else {
            self.poke(t, addr, v);
        }
    }

    /// First write: a variable whose address is used gets a new cell.
    fn declare(&mut self, place: Place, val: Value) {
        if let Place::Local(s) = place {
            if self.boxed.contains(&s) {
                let cell = self.rt("fogu_cell_new", &[], Ty::I64, vec![]);
                self.emit(Inst::Store { slot: s, val: cell });
            }
        }
        self.write(place, val);
    }

    fn read(&mut self, place: Place) -> Value {
        match place {
            Place::Local(s) if self.boxed.contains(&s) => {
                let cell = self.load(s);
                self.peek(self.types[s], cell)
            }
            Place::Local(s) => self.load(s),
            Place::Global(g) => {
                if let Some(value) = self.m.known.get(&g).cloned() {
                    return self.expr(&value);
                }
                let ty = self.m.globals[g];
                self.rt(&format!("__fogu_gload.{g}"), &[], ty, vec![])
            }
        }
    }

    fn write(&mut self, place: Place, val: Value) {
        match place {
            Place::Local(slot) if self.boxed.contains(&slot) => {
                let cell = self.load(slot);
                self.poke(self.types[slot], cell, val);
            }
            Place::Local(slot) => self.emit(Inst::Store { slot, val }),
            Place::Global(g) => {
                let ty = self.m.globals[g];
                self.rt(&format!("__fogu_gstore.{g}"), &[ty], Ty::Unit, vec![val]);
            }
        }
    }

    fn free(&mut self, t: Type, v: Value) {
        match t {
            Type::Optional(inner) if inner.is_owned() => self.free(*inner, v),
            Type::Optional(_) => {
                self.rt("fogu_cell_drop", &[Ty::I64], Ty::Unit, vec![v]);
            }
            Type::Struct(i, _) => {
                let callee = self.drops[i as usize];
                self.call_free(t, callee, format!("$drop${i}"), v);
            }
            Type::List(elem) | Type::Array(elem, _) => {
                let (callee, name) = self.list_function(*elem, false);
                self.emit(Inst::Call { dst: None, callee, name, args: vec![v] });
            }
            Type::Task(_) => {
                self.rt("fogu_task_abandon", &[Ty::I64], Ty::Unit, vec![v]);
            }
            Type::Chan(element) => {
                let element = if let Type::Named(_, _, item) = element { item } else { element };
                let (callee, name) = self.chan_function(*element);
                self.emit(Inst::Call { dst: None, callee, name, args: vec![v] });
            }
            Type::Fn(_) => {
                let callee = self.closure_drop();
                self.call_free(t, callee, "$drop$fn".into(), v);
            }
            Type::Map(..) => {
                let (callee, name) = self.map_function(t, false);
                self.emit(Inst::Call { dst: None, callee, name, args: vec![v] });
            }
            Type::Any => {
                self.rt("fogu_any_release", &[Ty::I64], Ty::Unit, vec![v]);
            }
            Type::Bytes => {
                self.rt("fogu_bytes_free", &[Ty::I64], Ty::Unit, vec![v]);
            }
            Type::Union(_) => {
                let (callee, name) = self.union_function(UnionFn::Drop, t);
                self.emit(Inst::Call { dst: None, callee, name, args: vec![v] });
            }
            _ => {
                self.rt("fogu_str_drop", &[Ty::Str], Ty::Unit, vec![v]);
            }
        }
    }

    /// Every type that contains itself does it through a struct or a function: only these are freed by the
    /// runtime, one after the other, and not from inside each other.
    fn call_free(&mut self, t: Type, callee: usize, name: String, v: Value) {
        if self.m.recursive(t) {
            let address = self.address_of(&name);
            self.rt("fogu_drop_deep", &[Ty::I64, Ty::I64], Ty::Unit, vec![address, v]);
        } else {
            self.emit(Inst::Call { dst: None, callee, name, args: vec![v] });
        }
    }

    /// `return.param,param.name` of a function that C calls, for `callback` in `src/codegen/helpers.rs`.
    fn c_signature(&self, id: usize) -> String {
        let params: Vec<&str> = self.signatures[id].iter().map(|&t| code(t)).collect();
        format!("{}.{}.{}", code(self.returns[id]), params.join(","), self.names[id])
    }

    fn address_of(&mut self, function: &str) -> Value {
        self.rt(&format!("__fogu_fnaddr.{function}"), &[], Ty::I64, vec![])
    }

    /// `copy` to a place inside another copy.
    fn copy_into(&mut self, t: Type, v: Value, to: Value) {
        if let Type::Struct(..) = t.inner() {
            if self.m.recursive(t.inner()) {
                let callee = self.copy_function(t.inner());
                let name = self.m.funcs[callee].name.clone();
                let address = self.address_of(&name);
                self.rt("fogu_copy_later", &[Ty::I64; 3], Ty::Unit, vec![address, v, to]);
                return;
            }
        }
        let v = self.copy(t, v);
        self.poke(t, to, v);
    }

    /// A copy of a value, with everything inside it; channels and functions are shared.
    fn copy(&mut self, t: Type, v: Value) -> Value {
        match t {
            Type::Optional(inner) if inner.is_owned() => self.copy(*inner, v),
            Type::Optional(_) => self.rt("fogu_opt_copy", &[Ty::I64], Ty::I64, vec![v]),
            Type::Error => self.rt("fogu_error_copy", &[Ty::Str], Ty::Str, vec![v]),
            Type::String => self.rt("fogu_str_maybe_copy", &[Ty::Str], Ty::Str, vec![v]),
            Type::Bytes => self.rt("fogu_bytes_copy", &[Ty::I64], Ty::I64, vec![v]),
            t if t.is_shared() => {
                self.share(t, v.clone());
                v
            }
            Type::Struct(..) | Type::List(_) | Type::Array(..) | Type::Map(..) | Type::Union(_) => {
                let callee = self.copy_function(t);
                let name = self.m.funcs[callee].name.clone();
                if !self.copying {
                    let address = self.address_of(&name);
                    return self.rt("fogu_copy_deep", &[Ty::I64, Ty::I64], Ty::I64, vec![address, v]);
                }
                let dst = self.temp();
                self.emit(Inst::Call { dst: Some(dst), callee, name, args: vec![v] });
                Value::Temp(dst)
            }
            _ => v,
        }
    }

    fn copy_function(&mut self, t: Type) -> usize {
        if let Some(&id) = self.m.copies.get(&t) {
            return id;
        }
        let id = self.m.funcs.len();
        // registered before its body: a type may refer to itself
        self.m.copies.insert(t, id);
        self.generate_with(&format!("$copy${id}"), vec![Ty::I64], Ty::I64, |l| {
            l.copying = true;
            let from = Value::Param(0);
            let some = l.cmp(CmpKind::Ne, Ty::I64, from.clone(), Value::ConstInt(0, Ty::I64));
            let (start, end) = (l.new_block(), l.new_block());
            l.terminate(Term::CondBr { cond: some, then_bb: start, else_bb: end });
            l.cur = start;
            let int = |n: usize| Value::ConstInt(n as i64, Ty::I64);
            let new = match t {
                Type::Struct(i, _) => {
                    let fields = l.m.fields[i as usize].clone();
                    let new = l.rt("fogu_struct_new", &[Ty::I64], Ty::I64, vec![int(fields.len())]);
                    for (k, field) in fields.into_iter().enumerate() {
                        let addr = l.field_addr(from.clone(), k);
                        let v = l.peek(field, addr);
                        let addr = l.field_addr(new.clone(), k);
                        l.copy_into(field, v, addr);
                    }
                    new
                }
                Type::List(elem) | Type::Array(elem, _) => {
                    let n = l.rt("__fogu_list_len", &[Ty::I64], Ty::I64, vec![from.clone()]);
                    let new = l.rt("fogu_list_new", &[Ty::I64], Ty::I64, vec![n]);
                    let list = new.clone();
                    l.each(from.clone(), |l, _, addr| {
                        let v = l.peek(*elem, addr);
                        let addr = l.rt("__fogu_list_grow", &[Ty::I64], Ty::I64, vec![list]);
                        l.copy_into(*elem, v, addr);
                    });
                    new
                }
                Type::Map(key, value) => {
                    let text = int(usize::from(*key == Type::String));
                    let new = l.rt("fogu_map_new", &[Ty::I64], Ty::I64, vec![text]);
                    let map = new.clone();
                    l.count("fogu_map_len", from.clone(), |l, i| {
                        let k = l.map_key(from.clone(), *key, i);
                        let raw = l.raw(*key, &k);
                        l.rt("fogu_map_put", &[Ty::I64, Ty::I64], Ty::I64, vec![map, raw]);
                    });
                    // a new key can move the values: they come after all the keys, which have the same order
                    let map = new.clone();
                    l.count("fogu_map_len", from.clone(), |l, i| {
                        let addr = l.map_value_at(from.clone(), i.clone());
                        let v = l.peek(*value, addr);
                        let addr = l.map_value_at(map, i);
                        l.copy_into(*value, v, addr);
                    });
                    new
                }
                Type::Union(members) => {
                    let new = l.rt("fogu_struct_new", &[Ty::I64], Ty::I64, vec![int(2)]);
                    let tag = l.peek_raw(from.clone());
                    l.poke_raw(new.clone(), tag.clone());
                    let (src, dst) = (l.field_addr(from.clone(), 1), l.field_addr(new.clone(), 1));
                    // what is not owned is the same bits
                    let raw = l.peek_raw(src.clone());
                    l.poke_raw(dst.clone(), raw);
                    let owned: Vec<Type> = members.iter().copied().filter(|m| m.is_owned()).collect();
                    for m in owned {
                        l.when_tag(tag.clone(), m, |l| {
                            let v = l.peek(m, src.clone());
                            l.copy_into(m, v, dst.clone());
                        });
                    }
                    new
                }
                _ => unreachable!("only structs, lists and maps have a function"),
            };
            l.terminate(Term::Ret(Some(new)));
            l.cur = end;
            l.terminate(Term::Ret(Some(Value::ConstInt(0, Ty::I64))));
        });
        id
    }

    /// Generates (once per element type) the function that frees or prints a list.
    fn list_function(&mut self, elem: Type, print: bool) -> (usize, String) {
        let cache = if print { &self.m.list_prints } else { &self.m.list_drops };
        let what = if print { "print" } else { "drop" };
        if let Some(&id) = cache.get(&elem) {
            return (id, self.m.funcs[id].name.clone());
        }
        let id = self.m.funcs.len();
        let name = format!("{what}$list${id}");
        let shell = Func {
            name: name.clone(),
            external: false,
            fallible: false,
                live: Vec::new(),
            params: vec![Ty::I64],
            ret: Ty::Unit,
            slots: Vec::new(),
            slot_names: Vec::new(),
            ntemps: 0,
            blocks: vec![Block::default()],
        };
        self.m.funcs.push(shell.clone());
        // registered before generating the body: a type may refer to itself
        if print {
            self.m.list_prints.insert(elem, id);
        } else {
            self.m.list_drops.insert(elem, id);
        }
        let no_boxed = HashSet::new();
        let mut l = FnLower {
            m: &mut *self.m,
            names: self.names,
            signatures: self.signatures,
            returns: self.returns,
            owned_slots: HashSet::new(),
            boxed: &no_boxed,
            types: Vec::new(),
            externs: self.externs,
            global_types: self.global_types,
            drops: self.drops,
            place: self.place,
            span: self.span,
            f: shell,
            cur: 0,
            loops: Vec::new(),
            held: Vec::new(),
            settled: HashMap::new(),
            copying: false,
            ret: None,
        };
        let some = l.cmp(CmpKind::Ne, Ty::I64, Value::Param(0), Value::ConstInt(0, Ty::I64));
        let (start, end) = (l.new_block(), l.new_block());
        l.terminate(Term::CondBr { cond: some, then_bb: start, else_bb: end });
        l.cur = start;
        if print {
            l.text("[");
        }
        if print || elem.is_owned() {
            l.each(Value::Param(0), |l, i, addr| {
                if print {
                    let first = l.cmp(CmpKind::Eq, Ty::I64, i, Value::ConstInt(0, Ty::I64));
                    let (comma, item) = (l.new_block(), l.new_block());
                    l.terminate(Term::CondBr { cond: first, then_bb: item, else_bb: comma });
                    l.cur = comma;
                    l.text(", ");
                    l.terminate(Term::Br(item));
                    l.cur = item;
                    let v = l.peek(elem, addr);
                    l.print_value(elem, v);
                } else {
                    let v = l.peek(elem, addr);
                    l.free(elem, v);
                }
            });
        }
        if print {
            l.text("]");
        } else {
            l.rt("fogu_list_free", &[Ty::I64], Ty::Unit, vec![Value::Param(0)]);
        }
        l.terminate(Term::Br(end));
        l.cur = end;
        l.terminate(Term::Ret(None));
        let done = l.f;
        self.m.funcs[id] = done;
        (id, name)
    }

    /// A new function, with no return value and one integer parameter.
    fn generate(&mut self, name: &str, body: impl FnOnce(&mut FnLower)) -> usize {
        self.generate_with(name, vec![Ty::I64], Ty::Unit, body)
    }

    fn generate_with(&mut self, name: &str, params: Vec<Ty>, ret: Ty, body: impl FnOnce(&mut FnLower)) -> usize {
        let id = self.m.funcs.len();
        let shell = Func {
            name: name.to_string(),
            external: false,
            fallible: false,
                live: Vec::new(),
            params,
            ret,
            slots: Vec::new(),
            slot_names: Vec::new(),
            ntemps: 0,
            blocks: vec![Block::default()],
        };
        self.m.funcs.push(shell.clone());
        let no_boxed = HashSet::new();
        let mut l = FnLower {
            m: &mut *self.m,
            names: self.names,
            signatures: self.signatures,
            returns: self.returns,
            owned_slots: HashSet::new(),
            boxed: &no_boxed,
            types: Vec::new(),
            externs: self.externs,
            global_types: self.global_types,
            drops: self.drops,
            place: self.place,
            span: self.span,
            f: shell,
            cur: 0,
            loops: Vec::new(),
            held: Vec::new(),
            settled: HashMap::new(),
            copying: false,
            ret: None,
        };
        body(&mut l);
        l.terminate(Term::Ret(None));
        let done = l.f;
        self.m.funcs[id] = done;
        id
    }

    // A function as a value is an object with the number of its closure, the number of references and
    // what it keeps. A call chooses by that number between the functions of the same type: each one is
    // called directly, and the optimiser sees it.

    /// Runs `body` if the object is not `nil`.
    fn if_some(&mut self, body: impl FnOnce(&mut FnLower)) {
        let some = self.cmp(CmpKind::Ne, Ty::I64, Value::Param(0), Value::ConstInt(0, Ty::I64));
        let (start, end) = (self.new_block(), self.new_block());
        self.terminate(Term::CondBr { cond: some, then_bb: start, else_bb: end });
        self.cur = start;
        body(self);
        self.terminate(Term::Br(end));
        self.cur = end;
    }

    /// Changes the number of references, and gives the new one.
    fn references(&mut self, by: i64) -> Value {
        let at = self.field_addr(Value::Param(0), 1);
        self.rt("fogu_count", &[Ty::I64, Ty::I64], Ty::I64, vec![at, Value::ConstInt(by, Ty::I64)])
    }

    fn closure_copy(&mut self) -> usize {
        if let Some(id) = self.m.closure_copy {
            return id;
        }
        self.m.closure_copy = Some(self.m.funcs.len());
        self.generate("$copy$fn", |l| {
            l.if_some(|l| {
                l.references(1);
            })
        })
    }

    fn closure_drop(&mut self) -> usize {
        if let Some(id) = self.m.closure_drop {
            return id;
        }
        self.m.closure_drop = Some(self.m.funcs.len());
        self.generate("$drop$fn", |l| {
            l.if_some(|l| {
                let left = l.references(-1);
                let last = l.cmp(CmpKind::Eq, Ty::I64, left, Value::ConstInt(0, Ty::I64));
                let (start, kept, done) = (l.new_block(), l.new_block(), l.new_block());
                l.terminate(Term::CondBr { cond: last, then_bb: start, else_bb: kept });
                // what it keeps may now be only in a cycle: the collector looks at it, as at what a list
                // that loses a reference has
                l.cur = kept;
                let keeps = l.m.closures.clone().iter().any(|c| c.kept.iter().any(|t| l.holds_any(*t)));
                if keeps && l.m.cycles {
                    l.closure_lost();
                }
                l.terminate(Term::Br(done));
                l.cur = start;
                let at = l.field_addr(Value::Param(0), 0);
                let number = l.peek_raw(at);
                for c in l.m.closures.clone().into_iter().filter(|c| c.kept.iter().any(|t| t.is_owned())) {
                    let next = l.when(number.clone(), c.function as i64);
                    for (k, t) in c.kept.iter().enumerate().filter(|(_, t)| t.is_owned()) {
                        let addr = l.field_addr(Value::Param(0), 2 + k);
                        let v = l.peek(*t, addr);
                        l.free(*t, v);
                    }
                    l.terminate(Term::Br(next));
                    l.cur = next;
                }
                if l.m.free.dynamic {
                    l.drop_dynamic(number);
                }
                l.rt("fogu_struct_drop", &[Ty::I64], Ty::Unit, vec![Value::Param(0)]);
                l.terminate(Term::Br(done));
                l.cur = done;
            })
        })
    }

    /// Goes on only for the closure of `function`; gives the block for the others.
    fn when(&mut self, number: Value, function: i64) -> BlockId {
        let same = self.cmp(CmpKind::Eq, Ty::I64, number, Value::ConstInt(function, Ty::I64));
        let (then_bb, else_bb) = (self.new_block(), self.new_block());
        self.terminate(Term::CondBr { cond: same, then_bb, else_bb });
        self.cur = then_bb;
        else_bb
    }

    /// Calls a value of type `ty`: the object and the arguments.
    fn closure_call(&mut self, ty: Type) -> (usize, String) {
        if let Some(&id) = self.m.calls.get(&ty) {
            return (id, self.m.funcs[id].name.clone());
        }
        let Type::Fn(signature) = ty else { unreachable!("checked: a function") };
        let id = self.m.funcs.len();
        self.m.calls.insert(ty, id);
        let name = format!("$call$fn${id}");
        let params = std::iter::once(Ty::I64).chain(signature.params.iter().map(|t| ir_ty(*t))).collect();
        let ret = ir_ty(signature.ret);
        self.generate_with(&name, params, ret, |l| {
            l.if_some(|l| {
                let at = l.field_addr(Value::Param(0), 0);
                let number = l.peek_raw(at);
                for c in l.m.closures.clone().into_iter().filter(|c| c.ty == ty) {
                    let next = l.when(number.clone(), c.function as i64);
                    let wants = l.signatures[c.function].clone();
                    let mut args = Vec::new();
                    for (k, (t, want)) in c.kept.iter().zip(wants).enumerate() {
                        let addr = l.field_addr(Value::Param(0), 2 + k);
                        args.push(if matches!(want, Type::Ref(..)) && !matches!(t, Type::Ref(..)) { addr } else { l.peek(*t, addr) });
                        if t.is_shared() {
                            let v = args[k].clone();
                            l.share(*t, v);
                        }
                    }
                    args.extend((0..signature.params.len()).map(|k| Value::Param(k + 1)));
                    let dst = (ret != Ty::Unit).then(|| l.temp());
                    let name = l.names[c.function].clone();
                    l.emit(Inst::Call { dst, callee: c.function, name, args });
                    l.terminate(Term::Ret(dst.map(Value::Temp)));
                    l.cur = next;
                }
                // a function of another type never comes out of an `any`
                if l.m.free.dynamic && any::comes_out(ty) {
                    l.call_dynamic(signature, number);
                }
            });
            let message = l.m.string("this function was never given a value");
            l.rt("fogu_die_error", &[Ty::Str], Ty::Unit, vec![message]);
            l.terminate(Term::Unreachable);
        });
        self.m.funcs[id].fallible = matches!(signature.ret, Type::Fallible(_));
        (id, name)
    }

    /// One more reference to a channel or a function.
    fn share(&mut self, t: Type, v: Value) {
        if t == Type::Any {
            self.rt("fogu_any_retain", &[Ty::I64], Ty::I64, vec![v]);
        } else if matches!(t, Type::Chan(_)) {
            self.rt("fogu_chan_retain", &[Ty::I64], Ty::I64, vec![v]);
        } else {
            let callee = self.closure_copy();
            self.emit(Inst::Call { dst: None, callee, name: "$copy$fn".into(), args: vec![v] });
        }
    }

    /// The task that calls a value: the pack has the function and its arguments.
    fn closure_task(&mut self, ty: Type, kept: bool) -> String {
        let (callee, call) = self.closure_call(ty);
        let name = format!("{}{call}", if kept { "$task" } else { "$spawn" });
        if self.m.funcs.iter().any(|f| f.name == name) {
            return name;
        }
        let Type::Fn(signature) = ty else { unreachable!("checked: a function") };
        self.generate(&name, |l| {
            let mut args = Vec::new();
            for (k, t) in std::iter::once(&ty).chain(&signature.params).enumerate() {
                let addr = l.field_addr(Value::Param(0), k);
                args.push(l.peek(*t, addr));
            }
            let handle = kept.then(|| l.task_handle(args.len()));
            l.rt("fogu_struct_drop", &[Ty::I64], Ty::Unit, vec![Value::Param(0)]);
            let object = args[0].clone();
            l.run(callee, call, args, signature.ret, handle, |l| l.free(ty, object));
        });
        name
    }

    /// Drops a reference to a channel; the last one frees what was left in the buffer.
    fn chan_function(&mut self, element: Type) -> (usize, String) {
        if let Some(&id) = self.m.chan_drops.get(&element) {
            return (id, self.m.funcs[id].name.clone());
        }
        let id = self.m.funcs.len();
        let name = format!("drop$chan${id}");
        self.m.chan_drops.insert(element, id);
        self.generate(&name, |l| {
            let last = l.rt("fogu_chan_release", &[Ty::I64], Ty::I64, vec![Value::Param(0)]);
            let last = l.cmp(CmpKind::Ne, Ty::I64, last, Value::ConstInt(0, Ty::I64));
            let (start, end) = (l.new_block(), l.new_block());
            l.terminate(Term::CondBr { cond: last, then_bb: start, else_bb: end });
            l.cur = start;
            {
                let item = Type::Optional(Box::leak(Box::new(element)));
                let (head, body, done) = (l.new_block(), l.new_block(), l.new_block());
                l.terminate(Term::Br(head));
                l.cur = head;
                let drain = if ir_ty(item) == Ty::Str { "fogu_chan_drain_s" } else { "fogu_chan_drain" };
                let v = l.rt(drain, &[Ty::I64], ir_ty(item), vec![Value::Param(0)]);
                let some = l.present(item, v.clone());
                l.terminate(Term::CondBr { cond: some, then_bb: body, else_bb: done });
                l.cur = body;
                l.free(item, v);
                l.terminate(Term::Br(head));
                l.cur = done;
            }
            l.rt("fogu_chan_free", &[Ty::I64], Ty::Unit, vec![Value::Param(0)]);
            l.terminate(Term::Br(end));
            l.cur = end;
        });
        (id, name)
    }

    /// The entry of a task: reads the arguments from a block, frees it and calls.
    fn task_function(&mut self, target: usize, kept: bool) -> String {
        if let Some(name) = self.m.tasks.get(&(target, kept)) {
            return name.clone();
        }
        let name = format!("{}${target}", if kept { "$task" } else { "$spawn" });
        self.m.tasks.insert((target, kept), name.clone());
        let params = self.signatures[target].clone();
        let callee_name = self.names[target].clone();
        let ret = self.returns[target];
        self.generate(&name, |l| {
            let mut args = Vec::new();
            for (k, &p) in params.iter().enumerate() {
                let addr = l.field_addr(Value::Param(0), k);
                args.push(l.peek(p, addr));
            }
            let handle = kept.then(|| l.task_handle(params.len()));
            l.rt("fogu_struct_drop", &[Ty::I64], Ty::Unit, vec![Value::Param(0)]);
            l.run(target, callee_name, args, ret, handle, |_| {});
        });
        name
    }

    /// The handle, which goes after the arguments.
    fn task_handle(&mut self, arguments: usize) -> Value {
        let addr = self.field_addr(Value::Param(0), arguments);
        self.peek_raw(addr)
    }

    /// The call of a task, what is freed after it, and what is done with its result.
    fn run(&mut self, callee: usize, name: String, args: Vec<Value>, ret: Type, handle: Option<Value>, after: impl FnOnce(&mut Self)) {
        let dst = (ir_ty(ret) != Ty::Unit).then(|| self.temp());
        self.emit(Inst::Call { dst, callee, name, args });
        let value = dst.map(Value::Temp);
        let Some(handle) = handle else {
            if let Some(v) = value.filter(|_| ret.is_owned()) {
                self.free(ret, v);
            }
            return after(self);
        };
        // collected right away, before any other call
        let error = matches!(ret, Type::Fallible(_)).then(|| self.rt("fogu_err_take", &[], Ty::Str, vec![]));
        after(self);
        self.deliver(ret, value, error, handle);
    }

    fn receive(&mut self, channel: Value, item: Type) -> Value {
        let name = if ir_ty(item) == Ty::Str { "fogu_chan_receive_s" } else { "fogu_chan_receive" };
        self.rt(name, &[Ty::I64], ir_ty(item), vec![channel])
    }

    fn select_statement(&mut self, cases: &[TCase], default: Option<&Vec<TStmt>>) {
        let mark = self.held.len();
        let mut channels = Vec::new();
        let mut sent = Vec::new();
        // all the operations are evaluated first: one of them may leave the function with `?`
        let mut operations = Vec::new();
        for (i, case) in cases.iter().enumerate() {
            operations.push(match &case.op {
                TOp::Receive(c, _) => {
                    let h = self.operand(c);
                    channels.push((c, h.clone()));
                    ("fogu_select_receive", vec![Ty::I64; 3], vec![h])
                }
                TOp::Send(c, v) => {
                    let h = self.operand(c);
                    channels.push((c, h.clone()));
                    let value = self.operand(v);
                    sent.push((i, v.ty, value.clone()));
                    let name = if ir_ty(v.ty) == Ty::Str { "fogu_select_send_s" } else { "fogu_select_send" };
                    (name, vec![Ty::I64, Ty::I64, Ty::I64, ir_ty(v.ty)], vec![h, value])
                }
                TOp::Task(t) => ("fogu_select_task", vec![Ty::I64; 3], vec![self.expr(t)]),
                TOp::Timeout(d) => ("fogu_select_timeout", vec![Ty::I64; 3], vec![self.expr(d)]),
            });
        }
        let n = Value::ConstInt(cases.len() as i64, Ty::I64);
        let s = self.rt("fogu_select_new", &[Ty::I64], Ty::I64, vec![n]);
        for (i, (name, types, values)) in operations.into_iter().enumerate() {
            let mut args = vec![s.clone(), Value::ConstInt(i as i64, Ty::I64)];
            args.extend(values);
            self.rt(name, &types, Ty::Unit, args);
        }
        self.held.truncate(mark);
        let fallback = Value::ConstInt(i64::from(default.is_some()), Ty::I64);
        let chosen = self.rt("fogu_select_wait", &[Ty::I64, Ty::I64], Ty::I64, vec![s.clone(), fallback]);
        // what did not get sent still belongs to this task
        for (i, ty, value) in sent {
            let same = self.cmp(CmpKind::Eq, Ty::I64, chosen.clone(), Value::ConstInt(i as i64, Ty::I64));
            let (skip, drop) = (self.new_block(), self.new_block());
            self.terminate(Term::CondBr { cond: same, then_bb: skip, else_bb: drop });
            self.cur = drop;
            self.free(ty, value);
            self.terminate(Term::Br(skip));
            self.cur = skip;
        }
        let end = self.new_block();
        for (i, case) in cases.iter().enumerate() {
            let same = self.cmp(CmpKind::Eq, Ty::I64, chosen.clone(), Value::ConstInt(i as i64, Ty::I64));
            let (body, next) = (self.new_block(), self.new_block());
            self.terminate(Term::CondBr { cond: same, then_bb: body, else_bb: next });
            self.cur = body;
            let received = match &case.op {
                TOp::Receive(_, p) => {
                    let Place::Local(slot) = *p else { unreachable!("checked: a local") };
                    let t = self.types[slot];
                    let name = if ir_ty(t) == Ty::Str { "fogu_select_received_s" } else { "fogu_select_received" };
                    Some((*p, self.rt(name, &[Ty::I64], ir_ty(t), vec![s.clone()])))
                }
                _ => None,
            };
            self.end_select(&s, &channels);
            if let Some((p, v)) = received {
                self.declare(p, v);
            }
            self.stmts(&case.body);
            self.terminate(Term::Br(end));
            self.cur = next;
        }
        self.end_select(&s, &channels);
        if let Some(body) = default {
            self.stmts(body);
        }
        self.terminate(Term::Br(end));
        self.cur = end;
    }

    fn end_select(&mut self, s: &Value, channels: &[(&TExpr, Value)]) {
        self.rt("fogu_select_free", &[Ty::I64], Ty::Unit, vec![s.clone()]);
        for (e, v) in channels {
            self.release(e, v.clone());
        }
    }

    /// Generates (once per type) the function that frees or prints a map.
    fn map_function(&mut self, map: Type, print: bool) -> (usize, String) {
        let cache = if print { &self.m.map_prints } else { &self.m.map_drops };
        if let Some(&id) = cache.get(&map) {
            return (id, self.m.funcs[id].name.clone());
        }
        let Type::Map(key, value) = map else { unreachable!("checked: a map") };
        let (key, value) = (*key, *value);
        let id = self.m.funcs.len();
        let name = format!("{}$map${id}", if print { "print" } else { "drop" });
        let shell = Func {
            name: name.clone(),
            external: false,
            fallible: false,
                live: Vec::new(),
            params: vec![Ty::I64],
            ret: Ty::Unit,
            slots: Vec::new(),
            slot_names: Vec::new(),
            ntemps: 0,
            blocks: vec![Block::default()],
        };
        self.m.funcs.push(shell.clone());
        if print {
            self.m.map_prints.insert(map, id);
        } else {
            self.m.map_drops.insert(map, id);
        }
        let no_boxed = HashSet::new();
        let mut l = FnLower {
            m: &mut *self.m,
            names: self.names,
            signatures: self.signatures,
            returns: self.returns,
            owned_slots: HashSet::new(),
            boxed: &no_boxed,
            types: Vec::new(),
            externs: self.externs,
            global_types: self.global_types,
            drops: self.drops,
            place: self.place,
            span: self.span,
            f: shell,
            cur: 0,
            loops: Vec::new(),
            held: Vec::new(),
            settled: HashMap::new(),
            copying: false,
            ret: None,
        };
        let some = l.cmp(CmpKind::Ne, Ty::I64, Value::Param(0), Value::ConstInt(0, Ty::I64));
        let (start, end) = (l.new_block(), l.new_block());
        l.terminate(Term::CondBr { cond: some, then_bb: start, else_bb: end });
        l.cur = start;
        if print {
            l.text("{");
        }
        if print || value.is_owned() {
            l.count("fogu_map_len", Value::Param(0), |l, i| {
                if print {
                    let first = l.cmp(CmpKind::Eq, Ty::I64, i.clone(), Value::ConstInt(0, Ty::I64));
                    let (comma, item) = (l.new_block(), l.new_block());
                    l.terminate(Term::CondBr { cond: first, then_bb: item, else_bb: comma });
                    l.cur = comma;
                    l.text(", ");
                    l.terminate(Term::Br(item));
                    l.cur = item;
                    let k = l.map_key(Value::Param(0), key, i.clone());
                    l.print_value(key, k);
                    l.text(": ");
                }
                let addr = l.map_value_at(Value::Param(0), i);
                let v = l.peek(value, addr);
                if print {
                    l.print_value(value, v);
                } else {
                    l.free(value, v);
                }
            });
        }
        if print {
            l.text("}");
        } else {
            l.rt("fogu_map_free", &[Ty::I64], Ty::Unit, vec![Value::Param(0)]);
        }
        l.terminate(Term::Br(end));
        l.cur = end;
        l.terminate(Term::Ret(None));
        let done = l.f;
        self.m.funcs[id] = done;
        (id, name)
    }

    /// Loop from 0 to the length of `object`.
    fn count(&mut self, len: &str, object: Value, body: impl FnOnce(&mut Self, Value)) {
        let counter = self.slot(Ty::I64, "$count");
        self.emit(Inst::Store { slot: counter, val: Value::ConstInt(0, Ty::I64) });
        let (head, inside, exit) = (self.new_block(), self.new_block(), self.new_block());
        self.terminate(Term::Br(head));
        self.cur = head;
        let i = self.load(counter);
        let n = self.rt(len, &[Ty::I64], Ty::I64, vec![object]);
        let more = self.cmp(CmpKind::Lt, Ty::I64, i, n);
        self.terminate(Term::CondBr { cond: more, then_bb: inside, else_bb: exit });
        self.cur = inside;
        let i = self.load(counter);
        body(self, i);
        let i = self.load(counter);
        let next = self.rt("__fogu_add", &[Ty::I64, Ty::I64], Ty::I64, vec![i, Value::ConstInt(1, Ty::I64)]);
        self.emit(Inst::Store { slot: counter, val: next });
        self.terminate(Term::Br(head));
        self.cur = exit;
    }

    fn map_key(&mut self, map: Value, key: Type, i: Value) -> Value {
        let addr = self.rt("fogu_map_key_addr", &[Ty::I64, Ty::I64], Ty::I64, vec![map, i]);
        self.peek(key, addr)
    }

    fn map_value_at(&mut self, map: Value, i: Value) -> Value {
        self.rt("fogu_map_value_addr", &[Ty::I64, Ty::I64], Ty::I64, vec![map, i])
    }

    /// A key as a 64-bit integer, for the runtime.
    /// Computes, from left to right, the indexes and keys that lead to `place`. Their code may change or free what
    /// contains the place, so the containers are only read when every one of them has its value.
    fn settle(&mut self, place: &TExpr) {
        match &place.kind {
            TKind::Field(o, _) | TKind::FieldAddr(o, _) | TKind::Deref(o) => self.settle(o),
            TKind::Index(o, i) | TKind::IndexAddr(o, i) | TKind::KeyAt(o, i) => {
                self.settle(o);
                let v = self.operand(i);
                self.settled.insert(&**i, v);
            }
            _ => {}
        }
    }

    /// The same, and then `arg`, that says where in `place` or what goes there.
    fn settle_with(&mut self, place: &TExpr, arg: &TExpr) {
        let mark = self.held.len();
        self.settle(place);
        let v = self.operand(arg);
        self.settled.insert(arg, v);
        self.held.truncate(mark);
    }

    fn unsettled(&self, arg: &TExpr) -> bool {
        !self.settled.contains_key(&(arg as *const TExpr)) && disturbs(arg)
    }

    /// An index, a key or a value, that may have been computed before.
    fn index(&mut self, i: &TExpr) -> Value {
        let known = self.settled.remove(&(i as *const TExpr));
        known.unwrap_or_else(|| self.expr(i))
    }

    fn key(&mut self, k: &TExpr) -> (Value, Value) {
        let v = self.index(k);
        let raw = self.raw_key(k, &v);
        (v, raw)
    }

    /// The key of `map[k] = value`, which is evaluated before the value.
    fn key_before(&mut self, k: &TExpr, value: &TExpr) -> (Value, Value) {
        let mut v = self.operand(k);
        if copies_key(k, value) {
            v = self.rt("fogu_str_copy", &[Ty::Str], Ty::Str, vec![v]);
            self.held.push((Held::Owned(Type::String), v.clone()));
        }
        let raw = self.raw_key(k, &v);
        (v, raw)
    }

    fn release_key(&mut self, k: &TExpr, value: &TExpr, v: Value) {
        if copies_key(k, value) {
            self.free(Type::String, v);
        } else {
            self.release(k, v);
        }
    }

    fn raw_key(&mut self, k: &TExpr, v: &Value) -> Value {
        self.raw(k.ty, v)
    }

    fn raw(&mut self, t: Type, v: &Value) -> Value {
        if t.is_text() {
            self.rt("__fogu_p2i", &[Ty::Str], Ty::I64, vec![v.clone()])
        } else if t == Type::Bool {
            self.rt("__fogu_b2i", &[Ty::Bool], Ty::I64, vec![v.clone()])
        } else {
            v.clone()
        }
    }

    /// Copy of a value read from a map (text has to be duplicated).
    fn copied(&mut self, t: Type, v: Value) -> Value {
        if t.is_shared() {
            return self.copy(t, v);
        }
        if t == Type::String {
            self.rt("fogu_str_copy", &[Ty::Str], Ty::Str, vec![v])
        } else {
            v
        }
    }

    /// Address of `obj[index]`: by position in a list, by key in a map.
    fn at(&mut self, obj: &TExpr, index: &TExpr) -> Value {
        if !matches!(obj.ty, Type::Map(..)) {
            return self.element(obj, index);
        }
        let h = self.expr(obj);
        // the value of `for k, v`: the walk knows where it is
        if let TKind::KeyAt(_, i) = &index.kind {
            let i = self.index(i);
            return self.map_value_at(h, i);
        }
        let (k, raw) = self.key(index);
        self.span = index.span;
        let addr = self.rt("fogu_map_at", &[Ty::I64, Ty::I64], Ty::I64, vec![h, raw]);
        self.release(index, k);
        addr
    }

    fn text(&mut self, s: &str) {
        let v = self.m.string(s);
        self.rt("fogu_print_str", &[Ty::Str], Ty::Unit, vec![v]);
    }

    /// Walks the list; `body` receives the index and the address of each element.
    fn each(&mut self, list: Value, body: impl FnOnce(&mut Self, Value, Value)) {
        let counter = self.slot(Ty::I64, "$each");
        self.emit(Inst::Store { slot: counter, val: Value::ConstInt(0, Ty::I64) });
        let (head, inside, exit) = (self.new_block(), self.new_block(), self.new_block());
        self.terminate(Term::Br(head));
        self.cur = head;
        let i = self.load(counter);
        let n = self.rt("__fogu_list_len", &[Ty::I64], Ty::I64, vec![list.clone()]);
        let more = self.cmp(CmpKind::Lt, Ty::I64, i, n);
        self.terminate(Term::CondBr { cond: more, then_bb: inside, else_bb: exit });
        self.cur = inside;
        let i = self.load(counter);
        let addr = self.rt("__fogu_list_at", &[Ty::I64, Ty::I64], Ty::I64, vec![list, i.clone()]);
        body(self, i, addr);
        let i = self.load(counter);
        let next = self.rt("__fogu_add", &[Ty::I64, Ty::I64], Ty::I64, vec![i, Value::ConstInt(1, Ty::I64)]);
        self.emit(Inst::Store { slot: counter, val: next });
        self.terminate(Term::Br(head));
        self.cur = exit;
    }

    fn print_value(&mut self, ty: Type, v: Value) {
        match ty {
            Type::Optional(inner) => {
                let some = self.present(ty, v.clone());
                let (yes, no, end) = (self.new_block(), self.new_block(), self.new_block());
                self.terminate(Term::CondBr { cond: some, then_bb: yes, else_bb: no });
                self.cur = yes;
                let value = if ty.is_boxed_optional() { self.peek(*inner, v) } else { v };
                self.print_value(*inner, value);
                self.terminate(Term::Br(end));
                self.cur = no;
                self.text("nil");
                self.terminate(Term::Br(end));
                self.cur = end;
                Value::Unit
            }
            Type::Any => self.rt("fogu_any_print", &[Ty::I64], Ty::Unit, vec![v]),
            Type::Bytes => self.rt("fogu_print_bytes", &[Ty::I64], Ty::Unit, vec![v]),
            Type::Error => self.rt("fogu_print_error", &[Ty::Str], Ty::Unit, vec![v]),
            Type::Sized(IntKind::U64 | IntKind::Usize) => self.rt("fogu_print_uint", &[Ty::I64], Ty::Unit, vec![v]),
            Type::Duration => self.rt("fogu_print_duration", &[Ty::I64], Ty::Unit, vec![v]),
            Type::Char => self.rt("fogu_print_char", &[Ty::I64], Ty::Unit, vec![v]),
            Type::Int | Type::Sized(_) => self.rt("fogu_print_int", &[Ty::I64], Ty::Unit, vec![v]),
            Type::Float | Type::F32 => self.rt("fogu_print_float", &[Ty::F64], Ty::Unit, vec![v]),
            Type::Bool => {
                let v = self.rt("__fogu_b2i", &[Ty::Bool], Ty::I64, vec![v]);
                self.rt("fogu_print_bool", &[Ty::I64], Ty::Unit, vec![v])
            }
            Type::List(elem) | Type::Array(elem, _) => {
                let (callee, name) = self.list_function(*elem, true);
                self.emit(Inst::Call { dst: None, callee, name, args: vec![v] });
                Value::Unit
            }
            Type::Map(..) => {
                let (callee, name) = self.map_function(ty, true);
                self.emit(Inst::Call { dst: None, callee, name, args: vec![v] });
                Value::Unit
            }
            Type::Union(_) => {
                let (callee, name) = self.union_function(UnionFn::Print, ty);
                self.emit(Inst::Call { dst: None, callee, name, args: vec![v] });
                Value::Unit
            }
            _ => self.rt("fogu_print_str", &[Ty::Str], Ty::Unit, vec![v]),
        };
    }

    // A union is the address of a cell of two words: the tag of the member, and its value.

    /// A new cell with the value `v` of the member `t`.
    fn make_cell(&mut self, t: Type, v: Value) -> Value {
        let cell = self.rt("fogu_struct_new", &[Ty::I64], Ty::I64, vec![Value::ConstInt(2, Ty::I64)]);
        let tag = self.m.tag(t);
        self.poke_raw(cell.clone(), Value::ConstInt(tag, Ty::I64));
        let at = self.field_addr(cell.clone(), 1);
        self.poke(t, at, v);
        cell
    }

    /// Runs `body` if the tag is that of `t`, and goes on after it in any case.
    fn when_tag(&mut self, tag: Value, t: Type, body: impl FnOnce(&mut Self)) {
        let id = self.m.tag(t);
        let same = self.cmp(CmpKind::Eq, Ty::I64, tag, Value::ConstInt(id, Ty::I64));
        let (yes, next) = (self.new_block(), self.new_block());
        self.terminate(Term::CondBr { cond: same, then_bb: yes, else_bb: next });
        self.cur = yes;
        body(self);
        self.terminate(Term::Br(next));
        self.cur = next;
    }

    /// Runs `body` for the member that the tag names; the last member is what remains.
    fn switch(&mut self, tag: Value, members: &[Type], mut body: impl FnMut(&mut Self, Type)) {
        let end = self.new_block();
        for (i, &m) in members.iter().enumerate() {
            if i + 1 < members.len() {
                let id = self.m.tag(m);
                let same = self.cmp(CmpKind::Eq, Ty::I64, tag.clone(), Value::ConstInt(id, Ty::I64));
                let (yes, next) = (self.new_block(), self.new_block());
                self.terminate(Term::CondBr { cond: same, then_bb: yes, else_bb: next });
                self.cur = yes;
                body(self, m);
                self.terminate(Term::Br(end));
                self.cur = next;
            } else {
                body(self, m);
                self.terminate(Term::Br(end));
            }
        }
        self.cur = end;
    }

    /// The function that frees, prints, gives the text of or compares the values of a union type.
    fn union_function(&mut self, what: UnionFn, t: Type) -> (usize, String) {
        if let Some(&id) = self.m.unions.get(&(what, t)) {
            return (id, self.m.funcs[id].name.clone());
        }
        let id = self.m.funcs.len();
        // registered before its body: a type may refer to itself
        self.m.unions.insert((what, t), id);
        let members = t.members().expect("checked: a union");
        let name = format!("{}$union${id}", match what {
            UnionFn::Drop => "drop",
            UnionFn::Print => "print",
            UnionFn::Text => "text",
            UnionFn::Equal => "equal",
        });
        let (params, ret) = match what {
            UnionFn::Drop | UnionFn::Print => (vec![Ty::I64], Ty::Unit),
            UnionFn::Text => (vec![Ty::I64], Ty::Str),
            UnionFn::Equal => (vec![Ty::I64, Ty::I64], Ty::Bool),
        };
        let cell = Value::Param(0);
        self.generate_with(&name, params, ret, |l| match what {
            UnionFn::Drop => l.if_some(|l| {
                let tag = l.peek_raw(cell.clone());
                let at = l.field_addr(cell.clone(), 1);
                for &m in members.iter().filter(|m| m.is_owned()) {
                    l.when_tag(tag.clone(), m, |l| {
                        let v = l.peek(m, at.clone());
                        l.free(m, v);
                    });
                }
                l.rt("fogu_struct_drop", &[Ty::I64], Ty::Unit, vec![cell.clone()]);
            }),
            UnionFn::Print => {
                let tag = l.peek_raw(cell.clone());
                let at = l.field_addr(cell.clone(), 1);
                l.switch(tag, members, |l, m| {
                    let v = l.peek(m, at.clone());
                    l.print_value(m, v);
                });
            }
            UnionFn::Text => {
                let tag = l.peek_raw(cell.clone());
                let at = l.field_addr(cell.clone(), 1);
                let slot = l.slot(Ty::Str, "$text");
                l.switch(tag, members, |l, m| {
                    let v = l.peek(m, at.clone());
                    let text = l.convert(m, Type::String, v);
                    l.emit(Inst::Store { slot, val: text });
                });
                let text = l.load(slot);
                l.terminate(Term::Ret(Some(text)));
            }
            UnionFn::Equal => {
                let other = Value::Param(1);
                let tag = l.peek_raw(cell.clone());
                let theirs = l.peek_raw(other.clone());
                let same = l.cmp(CmpKind::Eq, Ty::I64, tag.clone(), theirs);
                let (yes, no) = (l.new_block(), l.new_block());
                l.terminate(Term::CondBr { cond: same, then_bb: yes, else_bb: no });
                l.cur = no;
                l.terminate(Term::Ret(Some(Value::ConstBool(false))));
                l.cur = yes;
                let (a, b) = (l.field_addr(cell.clone(), 1), l.field_addr(other.clone(), 1));
                let slot = l.slot(Ty::Bool, "$equal");
                l.switch(tag, members, |l, m| {
                    let x = l.peek(m, a.clone());
                    let y = l.peek(m, b.clone());
                    let r = l.binary(BinOp::Eq, m, x, y);
                    l.emit(Inst::Store { slot, val: r });
                });
                let r = l.load(slot);
                l.terminate(Term::Ret(Some(r)));
            }
        });
        (id, name)
    }

    /// Is the union `v` (of type `ty`) one of `members`, or `nil` when `nil`?
    fn is_case(&mut self, ty: Type, v: Value, members: &[Type], nil: bool) -> Value {
        let slot = self.slot(Ty::Bool, "$is");
        self.emit(Inst::Store { slot, val: Value::ConstBool(false) });
        let end = self.new_block();
        if let Type::Optional(_) = ty {
            let some = self.present(ty, v.clone());
            let (yes, no) = (self.new_block(), self.new_block());
            self.terminate(Term::CondBr { cond: some, then_bb: yes, else_bb: no });
            self.cur = no;
            self.emit(Inst::Store { slot, val: Value::ConstBool(nil) });
            self.terminate(Term::Br(end));
            self.cur = yes;
        }
        let tag = self.peek_raw(v);
        for &m in members {
            let id = self.m.tag(m);
            let same = self.cmp(CmpKind::Eq, Ty::I64, tag.clone(), Value::ConstInt(id, Ty::I64));
            let (hit, next) = (self.new_block(), self.new_block());
            self.terminate(Term::CondBr { cond: same, then_bb: hit, else_bb: next });
            self.cur = hit;
            self.emit(Inst::Store { slot, val: Value::ConstBool(true) });
            self.terminate(Term::Br(end));
            self.cur = next;
        }
        self.terminate(Term::Br(end));
        self.cur = end;
        self.load(slot)
    }

    fn contains(&mut self, list: Value, elem: Type, wanted: Value) -> Value {
        let found = self.slot(Ty::Bool, "$found");
        self.emit(Inst::Store { slot: found, val: Value::ConstBool(false) });
        self.each(list, |l, _, addr| {
            let v = l.peek(elem, addr);
            let same = l.binary(BinOp::Eq, elem, v, wanted);
            let (yes, no) = (l.new_block(), l.new_block());
            l.terminate(Term::CondBr { cond: same, then_bb: yes, else_bb: no });
            l.cur = yes;
            l.emit(Inst::Store { slot: found, val: Value::ConstBool(true) });
            l.terminate(Term::Br(no));
            l.cur = no;
        });
        self.load(found)
    }

    fn element(&mut self, list: &TExpr, index: &TExpr) -> Value {
        let h = self.expr(list);
        let i = self.index(index);
        self.span = index.span;
        self.rt("__fogu_list_at", &[Ty::I64, Ty::I64], Ty::I64, vec![h, i])
    }

    fn field_addr(&mut self, object: Value, index: usize) -> Value {
        let at = Value::ConstInt(index as i64, Ty::I64);
        self.rt("__fogu_offset.8", &[Ty::I64, Ty::I64], Ty::I64, vec![object, at])
    }

    /// Frees the value of `e` if it is temporary text, after it is used.
    fn release(&mut self, e: &TExpr, v: Value) {
        if matches!((&e.kind, e.ty), (TKind::FromAny(..), Type::Ref(..))) {
            self.rt("fogu_any_returned", &[Ty::I64], Ty::Unit, vec![v]);
        } else if let TKind::TempRef(inner) = &e.kind {
            let object = self.peek(inner.ty, v.clone());
            self.free(inner.ty, object);
            self.rt("fogu_cell_drop", &[Ty::I64], Ty::Unit, vec![v]);
        } else if e.ty.is_owned() && !is_place(e) {
            self.free(e.ty, v);
        }
    }

    fn drop_places(&mut self, places: &[Place]) {
        if places.iter().any(|p| matches!(p, Place::Global(g) if self.m.owned_globals.contains(g))) {
            // the end of `main`: the tasks of other cores may be reading them
            self.rt("fogu_tasks_end", &[], Ty::Unit, vec![]);
        }
        for &p in places {
            let owned = match p {
                Place::Local(s) => self.owned_slots.contains(&s),
                Place::Global(g) => self.m.owned_globals.contains(&g),
            };
            if owned {
                let t = match p {
                    Place::Local(s) => self.types[s],
                    Place::Global(g) => self.global_types[g],
                };
                let v = self.read(p);
                self.free(t, v);
            }
            if let Place::Local(s) = p {
                if self.boxed.contains(&s) {
                    let cell = self.load(s);
                    self.rt("fogu_cell_drop", &[Ty::I64], Ty::Unit, vec![cell]);
                }
            }
        }
    }

    fn cmp(&mut self, op: CmpKind, ty: Ty, lhs: Value, rhs: Value) -> Value {
        let dst = self.temp();
        self.emit(Inst::Cmp { dst, op, ty, lhs, rhs });
        Value::Temp(dst)
    }

    /// Evaluates `a` or `b` depending on `c`, joining the result in a slot.
    fn select(&mut self, c: Value, ty: Ty, a: &TExpr, b: &TExpr) -> Value {
        let slot = self.slot(ty, "$sel");
        let (then_bb, else_bb, end) = (self.new_block(), self.new_block(), self.new_block());
        self.terminate(Term::CondBr { cond: c, then_bb, else_bb });
        for (bb, e) in [(then_bb, a), (else_bb, b)] {
            self.cur = bb;
            let val = self.expr(e);
            self.emit(Inst::Store { slot, val });
            self.terminate(Term::Br(end));
        }
        self.cur = end;
        self.load(slot)
    }

    fn owns(&self, place: Place) -> bool {
        match place {
            Place::Local(s) => self.owned_slots.contains(&s),
            Place::Global(g) => self.m.owned_globals.contains(&g),
        }
    }

    /// `+=` on the `String` at `addr`, with `more`, whose value is `v`.
    fn append(&mut self, addr: Value, more: &TExpr, v: Value) {
        let old = self.peek(Type::String, addr.clone());
        let new = self.rt("fogu_str_append", &[Ty::Str, Ty::Str], Ty::Str, vec![old, v.clone()]);
        self.poke(Type::String, addr, new);
        self.release(more, v);
    }

    /// Evaluates an operand that waits for the following ones: if it is an owned value,
    /// a later `?` has to free it.
    fn operand(&mut self, e: &TExpr) -> Value {
        let v = self.expr(e);
        match &e.kind {
            TKind::TempRef(inner) => self.held.push((Held::Temp(inner.ty), v.clone())),
            _ if e.ty.is_owned() && !is_place(e) => self.held.push((Held::Owned(e.ty), v.clone())),
            _ => {}
        }
        v
    }

    /// `nil` of a `T?`.
    fn none(&mut self, inner: Type) -> Value {
        if ir_ty(Type::Optional(Box::leak(Box::new(inner)))) == Ty::Str {
            self.rt("fogu_str_none", &[], Ty::Str, vec![])
        } else {
            Value::ConstInt(0, Ty::I64)
        }
    }

    /// Is the value not `nil`?
    fn present(&mut self, t: Type, v: Value) -> Value {
        let raw = if ir_ty(t) == Ty::Str { self.rt("__fogu_p2i", &[Ty::Str], Ty::I64, vec![v]) } else { v };
        self.cmp(CmpKind::Ne, Ty::I64, raw, Value::ConstInt(0, Ty::I64))
    }

    /// Value that accompanies a propagated error.
    fn zero(&mut self, t: Type) -> Value {
        match t {
            Type::Float | Type::F32 => self.float(0.0),
            Type::Bool => Value::ConstBool(false),
            Type::Str => self.m.string(""),
            Type::String => {
                let empty = self.m.string("");
                self.rt("fogu_str_copy", &[Ty::Str], Ty::Str, vec![empty])
            }
            Type::Bytes => self.rt("fogu_bytes_zeros", &[Ty::I64], Ty::I64, vec![Value::ConstInt(0, Ty::I64)]),
            Type::Error => self.rt("fogu_str_none", &[], Ty::Str, vec![]),
            Type::Optional(inner) => self.none(*inner),
            _ => Value::ConstInt(0, Ty::I64),
        }
    }

    /// `f()?`: on error, frees everything that is alive and exits.
    fn propagate(&mut self, ty: Type, call: &TExpr, deferred: &[TStmt], places: &[Place]) -> Value {
        let v = self.expr(call);
        // a call that returns only `error` gives it as its value; a pair leaves it aside
        let only_error = call.ty == Type::Error;
        let err = if only_error { v.clone() } else { self.rt("fogu_err_take", &[], Ty::Str, vec![]) };
        let raw = self.rt("__fogu_p2i", &[Ty::Str], Ty::I64, vec![err.clone()]);
        let failed = self.cmp(CmpKind::Ne, Ty::I64, raw, Value::ConstInt(0, Ty::I64));
        let (out, on) = (self.new_block(), self.new_block());
        self.terminate(Term::CondBr { cond: failed, then_bb: out, else_bb: on });
        self.cur = out;
        if ty.is_owned() && !only_error {
            self.free(ty, v.clone());
        }
        for k in (0..self.held.len()).rev() {
            let (held, value) = self.held[k].clone();
            match held {
                Held::Owned(t) => self.free(t, value),
                Held::Temp(t) => {
                    let inner = self.peek(t, value.clone());
                    self.free(t, inner);
                    self.rt("fogu_cell_drop", &[Ty::I64], Ty::Unit, vec![value]);
                }
                Held::Cell => {
                    self.rt("fogu_cell_drop", &[Ty::I64], Ty::Unit, vec![value]);
                }
            }
        }
        let held = std::mem::take(&mut self.held);
        self.stmts(deferred);
        self.held = held;
        self.drop_places(places);
        match self.ret {
            None => {
                let place = self.m.string(&(self.place)(call.span));
                self.rt("fogu_die_at", &[Ty::Str, Ty::Str], Ty::Unit, vec![err, place]);
                self.terminate(Term::Unreachable);
            }
            Some(Type::Error) => self.terminate(Term::Ret(Some(err))),
            Some(ret) => {
                let Type::Fallible(value) = ret else { unreachable!("checked: '?' in a function that returns an error") };
                let zero = (*value != Type::Unit).then(|| self.zero(*value));
                self.rt("fogu_err_set", &[Ty::Str], Ty::Unit, vec![err]);
                self.terminate(Term::Ret(zero));
            }
        }
        self.cur = on;
        if only_error {
            Value::Unit
        } else {
            v
        }
    }

    fn expr(&mut self, e: &TExpr) -> Value {
        let around = std::mem::replace(&mut self.span, e.span);
        let v = self.compute(e);
        self.span = around;
        v
    }

    fn compute(&mut self, e: &TExpr) -> Value {
        match &e.kind {
            TKind::Nil => match e.ty {
                Type::Optional(inner) => self.none(*inner),
                Type::Any => Value::ConstInt(any::NIL, Ty::I64),
                _ => self.rt("fogu_str_none", &[], Ty::Str, vec![]),
            },
            TKind::ToAny(a) => {
                let v = self.expr(a);
                if is_place(a) { self.to_any(a.ty, v) } else { self.wrap(a.ty, v) }
            }
            TKind::FromAny(a, field, written_str) => {
                let v = self.expr(a);
                self.m.asked = if field.is_empty() { String::new() } else { format!(" for '{field}'") };
                self.m.written_str = *written_str;
                let r = self.from_any(e.ty, v.clone());
                self.release(a, v);
                r
            }
            TKind::Split(a) => {
                let v = self.expr(a);
                let r = self.rt("fogu_any_split", &[Ty::I64], Ty::I64, vec![v.clone()]);
                self.release(a, v);
                r
            }
            TKind::AnyCall(name, args) => self.any_call(name, args, e.ty),
            TKind::Some(a) => {
                let v = self.expr(a);
                if !e.ty.is_boxed_optional() {
                    return v;
                }
                let cell = self.rt("fogu_cell_new", &[], Ty::I64, vec![]);
                self.poke(a.ty, cell.clone(), v);
                cell
            }
            TKind::Unwrap(a) => {
                let cell = self.expr(a);
                self.peek(e.ty, cell)
            }
            TKind::CloneOpt(a) => {
                let v = self.expr(a);
                if e.ty.is_shared() || matches!(e.ty.inner(), Type::Fn(_)) {
                    self.share(e.ty.inner(), v.clone());
                    v
                } else if e.ty.is_boxed_optional() {
                    self.rt("fogu_opt_copy", &[Ty::I64], Ty::I64, vec![v])
                } else {
                    self.rt("fogu_str_maybe_copy", &[Ty::Str], Ty::Str, vec![v])
                }
            }
            TKind::Copy(a) => {
                let v = self.expr(a);
                self.copy(e.ty, v)
            }
            TKind::MakeChan(capacity) => {
                let n = self.expr(capacity);
                self.rt("fogu_chan_new", &[Ty::I64], Ty::I64, vec![n])
            }
            TKind::Recv(channel) => {
                let h = self.expr(channel);
                if let Type::Task(result) = channel.ty {
                    return self.result(h, *result);
                }
                let v = self.receive(h.clone(), e.ty);
                self.release(channel, h);
                v
            }
            TKind::Spawn(call, name, work) => self.spawn(call, Some(name), *work),
            TKind::Close(channel) => {
                let h = self.expr(channel);
                self.rt("fogu_chan_close", &[Ty::I64], Ty::Unit, vec![h.clone()]);
                self.release(channel, h);
                Value::Unit
            }
            TKind::Coalesce(a, b) => {
                let v = self.expr(a);
                let some = self.present(a.ty, v.clone());
                let slot = self.slot(ir_ty(e.ty), "$or");
                let (yes, no, end) = (self.new_block(), self.new_block(), self.new_block());
                self.terminate(Term::CondBr { cond: some, then_bb: yes, else_bb: no });
                self.cur = yes;
                let value = if a.ty.is_boxed_optional() && !e.ty.is_boxed_optional() {
                    let value = self.peek(e.ty, v.clone());
                    self.free(a.ty, v);
                    value
                } else {
                    v
                };
                self.emit(Inst::Store { slot, val: value });
                self.terminate(Term::Br(end));
                self.cur = no;
                let other = self.expr(b);
                self.emit(Inst::Store { slot, val: other });
                self.terminate(Term::Br(end));
                self.cur = end;
                self.load(slot)
            }
            TKind::MakeError(message, code) => {
                // of the errors of the library, what matters is where the program asked for it
                let place = Some((self.place)(e.span)).filter(|p| !p.starts_with("fogu:"));
                if code.is_none() && place.is_none() {
                    return self.expr(message);
                }
                let text = self.expr(message);
                let v = match code {
                    Some(code) => self.expr(code),
                    None => self.m.string(""),
                };
                let place = self.m.string(place.as_deref().unwrap_or_default());
                let made = self.rt("fogu_error_new", &[Ty::Str, Ty::Str, Ty::Str], Ty::Str, vec![text, v.clone(), place]);
                if let Some(code) = code {
                    self.release(code, v);
                }
                made
            }
            TKind::ErrorCode(a) => {
                let v = self.expr(a);
                self.rt("fogu_error_code", &[Ty::Str], Ty::Str, vec![v])
            }
            TKind::IsSome(a) => {
                let v = self.expr(a);
                let some = self.present(a.ty, v.clone());
                self.release(a, v);
                some
            }
            TKind::ErrorMessage(a) => {
                let v = self.expr(a);
                self.rt("fogu_error_message", &[Ty::Str], Ty::Str, vec![v])
            }
            TKind::Try(call, deferred, places) => self.propagate(e.ty, call, deferred, places),
            TKind::Wrap(a) => {
                let v = self.expr(a);
                let Type::Optional(inner) = a.ty else { return self.make_cell(a.ty, v) };
                // `nil` stays `nil`
                let slot = self.slot(Ty::I64, "$wrap");
                self.emit(Inst::Store { slot, val: Value::ConstInt(0, Ty::I64) });
                let some = self.present(a.ty, v.clone());
                let (yes, end) = (self.new_block(), self.new_block());
                self.terminate(Term::CondBr { cond: some, then_bb: yes, else_bb: end });
                self.cur = yes;
                let value = if a.ty.is_boxed_optional() {
                    let value = self.peek(*inner, v.clone());
                    self.rt("fogu_cell_drop", &[Ty::I64], Ty::Unit, vec![v]);
                    value
                } else {
                    v
                };
                let cell = self.make_cell(*inner, value);
                self.emit(Inst::Store { slot, val: cell });
                self.terminate(Term::Br(end));
                self.cur = end;
                self.load(slot)
            }
            TKind::IsCase(a, members, nil) => {
                let v = self.expr(a);
                let r = self.is_case(a.ty, v.clone(), members, *nil);
                self.release(a, v);
                r
            }
            TKind::CaseEq(u, w) => {
                let mark = self.held.len();
                let x = self.operand(u);
                let y = self.expr(w);
                self.held.truncate(mark);
                let t = if w.ty == Type::Str { Type::String } else { w.ty };
                let slot = self.slot(Ty::Bool, "$eq");
                self.emit(Inst::Store { slot, val: Value::ConstBool(false) });
                let tag = self.peek_raw(x.clone());
                self.when_tag(tag, t, |l| {
                    let at = l.field_addr(x.clone(), 1);
                    let mine = l.peek(t, at);
                    let r = l.binary(BinOp::Eq, t, mine, y.clone());
                    l.emit(Inst::Store { slot, val: r });
                });
                let r = self.load(slot);
                self.release(u, x);
                self.release(w, y);
                r
            }
            TKind::TypeName(a) => {
                let v = self.expr(a);
                let members = a.ty.members().expect("checked: a union");
                let slot = self.slot(Ty::Str, "$typeof");
                let nil = self.m.string("nil");
                self.emit(Inst::Store { slot, val: nil });
                let end = self.new_block();
                if let Type::Optional(_) = a.ty {
                    let some = self.present(a.ty, v.clone());
                    let yes = self.new_block();
                    self.terminate(Term::CondBr { cond: some, then_bb: yes, else_bb: end });
                    self.cur = yes;
                }
                let tag = self.peek_raw(v.clone());
                self.switch(tag, members, |l, m| {
                    let name = l.m.string(&case_name(m));
                    l.emit(Inst::Store { slot, val: name });
                });
                self.terminate(Term::Br(end));
                self.cur = end;
                let r = self.load(slot);
                self.release(a, v);
                r
            }
            TKind::Int(v) => Value::ConstInt(*v, Ty::I64),
            TKind::Float(v) => self.float(*v),
            TKind::Bool(b) => Value::ConstBool(*b),
            TKind::Str(s) => self.m.string(s),
            // a variable in a cell that is moved is not read again: this one has its value
            TKind::Load(Place::Local(s)) if self.boxed.contains(s) => {
                let cell = self.load(*s);
                self.peek_live(self.types[*s], cell)
            }
            TKind::Load(p) => self.read(*p),
            TKind::Move(p) => {
                let v = self.read(*p);
                let none = match ir_ty(e.ty) {
                    Ty::I64 => Value::ConstInt(0, Ty::I64),
                    _ => self.rt("fogu_str_none", &[], Ty::Str, vec![]),
                };
                self.write(*p, none);
                v
            }
            TKind::Neg(a) => {
                let v = self.expr(a);
                if a.ty.is_float() {
                    self.rt("__fogu_fneg", &[Ty::F64], Ty::F64, vec![v])
                } else {
                    let r = self.rt("__fogu_neg", &[Ty::I64], Ty::I64, vec![v]);
                    self.in_range(e.ty, r)
                }
            }
            TKind::Not(a) => {
                let val = self.expr(a);
                let dst = self.temp();
                self.emit(Inst::Not { dst, val });
                Value::Temp(dst)
            }
            TKind::Binary(op @ (BinOp::And | BinOp::Or), a, b) => {
                let c = self.expr(a);
                let constant = TExpr { kind: TKind::Bool(*op == BinOp::Or), ty: Type::Bool, span: e.span };
                if *op == BinOp::And {
                    self.select(c, Ty::Bool, b, &constant)
                } else {
                    self.select(c, Ty::Bool, &constant, b)
                }
            }
            TKind::Binary(op, a, b) => {
                let mark = self.held.len();
                let x = self.operand(a);
                let y = self.expr(b);
                self.held.truncate(mark);
                let r = self.binary(*op, a.ty, x.clone(), y.clone());
                self.release(a, x);
                self.release(b, y);
                r
            }
            TKind::Ternary(c, a, b) => {
                let c = self.expr(c);
                self.select(c, ir_ty(e.ty), a, b)
            }
            TKind::Block(body, value) => {
                self.stmts(body);
                self.read(Place::Local(*value))
            }
            TKind::Convert(a) => {
                let v = self.expr(a);
                let r = self.convert(a.ty, e.ty, v.clone());
                self.release(a, v);
                r
            }
            TKind::AddrOf(Place::Local(s)) => self.load(*s),
            TKind::AddrOf(Place::Global(_)) => unreachable!("checked: globals are never referenced"),
            TKind::Deref(p) => {
                let addr = self.expr(p);
                if let Type::Ptr(..) = p.ty { self.peek_at(p.ty, addr) } else { self.peek_live(e.ty, addr) }
            }
            TKind::TempRef(inner) => {
                let v = self.expr(inner);
                let cell = self.rt("fogu_cell_new", &[], Ty::I64, vec![]);
                self.poke(inner.ty, cell.clone(), v);
                cell
            }
            TKind::Bind(local, value, body) => {
                let v = self.expr(value);
                self.declare(Place::Local(*local), v.clone());
                // an address was taken: the variable is in a cell
                let held = if self.boxed.contains(local) {
                    (Held::Temp(value.ty), self.load(*local))
                } else {
                    (Held::Owned(value.ty), v)
                };
                let mark = self.held.len();
                self.held.push(held);
                let result = self.expr(body);
                self.held.truncate(mark);
                let object = self.read(Place::Local(*local));
                self.free(value.ty, object);
                if self.boxed.contains(local) {
                    let cell = self.load(*local);
                    self.rt("fogu_cell_drop", &[Ty::I64], Ty::Unit, vec![cell]);
                }
                result
            }
            TKind::ListNew(items) => {
                let n = Value::ConstInt(items.len() as i64, Ty::I64);
                let h = self.rt("fogu_list_new", &[Ty::I64], Ty::I64, vec![n]);
                self.held.push((Held::Owned(e.ty), h.clone()));
                for item in items {
                    let v = self.expr(item);
                    let addr = self.rt("__fogu_list_grow", &[Ty::I64], Ty::I64, vec![h.clone()]);
                    self.poke(item.ty, addr, v);
                }
                self.held.pop();
                h
            }
            TKind::Index(object, index) | TKind::IndexAddr(object, index) | TKind::KeyAt(object, index) | TKind::Remove(object, index)
                if self.unsettled(index) =>
            {
                self.settle_with(object, index);
                self.expr(e)
            }
            TKind::Index(..) if self.settled.contains_key(&(e as *const TExpr)) => self.index(e),
            TKind::Index(object, index) if object.ty == Type::Bytes => {
                let h = self.expr(object);
                let i = self.index(index);
                self.span = index.span;
                self.rt("__fogu_bytes_get", &[Ty::I64, Ty::I64], Ty::I64, vec![h, i])
            }
            TKind::Index(list, index) => {
                let addr = self.at(list, index);
                self.peek_live(e.ty, addr)
            }
            TKind::IndexAddr(list, index) => self.at(list, index),
            TKind::MapNew(entries) => {
                let Type::Map(key, _) = e.ty else { unreachable!("checked: a map") };
                let text = Value::ConstInt(i64::from(*key == Type::String), Ty::I64);
                let h = self.rt("fogu_map_new", &[Ty::I64], Ty::I64, vec![text]);
                self.held.push((Held::Owned(e.ty), h.clone()));
                for (k, v) in entries {
                    let mark = self.held.len();
                    let (kv, raw) = self.key_before(k, v);
                    let value = self.operand(v);
                    self.held.truncate(mark);
                    let addr = self.rt("fogu_map_put", &[Ty::I64, Ty::I64], Ty::I64, vec![h.clone(), raw]);
                    self.release_key(k, v, kv);
                    if v.ty.is_owned() {
                        let old = self.peek(v.ty, addr.clone());
                        self.free(v.ty, old);
                    }
                    self.poke(v.ty, addr, value);
                }
                self.held.pop();
                h
            }
            TKind::MapGet(map, k, default) if self.unsettled(k) || self.unsettled(default) => {
                let mark = self.held.len();
                self.settle(map);
                for arg in [k, default] {
                    let v = self.operand(arg);
                    self.settled.insert(&**arg, v);
                }
                self.held.truncate(mark);
                self.expr(e)
            }
            TKind::MapGet(map, k, default) => {
                let h = self.expr(map);
                let (kv, raw) = self.key(k);
                let addr = self.rt("fogu_map_find", &[Ty::I64, Ty::I64], Ty::I64, vec![h, raw]);
                self.release(k, kv);
                let other = self.index(default);
                let slot = self.slot(ir_ty(e.ty), "$get");
                let found = self.cmp(CmpKind::Ne, Ty::I64, addr.clone(), Value::ConstInt(0, Ty::I64));
                let (yes, no, end) = (self.new_block(), self.new_block(), self.new_block());
                self.terminate(Term::CondBr { cond: found, then_bb: yes, else_bb: no });
                self.cur = yes;
                let v = self.peek(e.ty, addr);
                let v = self.copied(e.ty, v);
                self.emit(Inst::Store { slot, val: v });
                self.terminate(Term::Br(end));
                self.cur = no;
                let v = self.copied(e.ty, other.clone());
                self.emit(Inst::Store { slot, val: v });
                self.terminate(Term::Br(end));
                self.cur = end;
                self.release(default, other);
                self.load(slot)
            }
            TKind::Remove(map, k) => {
                let Type::Map(_, value) = map.ty else { unreachable!("checked: a map") };
                let h = self.expr(map);
                let (kv, raw) = self.key(k);
                let addr = self.rt("fogu_map_remove", &[Ty::I64, Ty::I64], Ty::I64, vec![h, raw]);
                self.release(k, kv);
                let found = self.cmp(CmpKind::Ne, Ty::I64, addr.clone(), Value::ConstInt(0, Ty::I64));
                if value.is_owned() {
                    let (yes, end) = (self.new_block(), self.new_block());
                    self.terminate(Term::CondBr { cond: found.clone(), then_bb: yes, else_bb: end });
                    self.cur = yes;
                    let old = self.peek(*value, addr);
                    self.free(*value, old);
                    self.terminate(Term::Br(end));
                    self.cur = end;
                }
                found
            }
            TKind::Keys(map) | TKind::Values(map) => {
                let keys = matches!(e.kind, TKind::Keys(_));
                let item = e.ty.element().expect("checked: a list");
                let h = self.expr(map);
                let zero = Value::ConstInt(0, Ty::I64);
                let out = self.rt("fogu_list_new", &[Ty::I64], Ty::I64, vec![zero]);
                let list = out.clone();
                self.count("fogu_map_len", h.clone(), |l, i| {
                    let v = if keys {
                        l.map_key(h.clone(), item, i)
                    } else {
                        let addr = l.map_value_at(h.clone(), i);
                        l.peek(item, addr)
                    };
                    let v = l.copied(item, v);
                    let addr = l.rt("__fogu_list_grow", &[Ty::I64], Ty::I64, vec![list]);
                    l.poke(item, addr, v);
                });
                out
            }
            TKind::KeyAt(map, i) => {
                let h = self.expr(map);
                let i = self.index(i);
                let Type::Map(key, _) = map.ty else { return self.rt("fogu_text_this", &[Ty::I64], Ty::Str, vec![h]) };
                self.map_key(h, *key, i)
            }
            TKind::Push(object, value) | TKind::Contains(object, value) if self.unsettled(value) => {
                self.settle_with(object, value);
                self.expr(e)
            }
            TKind::Push(object, value) if object.ty == Type::Bytes => {
                let h = self.expr(object);
                let v = self.index(value);
                if value.ty == Type::Int {
                    self.rt("fogu_bytes_push", &[Ty::I64, Ty::I64], Ty::Unit, vec![h, v]);
                } else {
                    let other = self.peek(Type::Bytes, v.clone());
                    self.rt("fogu_bytes_append", &[Ty::I64, Ty::I64], Ty::Unit, vec![h, other]);
                    self.release(value, v);
                }
                Value::Unit
            }
            TKind::Push(list, value) => {
                let h = self.expr(list);
                let v = self.index(value);
                let addr = self.rt("__fogu_list_grow", &[Ty::I64], Ty::I64, vec![h]);
                self.poke(value.ty, addr, v);
                Value::Unit
            }
            TKind::Pop(list) => {
                let h = self.expr(list);
                let addr = self.rt("fogu_list_pop", &[Ty::I64], Ty::I64, vec![h]);
                self.peek(e.ty, addr)
            }
            TKind::Contains(map, k) if matches!(map.ty, Type::Map(..)) => {
                let h = self.expr(map);
                let (kv, raw) = self.key(k);
                let addr = self.rt("fogu_map_find", &[Ty::I64, Ty::I64], Ty::I64, vec![h, raw]);
                self.release(k, kv);
                self.cmp(CmpKind::Ne, Ty::I64, addr, Value::ConstInt(0, Ty::I64))
            }
            TKind::Contains(list, value) => {
                let h = self.expr(list);
                let v = self.index(value);
                let elem = list.ty.element().expect("checked: a list");
                let r = self.contains(h, elem, v.clone());
                self.release(value, v);
                r
            }
            TKind::Field(obj, index) => {
                let object = self.expr(obj);
                let addr = self.field_addr(object, *index);
                self.peek_live(e.ty, addr)
            }
            TKind::FieldAddr(obj, index) => {
                let object = self.expr(obj);
                self.field_addr(object, *index)
            }
            TKind::New(inits, ctor) => {
                let n = Value::ConstInt(inits.len() as i64, Ty::I64);
                let object = self.rt("fogu_struct_new", &[Ty::I64], Ty::I64, vec![n]);
                let mark = self.held.len();
                self.held.push((Held::Owned(e.ty), object.clone()));
                for (k, init) in inits.iter().enumerate() {
                    let v = self.expr(init);
                    let addr = self.field_addr(object.clone(), k);
                    self.poke(init.ty, addr, v);
                }
                if let Some((f, exprs)) = ctor {
                    // the constructor receives `&mut`: the address of a cell with the object
                    let cell = self.rt("fogu_cell_new", &[], Ty::I64, vec![]);
                    self.poke(e.ty, cell.clone(), object.clone());
                    let mut args = vec![cell.clone()];
                    self.held.push((Held::Cell, cell.clone()));
                    for a in exprs {
                        let v = self.operand(a);
                        args.push(v);
                    }
                    let name = self.names[*f].clone();
                    self.emit(Inst::Call { dst: None, callee: *f, name, args: args.clone() });
                    let params = self.signatures[*f].clone();
                    for ((a, v), p) in exprs.iter().zip(args.into_iter().skip(1)).zip(params.into_iter().skip(1)) {
                        if !p.is_owned() {
                            self.release(a, v);
                        }
                    }
                    self.rt("fogu_cell_drop", &[Ty::I64], Ty::Unit, vec![cell]);
                }
                self.held.truncate(mark);
                object
            }
            TKind::Offset(p, n) => {
                let addr = self.expr(p);
                let n = self.expr(n);
                let size = size_of(target(p.ty));
                self.rt(&format!("__fogu_offset.{size}"), &[Ty::I64, Ty::I64], Ty::I64, vec![addr, n])
            }
            TKind::Extern(i, _) if self.externs[*i].name == "fogu_embedded_archive" => {
                let ret = ir_ty(self.externs[*i].ret);
                self.rt("__fogu_embedded", &[], ret, vec![])
            }
            TKind::Extern(i, exprs) => {
                let f = &self.externs[*i];
                let mut name = format!("{}.{}.{}", if f.blocking { "__fogu_ffi_apart" } else { "__fogu_ffi" }, f.name, code(f.ret));
                for &t in &f.params {
                    name.push('.');
                    name.push_str(if c_callback(t).is_some() { "p" } else { code(t) });
                }
                let params: Vec<Ty> = f.params.iter().map(|&t| if c_callback(t).is_some() { Ty::I64 } else { ir_ty(t) }).collect();
                let ret = ir_ty(f.ret);
                let mark = self.held.len();
                let args: Vec<Value> = exprs.iter().map(|a| self.operand(a)).collect();
                self.held.truncate(mark);
                let r = self.rt(&name, &params, ret, args.clone());
                for (a, v) in exprs.iter().zip(args) {
                    self.release(a, v);
                }
                r
            }
            TKind::Len(a) => {
                let v = self.expr(a);
                let n = if matches!(a.ty, Type::Chan(_)) {
                    self.rt("fogu_chan_len", &[Ty::I64], Ty::I64, vec![v.clone()])
                } else if matches!(a.ty, Type::Map(..)) {
                    self.rt("fogu_map_len", &[Ty::I64], Ty::I64, vec![v.clone()])
                } else if a.ty == Type::Bytes {
                    self.rt("__fogu_bytes_len", &[Ty::I64], Ty::I64, vec![v.clone()])
                } else if a.ty.element().is_some() {
                    self.rt("__fogu_list_len", &[Ty::I64], Ty::I64, vec![v.clone()])
                } else {
                    self.rt("fogu_str_len", &[Ty::Str], Ty::I64, vec![v.clone()])
                };
                self.release(a, v);
                n
            }
            TKind::Callback(id) => {
                // C may call it only from the thread that is here now, which has to be known by then
                self.rt("fogu_callback_ready", &[], Ty::Unit, vec![]);
                let name = format!("__fogu_callback.{}", self.c_signature(*id));
                self.rt(&name, &[], Ty::I64, vec![])
            }
            TKind::Closure(id, kept) => {
                let n = Value::ConstInt(kept.len() as i64 + 2, Ty::I64);
                let values: Vec<Value> = kept.iter().map(|v| self.expr(v)).collect();
                let object = self.rt("fogu_struct_new", &[Ty::I64], Ty::I64, vec![n]);
                for (k, v) in [*id as i64, 1].into_iter().enumerate() {
                    let addr = self.field_addr(object.clone(), k);
                    self.poke_raw(addr, Value::ConstInt(v, Ty::I64));
                }
                for (k, (e, v)) in kept.iter().zip(values).enumerate() {
                    let addr = self.field_addr(object.clone(), k + 2);
                    self.poke(e.ty, addr, v);
                }
                object
            }
            TKind::CallValue(f, exprs) => {
                let Type::Fn(signature) = f.ty else { unreachable!("checked: a function") };
                let mark = self.held.len();
                let object = self.operand(f);
                let args: Vec<Value> = exprs.iter().map(|a| self.operand(a)).collect();
                self.held.truncate(mark);
                let (callee, name) = self.closure_call(f.ty);
                let dst = (ir_ty(e.ty) != Ty::Unit).then(|| self.temp());
                let all = std::iter::once(object.clone()).chain(args.iter().cloned()).collect();
                self.emit(Inst::Call { dst, callee, name, args: all });
                for ((a, v), p) in exprs.iter().zip(args).zip(&signature.params) {
                    if !p.is_owned() {
                        self.release(a, v);
                    }
                }
                self.free(f.ty, object);
                dst.map_or(Value::Unit, Value::Temp)
            }
            TKind::Call(id, exprs) => {
                let mark = self.held.len();
                let args: Vec<Value> = exprs.iter().map(|a| self.operand(a)).collect();
                self.held.truncate(mark);
                let params = self.signatures[*id].clone();
                let dst = (ir_ty(e.ty) != Ty::Unit).then(|| self.temp());
                let name = self.names[*id].clone();
                self.emit(Inst::Call { dst, callee: *id, name, args: args.clone() });
                // what was only borrowed is freed here; the rest now belongs to the function
                for ((a, v), p) in exprs.iter().zip(args).zip(params) {
                    if !p.is_owned() {
                        self.release(a, v);
                    }
                }
                dst.map_or(Value::Unit, Value::Temp)
            }
        }
    }

    /// Trap if `v` is outside the range of the sized type.
    fn in_range(&mut self, ty: Type, v: Value) -> Value {
        match ty {
            Type::Sized(k) if !k.is_whole() => {
                let (lo, hi) = k.range();
                self.rt(&format!("__fogu_range.{}", k.name()), &[Ty::I64, Ty::I64, Ty::I64], Ty::I64, vec![
                    v,
                    Value::ConstInt(lo as i64, Ty::I64),
                    Value::ConstInt(hi as i64, Ty::I64),
                ])
            }
            _ => v,
        }
    }

    /// Explicit conversion; between integers it keeps the low bits, as in Fogu 0.8.
    fn convert(&mut self, from: Type, to: Type, v: Value) -> Value {
        use Type::*;
        let u64t = Type::Sized(IntKind::U64);
        if let (Ptr(..), String) = (from, to) {
            return self.rt("fogu_str_from_ptr", &[Ty::I64], Ty::Str, vec![v]);
        }
        if to == String && (from.is_compound() || matches!(from, Optional(_))) {
            self.rt("fogu_print_to_text", &[], Ty::Unit, vec![]);
            self.print_value(from, v);
            return self.rt("fogu_print_text", &[], Ty::Str, vec![]);
        }
        match (from, to) {
            (Any, String) => return self.rt("fogu_any_str", &[Ty::I64], Ty::Str, vec![v]),
            // the handles that `fogu_handle` and `fogu_own_any` give to the native side
            (Any, _) | (_, Any) => return v,
            (Bytes, _) => return v,
            // the handle, for the native side
            (List(_), t) if t != Bytes => return v,
            (Sized(IntKind::U64), Bytes) => return v,
            (t, Bytes) if t.is_text() => return self.rt("fogu_bytes_from_text", &[Ty::Str], Ty::I64, vec![v]),
            (Int, Bytes) => return self.rt("fogu_bytes_zeros", &[Ty::I64], Ty::I64, vec![v]),
            (_, Bytes) => return self.rt("fogu_bytes_from_list", &[Ty::I64], Ty::I64, vec![v]),
            _ => {}
        }
        if let Union(_) = from {
            let (callee, name) = self.union_function(UnionFn::Text, from);
            let dst = self.temp();
            self.emit(Inst::Call { dst: Some(dst), callee, name, args: vec![v] });
            return Value::Temp(dst);
        }
        // only templates convert a `T?`: `nil` is the word, as in `print`
        if let Optional(inner) = from {
            let some = self.present(from, v.clone());
            let slot = self.slot(Ty::Str, "$text");
            let (yes, no, end) = (self.new_block(), self.new_block(), self.new_block());
            self.terminate(Term::CondBr { cond: some, then_bb: yes, else_bb: no });
            self.cur = yes;
            let value = if from.is_boxed_optional() { self.peek(*inner, v) } else { v };
            let text = self.convert(*inner, to, value);
            self.emit(Inst::Store { slot, val: text });
            self.terminate(Term::Br(end));
            self.cur = no;
            let nil = self.m.string("nil");
            let text = self.convert(Str, to, nil);
            self.emit(Inst::Store { slot, val: text });
            self.terminate(Term::Br(end));
            self.cur = end;
            return self.load(slot);
        }
        if from == Error {
            return self.rt("fogu_error_text", &[Ty::Str], Ty::Str, vec![v]);
        }
        if to == String && from.is_text() {
            return self.rt("fogu_str_copy", &[Ty::Str], Ty::Str, vec![v]);
        }
        let from = if from == String { Str } else { from };
        match (from, to) {
            (Bool, String) => {
                let v = self.rt("__fogu_b2i", &[Ty::Bool], Ty::I64, vec![v]);
                self.rt("fogu_bool_to_str", &[Ty::I64], Ty::Str, vec![v])
            }
            (Bool, _) => {
                let v = self.rt("__fogu_b2i", &[Ty::Bool], Ty::I64, vec![v]);
                self.convert(Int, to, v)
            }
            (Str, Float) => self.rt("fogu_str_to_float", &[Ty::Str], Ty::F64, vec![v]),
            (Str, F32) => {
                self.rt("fogu_str_to_float32", &[Ty::Str], Ty::F64, vec![v])
            }
            (Str, t) if t == u64t => self.rt("fogu_str_to_uint", &[Ty::Str], Ty::I64, vec![v]),
            (Str, t) if t.is_int() => {
                let v = self.rt("fogu_str_to_int", &[Ty::Str], Ty::I64, vec![v]);
                self.in_range(t, v)
            }
            (Str, Bool) => self.cmp_str_nonempty(v),
            (Duration, String) => self.rt("fogu_duration_to_str", &[Ty::I64], Ty::Str, vec![v]),
            (Char, String) => self.rt("fogu_char_to_str", &[Ty::I64], Ty::Str, vec![v]),
            (f, String) if f == u64t => self.rt("fogu_uint_to_str", &[Ty::I64], Ty::Str, vec![v]),
            (f, String) if f.is_int() => self.rt("fogu_int_to_str", &[Ty::I64], Ty::Str, vec![v]),
            (f, String) if f.is_float() => self.rt("fogu_float_to_str", &[Ty::F64], Ty::Str, vec![v]),
            (f, t) if f.is_float() && t.is_float() => {
                if t == F32 {
                    self.rt("__fogu_fround", &[Ty::F64], Ty::F64, vec![v])
                } else {
                    v
                }
            }
            (f, t) if f.is_float() && t == u64t => self.rt("fogu_float_to_uint", &[Ty::F64], Ty::I64, vec![v]),
            (f, t) if f.is_float() && t == Bool => {
                let zero = self.float(0.0);
                self.rt("__fogu_fne", &[Ty::F64, Ty::F64], Ty::Bool, vec![v, zero])
            }
            (f, t) if f.is_float() => {
                let v = self.rt("fogu_float_to_int", &[Ty::F64], Ty::I64, vec![v]);
                self.convert(Int, t, v)
            }
            (f, t) if t.is_float() => {
                // to `float32` straight away: through the 64 bits it would be rounded twice
                let name = match (f == u64t, t == F32) {
                    (true, true) => "__fogu_u2s",
                    (false, true) => "__fogu_i2s",
                    (true, false) => "__fogu_u2f",
                    (false, false) => "__fogu_i2f",
                };
                self.rt(name, &[Ty::I64], Ty::F64, vec![v])
            }
            (_, Bool) => self.cmp(CmpKind::Ne, Ty::I64, v, Value::ConstInt(0, Ty::I64)),
            (_, Char) => self.rt("fogu_int_to_char", &[Ty::I64], Ty::I64, vec![v]),
            (_, Type::Sized(k)) if !k.is_whole() => {
                self.rt(&format!("__fogu_wrap.{}", k.name()), &[Ty::I64], Ty::I64, vec![v])
            }
            _ => v,
        }
    }

    fn cmp_str_nonempty(&mut self, v: Value) -> Value {
        let n = self.rt("fogu_str_len", &[Ty::Str], Ty::I64, vec![v]);
        self.cmp(CmpKind::Ne, Ty::I64, n, Value::ConstInt(0, Ty::I64))
    }

    fn binary(&mut self, op: BinOp, ty: Type, x: Value, y: Value) -> Value {
        use BinOp::*;
        let cmp = match op {
            Eq => Some(CmpKind::Eq),
            Ne => Some(CmpKind::Ne),
            Lt => Some(CmpKind::Lt),
            Le => Some(CmpKind::Le),
            Gt => Some(CmpKind::Gt),
            Ge => Some(CmpKind::Ge),
            _ => None,
        };
        let arith = |op| match op {
            Add => "add",
            Sub => "sub",
            Mul => "mul",
            Div => "div",
            Rem => "rem",
            _ => "pow",
        };
        match ty {
            Type::Any => {
                let same = self.rt("fogu_any_equal", &[Ty::I64, Ty::I64], Ty::I64, vec![x, y]);
                let wanted = if op == Eq { CmpKind::Ne } else { CmpKind::Eq };
                self.cmp(wanted, Ty::I64, same, Value::ConstInt(0, Ty::I64))
            }
            Type::Union(_) => {
                let (callee, name) = self.union_function(UnionFn::Equal, ty);
                let dst = self.temp();
                self.emit(Inst::Call { dst: Some(dst), callee, name, args: vec![x, y] });
                if op == Ne {
                    let not = self.temp();
                    self.emit(Inst::Not { dst: not, val: Value::Temp(dst) });
                    return Value::Temp(not);
                }
                Value::Temp(dst)
            }
            Type::Bytes => {
                let same = self.rt("fogu_bytes_equal", &[Ty::I64, Ty::I64], Ty::I64, vec![x, y]);
                let wanted = if op == Eq { CmpKind::Ne } else { CmpKind::Eq };
                self.cmp(wanted, Ty::I64, same, Value::ConstInt(0, Ty::I64))
            }
            Type::Str | Type::String => match cmp {
                Some(k) => {
                    let r = self.rt("fogu_str_cmp", &[Ty::Str, Ty::Str], Ty::I64, vec![x, y]);
                    self.cmp(k, Ty::I64, r, Value::ConstInt(0, Ty::I64))
                }
                None => self.rt("fogu_str_concat", &[Ty::Str, Ty::Str], Ty::Str, vec![x, y]),
            },
            Type::Float | Type::F32 => {
                let p = [Ty::F64, Ty::F64];
                let r = match op {
                    Eq => self.rt("__fogu_feq", &p, Ty::Bool, vec![x, y]),
                    Ne => self.rt("__fogu_fne", &p, Ty::Bool, vec![x, y]),
                    Lt => self.rt("__fogu_flt", &p, Ty::Bool, vec![x, y]),
                    Le => self.rt("__fogu_fle", &p, Ty::Bool, vec![x, y]),
                    Gt => self.rt("__fogu_flt", &p, Ty::Bool, vec![y, x]),
                    Ge => self.rt("__fogu_fle", &p, Ty::Bool, vec![y, x]),
                    Rem => self.rt("fogu_fmod", &p, Ty::F64, vec![x, y]),
                    Pow => self.rt("fogu_fpow", &p, Ty::F64, vec![x, y]),
                    _ => self.rt(&format!("__fogu_f{}", arith(op)), &p, Ty::F64, vec![x, y]),
                };
                // `float32`: rounding the 64-bit result gives the IEEE 32-bit result
                if ty == Type::F32 && cmp.is_none() {
                    return self.rt("__fogu_fround", &[Ty::F64], Ty::F64, vec![r]);
                }
                r
            }
            Type::Bool => self.cmp(cmp.expect("checked: bool comparison"), Ty::Bool, x, y),
            t if matches!(op, BitAnd | BitOr | BitXor | Shl | Shr) => {
                let name = match op {
                    BitAnd => "and",
                    BitOr => "or",
                    BitXor => "xor",
                    Shl => "shl",
                    _ if matches!(t, Type::Sized(IntKind::U64 | IntKind::Usize)) => "ushr",
                    _ => "shr",
                };
                let r = self.rt(&format!("__fogu_{name}"), &[Ty::I64, Ty::I64], Ty::I64, vec![x, y]);
                match t {
                    Type::Sized(k) if op == Shl && !k.is_whole() => self.rt(&format!("__fogu_wrap.{}", k.name()), &[Ty::I64], Ty::I64, vec![r]),
                    _ => r,
                }
            }
            Type::Sized(IntKind::U64 | IntKind::Usize) => {
                let p = [Ty::I64, Ty::I64];
                match op {
                    Eq => self.cmp(CmpKind::Eq, Ty::I64, x, y),
                    Ne => self.cmp(CmpKind::Ne, Ty::I64, x, y),
                    Lt => self.rt("__fogu_ult", &p, Ty::Bool, vec![x, y]),
                    Le => self.rt("__fogu_ule", &p, Ty::Bool, vec![x, y]),
                    Gt => self.rt("__fogu_ult", &p, Ty::Bool, vec![y, x]),
                    Ge => self.rt("__fogu_ule", &p, Ty::Bool, vec![y, x]),
                    Pow => self.rt("fogu_upow", &p, Ty::I64, vec![x, y]),
                    _ => self.rt(&format!("__fogu_u{}", arith(op)), &p, Ty::I64, vec![x, y]),
                }
            }
            _ => match cmp {
                Some(k) => self.cmp(k, Ty::I64, x, y),
                None => {
                    let name = if op == Pow { "fogu_ipow".to_string() } else { format!("__fogu_{}", arith(op)) };
                    let r = self.rt(&name, &[Ty::I64, Ty::I64], Ty::I64, vec![x, y]);
                    self.in_range(ty, r)
                }
            },
        }
    }
}

/// In `p += more`, or `p = p + more`, on a `String`: `more`, if `here` says that the left side is `p`.
/// A global is read, as a copy, before `more`, which could change it: the copy is not needed if `more` only reads.
fn added<'a>(value: &'a TExpr, here: impl Fn(&TExpr) -> bool) -> Option<&'a TExpr> {
    match &value.kind {
        TKind::Binary(BinOp::Add, a, more) if value.ty == Type::String && a.ty == Type::String => match &a.kind {
            TKind::Convert(read) => (read.ty.is_text() && only_reads(more) && here(read)).then_some(more),
            _ => here(a).then_some(more),
        },
        _ => None,
    }
}

/// In `p += more`, on a number: the expression that reads `p`, if `here` says that it does, and `more` only reads.
fn changed(value: &TExpr, here: impl Fn(&TExpr) -> bool) -> Option<&TExpr> {
    fn read(e: &TExpr) -> &TExpr {
        if let TKind::Convert(e) = &e.kind { read(e) } else { e }
    }
    let number = |t: Type| matches!(t, Type::Int | Type::Sized(_) | Type::Float | Type::F32);
    match &read(value).kind {
        TKind::Binary(_, old, more) if number(value.ty) && number(read(old).ty) && here(read(old)) && only_reads(more) => Some(read(old)),
        _ => None,
    }
}

/// Nothing in `e` can change a variable, or let another task run.
fn only_reads(e: &TExpr) -> bool {
    use TKind::*;
    let reads = matches!(
        e.kind,
        Int(_) | Float(_) | Bool(_) | Str(_) | Load(_) | Field(..) | Index(..) | Deref(_) | Neg(_) | Not(_) | Binary(..) | Ternary(..) | Convert(_) | Len(_)
    );
    reads && super::own::children(e).into_iter().all(only_reads)
}

/// The functions of the runtime, and those of the backend, that end the program when what they receive is wrong, and say
/// where. Each one has the place as its last parameter, here and in `crates/fogu-std/src/runtime`.
fn can_end(name: &str) -> bool {
    match name.strip_prefix("__fogu_") {
        Some(op) => {
            matches!(op, "add" | "sub" | "mul" | "neg" | "div" | "rem" | "shl" | "shr" | "ushr" | "uadd" | "usub" | "umul" | "udiv" | "urem" | "list_at" | "bytes_get" | "bytes_set")
                || op.starts_with("range.")
        }
        None => matches!(
            name,
            "fogu_list_pop" | "fogu_map_at" | "fogu_ipow" | "fogu_upow"
                | "fogu_str_to_int" | "fogu_str_to_uint" | "fogu_str_to_float" | "fogu_str_to_float32"
                | "fogu_float_to_int" | "fogu_float_to_uint"
        ),
    }
}

fn is_load(e: &TExpr, place: Place) -> bool {
    match (&e.kind, place) {
        (TKind::Load(Place::Local(a)), Place::Local(b)) | (TKind::Load(Place::Global(a)), Place::Global(b)) => *a == b,
        _ => false,
    }
}

/// Are both the same variable, or the same field of it? Neither does anything but read.
fn same_place(a: &TExpr, b: &TExpr) -> bool {
    match (&a.kind, &b.kind) {
        (_, TKind::Load(p)) => is_load(a, *p),
        (TKind::AddrOf(Place::Local(a)), TKind::AddrOf(Place::Local(b))) => a == b,
        (TKind::Field(a, i), TKind::Field(b, j)) => i == j && same_place(a, b),
        (TKind::Deref(a), TKind::Deref(b)) => same_place(a, b),
        (TKind::Int(a), TKind::Int(b)) => a == b,
        (TKind::Str(a), TKind::Str(b)) => a == b,
        _ => false,
    }
}

/// Can a function call itself, straight or through others? Only then can the stack end, or nearly so. A function that is a
/// value may be any one.
fn recursive(p: &TProgram) -> bool {
    let mut calls: Vec<HashSet<usize>> = vec![HashSet::new(); p.functions.len()];
    // C may keep a function that it received, and call it from any other of its own
    let mut from_c: HashSet<usize> = p.for_c.iter().map(|f| f.1).collect();
    for f in p.functions.iter().chain(std::iter::once(&p.main)) {
        super::cores::statements(&f.body, &mut |part| {
            if let super::cores::Part::Expr(TExpr { kind: TKind::Callback(f), .. }) = part {
                from_c.insert(*f);
            }
        });
    }
    for (f, calls) in p.functions.iter().zip(&mut calls) {
        super::cores::statements(&f.body, &mut |part| match part {
            super::cores::Part::Expr(TExpr { kind: TKind::Call(f, _) | TKind::New(_, Some((f, _))), .. }) => {
                calls.insert(*f);
            }
            super::cores::Part::Expr(TExpr { kind: TKind::CallValue(..), .. }) => calls.extend(p.closures.iter().map(|c| c.function)),
            super::cores::Part::Expr(TExpr { kind: TKind::Extern(..), .. }) => calls.extend(&from_c),
            _ => {}
        });
    }
    // the functions that only call others that are out, are out: what stays has a circle
    let mut left: HashSet<usize> = (0..calls.len()).collect();
    loop {
        let out: Vec<usize> = left.iter().copied().filter(|f| calls[*f].is_disjoint(&left)).collect();
        if out.is_empty() {
            return !left.is_empty();
        }
        out.iter().for_each(|f| {
            left.remove(f);
        });
    }
}
