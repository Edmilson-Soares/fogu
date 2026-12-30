//! LLVM backend: Fogu IR -> LLVM IR (Inkwell) -> optimisation -> object / JIT.

use crate::ir;
use crate::types::Ty;
use inkwell::attributes::{Attribute, AttributeLoc};
use inkwell::basic_block::BasicBlock;
use inkwell::builder::{Builder, BuilderError};
use inkwell::context::Context;
use inkwell::module::{Linkage, Module};
use inkwell::passes::PassBuilderOptions;
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine, TargetTriple,
};
use inkwell::types::{BasicMetadataTypeEnum, BasicType, BasicTypeEnum, FunctionType, IntType, StructType};
use inkwell::values::{
    BasicMetadataValueEnum, BasicValue, BasicValueEnum, FunctionValue, IntValue, PhiValue, PointerValue,
};
use inkwell::{AddressSpace, IntPredicate, OptimizationLevel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

/// Functions of the runtime after which `fogu_err_take` gives an error.
const LEAVES_AN_ERROR: [&str; 2] = ["fogu_task_wait", "fogu_any_split"];

/// Functions of the runtime whose first argument is one of the program. In the IR its address is a number of 64 bits,
/// and WebAssembly only lets a function be called with its own types.
const TAKES_A_FUNCTION: [&str; 6] = ["fogu_drop_deep", "fogu_copy_deep", "fogu_copy_later", "fogu_spawn", "fogu_spawn_free", "fogu_spawn_worker"];

pub(super) fn failed(e: BuilderError) -> String {
    format!("LLVM builder error: {e}")
}

/// `main` keeps its name (entry point); everything else gets a prefix so as not to
/// collide with libc symbols.
pub(super) fn symbol(name: &str) -> String {
    if name == "main" { "main".into() } else { format!("fogu_{name}") }
}

pub struct LlvmBackend<'ctx> {
    pub(super) context: &'ctx Context,
    pub module: Module<'ctx>,
    pub(super) builder: Builder<'ctx>,
    strings: RefCell<Vec<PointerValue<'ctx>>>,
    traps: RefCell<HashMap<ir::TrapKind, FunctionValue<'ctx>>>,
    /// Of a pointer of the target.
    pub(super) word_bits: u32,
    pub(super) wasm: bool,
    opt: u8,
    /// The parameters of the function that is being generated that are addresses in LLVM, as numbers.
    handles: RefCell<HashMap<usize, IntValue<'ctx>>>,
}

impl<'ctx> LlvmBackend<'ctx> {
    pub fn new(context: &'ctx Context, name: &str, machine: &TargetMachine, opt: u8) -> Self {
        LlvmBackend {
            context,
            module: context.create_module(name),
            builder: context.create_builder(),
            strings: RefCell::new(Vec::new()),
            traps: RefCell::new(HashMap::new()),
            word_bits: machine.get_target_data().get_pointer_byte_size(None) * 8,
            wasm: machine.get_triple().as_str().to_bytes().starts_with(b"wasm"),
            opt,
            handles: RefCell::new(HashMap::new()),
        }
    }

    pub(super) fn basic_ty(&self, ty: Ty) -> BasicTypeEnum<'ctx> {
        match ty {
            Ty::Str => self.context.ptr_type(AddressSpace::default()).into(),
            Ty::Unit => unreachable!("`()` has no LLVM value type"),
            Ty::F64 => self.context.f64_type().into(),
            t => self.int_ty(t).into(),
        }
    }

    /// What a function that returns `(T, error)` gives: the value, if there is one, and the error, in registers.
    fn with_error(&self, value: Ty) -> StructType<'ctx> {
        let error = self.basic_ty(Ty::Str);
        match value {
            Ty::Unit => self.context.struct_type(&[error], false),
            t => self.context.struct_type(&[self.basic_ty(t), error], false),
        }
    }

    /// How many bytes the parameter is the address of, or 0 (`ir::Func::live`): then it is a pointer in LLVM, which may
    /// read them before the program does. Only with 64 bits, where a handle is the address itself.
    fn live(&self, f: &ir::Func, param: usize) -> u32 {
        if self.word_bits == 64 { f.live.get(param).copied().unwrap_or(0) } else { 0 }
    }

    /// Is this parameter a pointer in LLVM? A handle and the address of a value are numbers here, which LLVM would only
    /// know as sums: with pointers it sees which values are beside each other.
    fn takes_address(&self, f: &ir::Func, param: usize) -> bool {
        let helper = f.name.strip_prefix("__fogu_").filter(|_| f.external && self.word_bits == 64 && param == 0);
        let of_address = |op: &str| ["peek.", "poke.", "offset.", "list_", "bytes_"].iter().any(|start| op.starts_with(start));
        let function = self.wasm && f.external && param == 0 && TAKES_A_FUNCTION.contains(&f.name.as_str());
        self.live(f, param) > 0 || helper.is_some_and(of_address) || function
    }

    /// The same, of what it gives.
    pub(super) fn gives_address(&self, f: &ir::Func) -> bool {
        let helper = f.name.strip_prefix("__fogu_").filter(|_| f.external && self.word_bits == 64);
        let address = |op: &str| {
            let live = op.starts_with("peek.") && op.contains(':');
            live || op.starts_with("offset.") || matches!(op, "list_at" | "list_item" | "list_grow")
        };
        self.is_new(f) || helper.is_some_and(address)
    }

    /// Does the runtime give the address of new memory?
    fn is_new(&self, f: &ir::Func) -> bool {
        self.word_bits == 64 && f.external && matches!(f.name.as_str(), "fogu_list_new" | "fogu_struct_new" | "fogu_cell_new")
    }

    fn attribute(&self, name: &str, value: u64) -> Attribute {
        self.context.create_enum_attribute(Attribute::get_named_enum_kind_id(name), value)
    }

    fn fn_type(&self, f: &ir::Func) -> FunctionType<'ctx> {
        let pointer = self.basic_ty(Ty::Str);
        let params: Vec<BasicMetadataTypeEnum> =
            f.params.iter().enumerate().map(|(i, t)| if self.takes_address(f, i) { pointer } else { self.basic_ty(*t) }.into()).collect();
        if self.gives_address(f) {
            return pointer.fn_type(&params, false);
        }
        if f.fallible {
            return self.with_error(f.ret).fn_type(&params, false);
        }
        match f.ret {
            Ty::Unit => self.context.void_type().fn_type(&params, false),
            t => self.basic_ty(t).fn_type(&params, false),
        }
    }

    /// `noreturn` helper function: writes the message to stderr and calls `exit(101)`.
    fn trap_helper(&self, kind: ir::TrapKind) -> FunctionValue<'ctx> {
        if let Some(f) = self.traps.borrow().get(&kind) {
            return *f;
        }
        let (name, msg) = match kind {
            ir::TrapKind::DivByZero => {
                ("__fogu_trap_div_zero", "fogu: runtime error: division by zero\n")
            }
            ir::TrapKind::DivOverflow => {
                ("__fogu_trap_div_overflow", "fogu: runtime error: integer overflow in division\n")
            }
        };
        let (i32t, i64t) = (self.context.i32_type(), self.context.i64_type());
        let ptr = self.context.ptr_type(AddressSpace::default());
        let f = self.module.add_function(
            name,
            self.context.void_type().fn_type(&[], false),
            Some(Linkage::Internal),
        );
        let noreturn = self.context.create_enum_attribute(Attribute::get_named_enum_kind_id("noreturn"), 0);
        f.add_attribute(AttributeLoc::Function, noreturn);
        // with 32 bits the length has 4 bytes: they are the low half of this one, in the same register; WebAssembly has no
        // registers, and there it is what C says
        let size = if self.wasm { i32t } else { i64t };
        let write = self.module.get_function("write").unwrap_or_else(|| {
            self.module.add_function(
                "write",
                size.fn_type(&[i32t.into(), ptr.into(), size.into()], false),
                None,
            )
        });
        let exit = self.module.get_function("exit").unwrap_or_else(|| {
            self.module.add_function("exit", self.context.void_type().fn_type(&[i32t.into()], false), None)
        });
        let saved = self.builder.get_insert_block();
        let bb = self.context.append_basic_block(f, "entry");
        self.builder.position_at_end(bb);
        let text = self.builder.build_global_string_ptr(msg, ".fg.trapmsg").expect("global string");
        let _ = self.builder.build_call(
            write,
            &[
                i32t.const_int(2, false).into(),
                text.as_pointer_value().into(),
                size.const_int(msg.len() as u64, false).into(),
            ],
            "",
        );
        let _ = self.builder.build_call(exit, &[i32t.const_int(101, false).into()], "");
        let _ = self.builder.build_unreachable();
        if let Some(b) = saved {
            self.builder.position_at_end(b);
        }
        self.traps.borrow_mut().insert(kind, f);
        f
    }

    fn int_ty(&self, ty: Ty) -> IntType<'ctx> {
        match ty {
            Ty::I32 => self.context.i32_type(),
            Ty::I64 => self.context.i64_type(),
            Ty::Bool => self.context.bool_type(),
            Ty::F64 | Ty::Str | Ty::Unit => unreachable!("not an integer type"),
        }
    }

    /// Generates the whole LLVM module and verifies it.
    pub fn lower_module(&self, m: &ir::Module) -> Result<(), String> {
        for (i, text) in m.strings.iter().enumerate() {
            let arr = self.context.const_string(text.as_bytes(), true);
            let g = self.module.add_global(arr.get_type(), None, &format!(".fg.str.{i}"));
            g.set_initializer(&arr);
            g.set_constant(true);
            g.set_linkage(Linkage::Private);
            g.set_unnamed_addr(true);
            self.strings.borrow_mut().push(g.as_pointer_value());
        }
        let mut fns = Vec::new();
        for f in &m.funcs {
            let name = if f.external { f.name.clone() } else { symbol(&f.name) };
            // `main` is what starts the program; the others are only called from here
            let inside = !f.external && f.name != "main";
            let fv = self.module.add_function(&name, self.fn_type(f), inside.then_some(Linkage::Internal));
            if !f.external || f.name.starts_with("fogu_") {
                let nounwind = self.context.create_enum_attribute(Attribute::get_named_enum_kind_id("nounwind"), 0);
                fv.add_attribute(AttributeLoc::Function, nounwind);
            }
            if inside {
                // Each check of an operation has a block that ends the program, which counts as code: with the usual 225
                // a function of one line with six operations is not put where it is called.
                fv.add_attribute(AttributeLoc::Function, self.context.create_string_attribute("function-inline-threshold", "600"));
            }
            self.describe(f, fv);
            fns.push(fv);
        }
        for (f, fv) in m.funcs.iter().zip(&fns) {
            if f.external && f.name == "__fogu_embedded" {
                self.define_files(f, *fv, &m.files)?;
            } else if f.external && f.name.starts_with("__fogu_") {
                self.define_helper(f, *fv)?;
            } else if !f.external {
                // A small function that calls itself calls a copy, which calls the function, or one more copy: LLVM puts
                // the copies where they are called, and most of the calls are gone.
                let itself = |i: &ir::Inst| matches!(i, ir::Inst::Call { callee, .. } if m.funcs[*callee].name == f.name);
                let insts = || f.blocks.iter().flat_map(|b| &b.insts);
                let count = insts().count();
                let copies = match count {
                    _ if self.opt < 2 || !insts().any(itself) => 0,
                    0..=16 => 3,
                    17..=40 => 1,
                    _ => 0,
                };
                let mut copy = None;
                for i in 0..copies {
                    let name = format!("{}.again{i}", symbol(&f.name));
                    let next = self.module.add_function(&name, self.fn_type(f), Some(Linkage::Internal));
                    let nounwind = self.context.create_enum_attribute(Attribute::get_named_enum_kind_id("nounwind"), 0);
                    next.add_attribute(AttributeLoc::Function, nounwind);
                    self.describe(f, next);
                    next.add_attribute(AttributeLoc::Function, self.context.create_string_attribute("function-inline-threshold", "600"));
                    self.lower_func(f, next, m, &fns, copy)?;
                    copy = Some(next);
                }
                self.lower_func(f, *fv, m, &fns, copy)?;
            }
        }
        self.module
            .verify()
            .map_err(|e| format!("LLVM module verification failed:\n{e}"))
    }

    /// What LLVM may trust about the addresses that a function takes and gives.
    fn describe(&self, f: &ir::Func, fv: FunctionValue<'ctx>) {
        for i in 0..f.params.len() {
            let bytes = self.live(f, i);
            if bytes > 0 {
                fv.add_attribute(AttributeLoc::Param(i as u32), self.attribute("nonnull", 0));
                fv.add_attribute(AttributeLoc::Param(i as u32), self.attribute("align", 8));
                fv.add_attribute(AttributeLoc::Param(i as u32), self.attribute("dereferenceable", bytes.into()));
            }
        }
        if self.is_new(f) {
            fv.add_attribute(AttributeLoc::Return, self.attribute("nonnull", 0));
            fv.add_attribute(AttributeLoc::Return, self.attribute("align", 8));
            fv.add_attribute(AttributeLoc::Return, self.attribute("noalias", 0));
        }
    }

    fn value(
        &self,
        v: &ir::Value,
        temps: &[Option<BasicValueEnum<'ctx>>],
        fv: FunctionValue<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        match v {
            ir::Value::Temp(t) => temps[*t].expect("temporary used before definition"),
            ir::Value::Param(i) => match self.handles.borrow().get(i) {
                Some(handle) => (*handle).into(),
                None => fv.get_nth_param(*i as u32).expect("missing parameter"),
            },
            ir::Value::ConstInt(n, ty) => self.int_ty(*ty).const_int(*n as u64, true).into(),
            ir::Value::ConstBool(b) => self.context.bool_type().const_int(*b as u64, false).into(),
            ir::Value::Str(i) => self.strings.borrow()[*i].into(),
            ir::Value::Undef(ty) => match self.basic_ty(*ty) {
                BasicTypeEnum::IntType(t) => t.get_undef().into(),
                BasicTypeEnum::PointerType(p) => p.get_undef().into(),
                BasicTypeEnum::FloatType(t) => t.get_undef().into(),
                _ => unreachable!("undef of unsupported type"),
            },
            ir::Value::Unit => unreachable!("`()` is never used as a value"),
        }
    }

    /// `again`: what a call of the function to itself calls.
    fn lower_func(
        &self,
        f: &ir::Func,
        fv: FunctionValue<'ctx>,
        m: &ir::Module,
        fns: &[FunctionValue<'ctx>],
        again: Option<FunctionValue<'ctx>>,
    ) -> Result<(), String> {
        let b = &self.builder;
        let entry = self.context.append_basic_block(fv, "entry");
        b.position_at_end(entry);
        self.handles.borrow_mut().clear();
        for i in (0..f.params.len()).filter(|i| self.live(f, *i) > 0) {
            let p = fv.get_nth_param(i as u32).expect("missing parameter").into_pointer_value();
            let handle = b.build_ptr_to_int(p, self.context.i64_type(), "handle").map_err(failed)?;
            self.handles.borrow_mut().insert(i, handle);
        }

        // one alloca per slot, all in the entry block (mem2reg promotes them)
        let mut slots: Vec<PointerValue<'ctx>> = Vec::new();
        for (i, ty) in f.slots.iter().enumerate() {
            let name = format!("{}.{i}", f.slot_names[i]);
            slots.push(b.build_alloca(self.basic_ty(*ty), &name).map_err(failed)?);
        }
        // The error that a call left, until it is taken, or the one that this function gives. LLVM makes it a register.
        let no_error = self.context.ptr_type(Default::default()).const_null();
        let uses = |names: &[&str]| {
            f.blocks.iter().flat_map(|k| &k.insts).any(|i| match i {
                ir::Inst::Call { callee, .. } => m.funcs[*callee].fallible || names.contains(&m.funcs[*callee].name.as_str()),
                _ => false,
            })
        };
        let pending = if f.fallible || uses(&["fogu_err_set", "fogu_err_take"]) {
            let p = b.build_alloca(no_error.get_type(), "error").map_err(failed)?;
            b.build_store(p, no_error).map_err(failed)?;
            Some(p)
        } else {
            None
        };
        let blocks: Vec<BasicBlock<'ctx>> = (0..f.blocks.len())
            .map(|i| self.context.append_basic_block(fv, &format!("bb{i}")))
            .collect();
        b.build_unconditional_branch(blocks[0]).map_err(failed)?;

        let mut temps: Vec<Option<BasicValueEnum<'ctx>>> = vec![None; f.ntemps];
        // those that are addresses, as pointers
        let mut pointers: HashMap<ir::TempId, PointerValue<'ctx>> = HashMap::new();

        // Pass 1: the phi nodes of all blocks, at the start of each one. The incoming entries
        // are left for pass 2, when all values (including those coming from
        // back edges in loops) already exist.
        let mut phis: Vec<(PhiValue<'ctx>, &[(ir::BlockId, ir::Value)])> = Vec::new();
        for (bi, blk) in f.blocks.iter().enumerate() {
            b.position_at_end(blocks[bi]);
            for inst in &blk.insts {
                if let ir::Inst::Phi { dst, ty, incoming } = inst {
                    let phi = b.build_phi(self.basic_ty(*ty), &format!("t{dst}")).map_err(failed)?;
                    temps[*dst] = Some(phi.as_basic_value());
                    phis.push((phi, incoming.as_slice()));
                }
            }
        }

        // Pass 2: the remaining instructions, in reverse post-order (a block appears
        // after those that dominate it). The LLVM blocks remain 1:1 with the Fogu IR ones.
        let order = crate::ir::cfg::Cfg::build(f);
        if let Some(u) = order.reachable.iter().position(|r| !r) {
            return Err(format!("`{}`: bb{u} is unreachable (run the IR verifier)", f.name));
        }
        for &bi in &order.rpo {
            let blk = &f.blocks[bi];
            b.position_at_end(blocks[bi]);
            for inst in &blk.insts {
                match inst {
                    ir::Inst::Bin { dst, op, lhs, rhs, .. } => {
                        let l = self.value(lhs, &temps, fv).into_int_value();
                        let r = self.value(rhs, &temps, fv).into_int_value();
                        let v = match op {
                            ir::BinKind::Add => b.build_int_add(l, r, "add"),
                            ir::BinKind::Sub => b.build_int_sub(l, r, "sub"),
                            ir::BinKind::Mul => b.build_int_mul(l, r, "mul"),
                            ir::BinKind::Div => b.build_int_signed_div(l, r, "div"),
                            ir::BinKind::Rem => b.build_int_signed_rem(l, r, "rem"),
                        }
                        .map_err(failed)?;
                        temps[*dst] = Some(v.into());
                    }
                    ir::Inst::Cmp { dst, op, lhs, rhs, .. } => {
                        let l = self.value(lhs, &temps, fv).into_int_value();
                        let r = self.value(rhs, &temps, fv).into_int_value();
                        let pred = match op {
                            ir::CmpKind::Eq => IntPredicate::EQ,
                            ir::CmpKind::Ne => IntPredicate::NE,
                            ir::CmpKind::Lt => IntPredicate::SLT,
                            ir::CmpKind::Le => IntPredicate::SLE,
                            ir::CmpKind::Gt => IntPredicate::SGT,
                            ir::CmpKind::Ge => IntPredicate::SGE,
                        };
                        temps[*dst] = Some(b.build_int_compare(pred, l, r, "cmp").map_err(failed)?.into());
                    }
                    ir::Inst::Neg { dst, val, .. } => {
                        let v = self.value(val, &temps, fv).into_int_value();
                        temps[*dst] = Some(b.build_int_neg(v, "neg").map_err(failed)?.into());
                    }
                    ir::Inst::Not { dst, val } => {
                        let v = self.value(val, &temps, fv).into_int_value();
                        temps[*dst] = Some(b.build_not(v, "not").map_err(failed)?.into());
                    }
                    ir::Inst::Cast { dst, from, to, val } => {
                        let v = self.value(val, &temps, fv).into_int_value();
                        let t = self.int_ty(*to);
                        let r = if *from == Ty::I32 && *to == Ty::I64 {
                            b.build_int_s_extend(v, t, "sext")
                        } else {
                            b.build_int_truncate(v, t, "trunc")
                        }
                        .map_err(failed)?;
                        temps[*dst] = Some(r.into());
                    }
                    ir::Inst::Load { dst, slot } => {
                        let ty = self.basic_ty(f.slots[*slot]);
                        temps[*dst] = Some(b.build_load(ty, slots[*slot], "ld").map_err(failed)?);
                    }
                    ir::Inst::Phi { .. } => {} // created in pass 1
                    ir::Inst::Store { slot, val } => {
                        let v = self.value(val, &temps, fv);
                        b.build_store(slots[*slot], v).map_err(failed)?;
                    }
                    ir::Inst::Call { dst, callee, args, .. } => {
                        let target = &m.funcs[*callee];
                        match (target.name.as_str(), pending) {
                            ("fogu_str_none", _) => {
                                // nothing of the program may use it any more
                                if let Some(d) = dst {
                                    temps[*d] = Some(no_error.into());
                                }
                                continue;
                            }
                            ("fogu_err_set", Some(p)) => {
                                b.build_store(p, self.value(&args[0], &temps, fv)).map_err(failed)?;
                                continue;
                            }
                            ("fogu_err_take", Some(p)) => {
                                let e = b.build_load(no_error.get_type(), p, "error").map_err(failed)?;
                                b.build_store(p, no_error).map_err(failed)?;
                                if let Some(d) = dst {
                                    temps[*d] = Some(e);
                                }
                                continue;
                            }
                            _ => {}
                        }
                        let mut a: Vec<BasicMetadataValueEnum> = Vec::with_capacity(args.len());
                        for (i, arg) in args.iter().enumerate() {
                            if !self.takes_address(target, i) {
                                a.push(self.value(arg, &temps, fv).into());
                                continue;
                            }
                            let known = match arg {
                                ir::Value::Temp(t) => pointers.get(t).copied(),
                                ir::Value::Param(i) if self.live(f, *i) > 0 => fv.get_nth_param(*i as u32).map(|p| p.into_pointer_value()),
                                _ => None,
                            };
                            let pointer = match known {
                                Some(p) => p,
                                None => {
                                    let v = self.value(arg, &temps, fv).into_int_value();
                                    b.build_int_to_ptr(v, self.context.ptr_type(AddressSpace::default()), "p").map_err(failed)?
                                }
                            };
                            a.push(pointer.into());
                        }
                        let call = b.build_call(again.filter(|_| target.name == f.name).unwrap_or(fns[*callee]), &a, "call").map_err(failed)?;
                        let mut value = call.try_as_basic_value().basic();
                        if self.is_new(target) {
                            let bytes = match (target.name.as_str(), &args[..]) {
                                ("fogu_list_new", _) => 24,
                                ("fogu_struct_new", [ir::Value::ConstInt(n, _)]) => (*n as u64).max(1) * 8,
                                _ => 8,
                            };
                            call.add_attribute(AttributeLoc::Return, self.attribute("dereferenceable", bytes));
                        }
                        if self.gives_address(target) {
                            let p = value.expect("an address").into_pointer_value();
                            if let Some(d) = dst {
                                pointers.insert(*d, p);
                            }
                            value = Some(b.build_ptr_to_int(p, self.context.i64_type(), "handle").map_err(failed)?.into());
                        }
                        if target.fallible {
                            let both = value.expect("a value and an error").into_struct_value();
                            let last = both.get_type().count_fields() - 1;
                            let error = b.build_extract_value(both, last, "error").map_err(failed)?;
                            b.build_store(pending.expect("it calls one that fails"), error).map_err(failed)?;
                            value = if last == 1 { Some(b.build_extract_value(both, 0, "value").map_err(failed)?) } else { None };
                        } else if let (true, Some(p)) = (LEAVES_AN_ERROR.contains(&target.name.as_str()), pending) {
                            let take = self.module.get_function("fogu_err_take").unwrap_or_else(|| {
                                self.module.add_function("fogu_err_take", no_error.get_type().fn_type(&[], false), None)
                            });
                            let error = b.build_call(take, &[], "error").map_err(failed)?.try_as_basic_value().unwrap_basic();
                            b.build_store(p, error).map_err(failed)?;
                        }
                        if let Some(d) = dst {
                            temps[*d] = Some(value.expect("the callee returns a value"));
                        }
                    }
                }
            }
            match blk.term.as_ref().expect("block without terminator") {
                ir::Term::Ret(v) if f.fallible => {
                    let error = b.build_load(no_error.get_type(), pending.expect("it can fail"), "error").map_err(failed)?;
                    let mut both = self.with_error(f.ret).get_undef();
                    let mut last = 0;
                    if let Some(v) = v {
                        let v = self.value(v, &temps, fv);
                        both = b.build_insert_value(both, v, 0, "both").map_err(failed)?.into_struct_value();
                        last = 1;
                    }
                    let both = b.build_insert_value(both, error, last, "both").map_err(failed)?;
                    b.build_return(Some(&both)).map_err(failed)?;
                }
                ir::Term::Ret(Some(v)) => {
                    let v = self.value(v, &temps, fv);
                    b.build_return(Some(&v)).map_err(failed)?;
                }
                ir::Term::Ret(None) => {
                    b.build_return(None).map_err(failed)?;
                }
                ir::Term::Trap(kind) => {
                    let helper = self.trap_helper(*kind);
                    b.build_call(helper, &[], "").map_err(failed)?;
                    b.build_unreachable().map_err(failed)?;
                }
                ir::Term::Br(t) => {
                    b.build_unconditional_branch(blocks[*t]).map_err(failed)?;
                }
                ir::Term::CondBr { cond, then_bb, else_bb } => {
                    let c = self.value(cond, &temps, fv).into_int_value();
                    b.build_conditional_branch(c, blocks[*then_bb], blocks[*else_bb]).map_err(failed)?;
                }
                ir::Term::Unreachable => {
                    b.build_unreachable().map_err(failed)?;
                }
            }
        }

        // phi incoming entries: one (value, predecessor block) pair per edge
        for (phi, incoming) in phis {
            for (p, v) in incoming {
                let val = self.value(v, &temps, fv);
                phi.add_incoming(&[(&val as &dyn BasicValue<'ctx>, blocks[*p])]);
            }
        }
        Ok(())
    }
}

/// Counts over the LLVM module (to compare Fogu IR, `--fogu-opt` and `-O2`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LlvmMetrics {
    pub functions: usize,
    pub blocks: usize,
    pub insts: usize,
    pub loads: usize,
    pub stores: usize,
    pub allocas: usize,
    pub phis: usize,
}

impl std::fmt::Display for LlvmMetrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "functions={} blocks={} insts={} loads={} stores={} allocas={} phis={}",
            self.functions, self.blocks, self.insts, self.loads, self.stores, self.allocas, self.phis
        )
    }
}

pub fn llvm_metrics(module: &Module<'_>) -> LlvmMetrics {
    use inkwell::values::InstructionOpcode as Op;
    let mut m = LlvmMetrics::default();
    for f in module.get_functions() {
        if f.count_basic_blocks() == 0 {
            continue;
        }
        m.functions += 1;
        for bb in f.get_basic_blocks() {
            m.blocks += 1;
            for inst in bb.get_instructions() {
                m.insts += 1;
                match inst.get_opcode() {
                    Op::Load => m.loads += 1,
                    Op::Store => m.stores += 1,
                    Op::Alloca => m.allocas += 1,
                    Op::Phi => m.phis += 1,
                    _ => {}
                }
            }
        }
    }
    m
}

pub fn opt_level(n: u8) -> OptimizationLevel {
    match n {
        0 => OptimizationLevel::None,
        1 => OptimizationLevel::Less,
        2 => OptimizationLevel::Default,
        _ => OptimizationLevel::Aggressive,
    }
}

/// `triple`: the target, if it is not the default one of this LLVM.
pub fn target_machine(opt: u8, triple: Option<&str>) -> Result<TargetMachine, String> {
    // every processor of `--target`, whatever this one is
    Target::initialize_x86(&InitializationConfig::default());
    Target::initialize_aarch64(&InitializationConfig::default());
    Target::initialize_arm(&InitializationConfig::default());
    Target::initialize_webassembly(&InitializationConfig::default());
    let features = crate::driver::target::TARGETS.iter().find(|t| Some(t.triple) == triple).map_or("", |t| t.features);
    // a module of WebAssembly stays where the linker puts it
    let reloc = if triple.is_some_and(|t| t.starts_with("wasm")) { RelocMode::Static } else { RelocMode::PIC };
    let triple = triple.map_or_else(TargetMachine::get_default_triple, TargetTriple::create);
    let target = Target::from_triple(&triple).map_err(|e| e.to_string())?;
    target
        .create_target_machine(&triple, "generic", features, opt_level(opt), reloc, CodeModel::Default)
        .ok_or_else(|| "could not create LLVM target machine".to_string())
}

/// Lets the module use every instruction of the processor where the compiler is running: what the JIT makes runs nowhere
/// else. The numbers are the same, as no operation is joined with another.
pub fn for_this_processor(module: &Module<'_>) {
    let context = module.get_context();
    let (cpu, features) = (TargetMachine::get_host_cpu_name(), TargetMachine::get_host_cpu_features());
    for f in module.get_functions().filter(|f| f.count_basic_blocks() > 0) {
        for (key, value) in [("target-cpu", &cpu), ("target-features", &features)] {
            f.add_attribute(AttributeLoc::Function, context.create_string_attribute(key, &value.to_string_lossy()));
        }
    }
}

/// Sets triple/data layout and runs the optimisation passes (`-O1..-O3`).
pub fn prepare_module(module: &Module<'_>, machine: &TargetMachine, opt: u8) -> Result<(), String> {
    module.set_triple(&machine.get_triple());
    module.set_data_layout(&machine.get_target_data().get_data_layout());
    if opt > 0 {
        let options = PassBuilderOptions::create();
        if opt > 1 {
            // `x`, `y` and `z` that go through the same steps are done together
            options.set_loop_slp_vectorization(true);
        }
        module
            .run_passes(&format!("default<O{opt}>"), machine, options)
            .map_err(|e| format!("LLVM optimisation failed: {e}"))?;
    }
    module.verify().map_err(|e| format!("LLVM verification after optimisation failed:\n{e}"))
}

/// Does the module have an external function whose name begins with `prefix`?
pub fn declares(module: &Module<'_>, prefix: &str) -> bool {
    module.get_functions().any(|f| f.count_basic_blocks() == 0 && f.get_name().to_bytes().starts_with(prefix.as_bytes()))
}

/// A copy with only what `main` gets to. `by_name`: also what has a name that C can call (no `$`), which a
/// library of `[link]` could call without the program saying so.
pub fn reached<'ctx>(module: &Module<'ctx>, machine: &TargetMachine, by_name: bool) -> Result<Module<'ctx>, String> {
    let rest = module.clone();
    let mut keep = vec!["main".to_string()];
    if by_name {
        let open = |l: Linkage| l == Linkage::External;
        let defined = module.get_functions().filter(|f| f.count_basic_blocks() > 0 && open(f.get_linkage()));
        let defined = defined.map(|f| f.get_name().to_string_lossy().into_owned());
        let globals = module.get_globals().filter(|g| !g.is_declaration() && open(g.get_linkage()));
        let globals = globals.map(|g| g.get_name().to_string_lossy().into_owned());
        keep.extend(defined.chain(globals).filter(|n| n != "main" && !n.is_empty() && !n.contains('$') && !n.contains(';') && !n.contains('>')));
    }
    let preserve: Vec<String> = keep.iter().map(|n| format!("preserve-gv={n}")).collect();
    let passes = format!("internalize<{}>,globaldce", preserve.join(";"));
    rest.run_passes(&passes, machine, PassBuilderOptions::create()).map_err(|e| e.to_string())?;
    Ok(rest)
}

/// What `main` and the functions with a name for C get to. The C library there calls `main` by the name that C gives to
/// one without arguments.
pub fn for_wasm<'ctx>(module: &Module<'ctx>, machine: &TargetMachine) -> Result<Module<'ctx>, String> {
    let rest = reached(module, machine, true)?;
    if let Some(main) = rest.get_function("main") {
        main.as_global_value().set_name("__main_void");
    }
    Ok(rest)
}

pub fn write_object(module: &Module<'_>, machine: &TargetMachine, path: &Path) -> Result<(), String> {
    machine.write_to_file(module, FileType::Object, path).map_err(|e| e.to_string())
}

pub fn write_asm(module: &Module<'_>, machine: &TargetMachine, path: &Path) -> Result<(), String> {
    machine.write_to_file(module, FileType::Assembly, path).map_err(|e| e.to_string())
}

/// What the generated code expects from the C library of Microsoft, which the JIT cannot find by itself.
#[cfg(windows)]
fn windows_symbols() {
    use std::ffi::c_void;
    extern "C" {
        fn __chkstk();
        fn memcpy(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void;
        fn memmove(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void;
        fn memset(to: *mut c_void, value: i32, n: usize) -> *mut c_void;
        static _fltused: i32;
    }
    let symbols = [
        (c"__chkstk", __chkstk as *const ()),
        (c"_fltused", &raw const _fltused as *const ()),
        (c"memcpy", memcpy as *const ()),
        (c"memmove", memmove as *const ()),
        (c"memset", memset as *const ()),
    ];
    for (name, address) in symbols {
        unsafe { inkwell::llvm_sys::support::LLVMAddSymbol(name.as_ptr(), address as *mut _) };
    }
}

/// A function of the C library that programs declare with `extern fn`. All come from the same one: the
/// process has several, and what one allocates another cannot free. POSIX names have a `_` there.
#[cfg(windows)]
fn c_function(name: &str) -> Option<usize> {
    use std::ffi::{c_char, c_void, CString};
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(library: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    let library = unsafe { LoadLibraryA(c"ucrtbase.dll".as_ptr()) };
    if library.is_null() {
        return None;
    }
    [name.to_string(), format!("_{name}")].into_iter().find_map(|n| {
        let n = CString::new(n).ok()?;
        let address = unsafe { GetProcAddress(library, n.as_ptr()) };
        (!address.is_null()).then_some(address as usize)
    })
}

/// Is there a function with that name in this process?
#[cfg(unix)]
fn is_loaded(name: &std::ffi::CStr) -> bool {
    fogu_std::runtime::system::is_loaded(name)
}

/// The C library of the program, or whatever LLVM finds by itself: another library, and what the compiler of C adds.
#[cfg(windows)]
fn is_loaded(name: &std::ffi::CStr) -> bool {
    c_function(&name.to_string_lossy()).is_some() || !unsafe { inkwell::llvm_sys::support::LLVMSearchForAddressOfSymbol(name.as_ptr()) }.is_null()
}

/// LLVM would end the process, with its own words, at the first call of a C function that does not exist.
fn missing_function(module: &Module<'_>, native: Option<&crate::driver::native::Loaded>) -> Result<(), String> {
    // old C libraries have these only for the linker, and LLVM knows them
    const HIDDEN: &[&str] = &["atexit", "stat", "fstat", "lstat", "stat64", "fstat64", "lstat64", "fstatat", "fstatat64", "mknod", "mknod64"];
    let ours: std::collections::HashSet<&str> = crate::frontend::runtime::symbols().into_iter().map(|(name, _)| name).collect();
    for f in module.get_functions().filter(|f| f.count_basic_blocks() == 0 && f.as_global_value().as_pointer_value().get_first_use().is_some()) {
        let name = f.get_name().to_string_lossy();
        let known = name.starts_with("llvm.") || ours.contains(&*name) || HIDDEN.contains(&&*name) || native.is_some_and(|n| n.functions.iter().any(|(n, _)| **n == *name));
        if !known && !is_loaded(f.get_name()) {
            return Err(format!("the C function '{name}' does not exist: is its library in 'link'?"));
        }
    }
    Ok(())
}

/// Runs `main` directly through the LLVM Execution Engine.
pub fn jit_main(module: &Module<'_>, opt: u8) -> Result<i32, String> {
    jit_main_with(module, opt, None)
}

/// With the functions of the libraries of `link`.
pub fn jit_main_with(module: &Module<'_>, opt: u8, native: Option<&crate::driver::native::Loaded>) -> Result<i32, String> {
    Target::initialize_native(&InitializationConfig::default())?;
    #[cfg(windows)]
    windows_symbols();
    let ee = module.create_jit_execution_engine(opt_level(opt)).map_err(|e| e.to_string())?;
    for (name, addr) in crate::frontend::runtime::symbols() {
        if let Some(f) = module.get_function(name) {
            ee.add_global_mapping(&f, addr);
        }
    }
    for (name, address) in native.iter().flat_map(|n| &n.functions) {
        if let Some(f) = module.get_function(name) {
            ee.add_global_mapping(&f, *address);
        }
    }
    #[cfg(windows)]
    for f in module.get_functions().filter(|_| native.is_none()).filter(|f| f.count_basic_blocks() == 0) {
        let name = f.get_name().to_string_lossy();
        if !name.starts_with("fogu_") && !name.starts_with("llvm.") {
            if let Some(address) = c_function(&name) {
                ee.add_global_mapping(&f, address);
            }
        }
    }
    missing_function(module, native)?;
    // and the libraries learn where the functions of the program are, that they call by their names
    for (name, place) in native.iter().flat_map(|n| &n.wanted) {
        let address = ee.get_function_address(name).map_err(|e| format!("JIT: {name}: {e}"))?;
        unsafe { *(*place as *mut usize) = address };
    }
    let code = unsafe {
        let main = ee
            .get_function::<unsafe extern "C" fn() -> i32>("main")
            .map_err(|e| format!("JIT: {e}"))?;
        // `fogu test`: the copies of this process run it
        #[cfg(unix)]
        fogu_std::base::test::serve();
        fogu_std::base::test::begin();
        main.call()
    };
    if let Some(n) = native {
        let flush: unsafe extern "C" fn() = unsafe { std::mem::transmute(n.flush) };
        unsafe { flush() };
    }
    // that library has its own buffers for what the program wrote with its functions
    #[cfg(windows)]
    if let Some(address) = c_function("fflush") {
        let flush: unsafe extern "C" fn(*mut std::ffi::c_void) -> i32 = unsafe { std::mem::transmute(address) };
        unsafe { flush(std::ptr::null_mut()) };
    }
    // C may have kept a function of the program, and call it when the process ends: it has to be there, to say that it is late
    if module.get_functions().any(|f| f.get_name().to_bytes() == b"fogu_callback_enter") {
        std::mem::forget(ee);
    }
    Ok(code)
}
