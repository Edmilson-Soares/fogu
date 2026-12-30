//! Bodies of the `__fogu_*` functions requested by the lowering: checked arithmetic,
//! `float` operations, conversions and globals. They are internal and marked `alwaysinline`.

use super::llvm::{failed, LlvmBackend};
use crate::ir;
use inkwell::attributes::{Attribute, AttributeLoc};
use inkwell::intrinsics::Intrinsic;
use inkwell::module::Linkage;
use inkwell::types::{BasicMetadataTypeEnum, BasicType, BasicTypeEnum};
use inkwell::values::{BasicMetadataValueEnum, BasicValue, BasicValueEnum, FunctionValue, InstructionValue, IntValue, MetadataValue, PointerValue};
use inkwell::{AddressSpace, FloatPredicate, IntPredicate};

impl<'ctx> LlvmBackend<'ctx> {
    pub(super) fn define_helper(&self, f: &ir::Func, fv: FunctionValue<'ctx>) -> Result<(), String> {
        let ctx = self.context;
        let b = &self.builder;
        fv.set_linkage(Linkage::Internal);
        let attr = ctx.create_enum_attribute(Attribute::get_named_enum_kind_id("alwaysinline"), 0);
        fv.add_attribute(AttributeLoc::Function, attr);
        b.position_at_end(ctx.append_basic_block(fv, "entry"));
        let arg = |i| fv.get_nth_param(i).expect("helper parameter");
        let i64t = ctx.i64_type();
        // an address comes as a pointer (`takes_address`), and goes through here as the number that it is
        let first = match fv.get_nth_param(0) {
            Some(BasicValueEnum::PointerValue(p)) if f.params[0] == crate::types::Ty::I64 => Some(b.build_ptr_to_int(p, i64t, "at").map_err(failed)?),
            _ => None,
        };
        let int = |i: u32| first.filter(|_| i == 0).unwrap_or_else(|| arg(i).into_int_value());
        let flt = |i| arg(i).into_float_value();
        let gives_address = self.gives_address(f);
        let ret = |v: &dyn BasicValue<'ctx>| {
            if gives_address {
                let p = self.address(v.as_basic_value_enum().into_int_value())?;
                return b.build_return(Some(&p)).map(|_| ()).map_err(failed);
            }
            b.build_return(Some(v)).map(|_| ()).map_err(failed)
        };

        if let Some(n) = f.name.strip_prefix("__fogu_gload.") {
            let g = self.global(n, f.ret);
            let v = b.build_load(self.basic_ty(f.ret), g, "g").map_err(failed)?;
            return ret(&v);
        }
        if let Some(n) = f.name.strip_prefix("__fogu_gstore.") {
            let g = self.global(n, f.params[0]);
            b.build_store(g, arg(0)).map_err(failed)?;
            b.build_return(None).map_err(failed)?;
            return Ok(());
        }
        if let Some((code, what)) = f.name.strip_prefix("__fogu_peek.").and_then(|n| n.split_once('.')) {
            let addr = self.address(int(0))?;
            let (mut t, signed) = self.c_type(code);
            let (what, size) = what.split_once(':').map_or((what, None), |(what, size)| (what, size.parse::<u64>().ok()));
            // with 64 bits a handle is the address itself
            let live = size.filter(|_| self.word_bits == 64);
            if live.is_some() {
                t = ctx.ptr_type(Default::default()).into();
            }
            let v = b.build_load(t, addr, "v").map_err(failed)?;
            self.tag(v.as_instruction_value(), what);
            if let (Some(size), Some(i)) = (live, v.as_instruction_value()) {
                let size = ctx.metadata_node(&[i64t.const_int(size, false).into()]);
                i.set_metadata(size, ctx.get_kind_id("dereferenceable")).expect("a load takes metadata");
                i.set_metadata(ctx.metadata_node(&[]), ctx.get_kind_id("nonnull")).expect("a load takes metadata");
                let eight = ctx.metadata_node(&[i64t.const_int(8, false).into()]);
                i.set_metadata(eight, ctx.get_kind_id("align")).expect("a load takes metadata");
                return ret(&b.build_ptr_to_int(v.into_pointer_value(), i64t, "handle").map_err(failed)?);
            }
            return ret(&self.widen(v, code, signed)?);
        }
        if let Some((code, what)) = f.name.strip_prefix("__fogu_poke.").and_then(|n| n.split_once('.')) {
            let addr = self.address(int(0))?;
            let v = self.narrow(arg(1), code)?;
            self.tag(Some(b.build_store(addr, v).map_err(failed)?), what);
            b.build_return(None).map_err(failed)?;
            return Ok(());
        }
        if let Some(size) = f.name.strip_prefix("__fogu_offset.") {
            // `p`: a pointer of C, with 4 bytes in a system of 32 bits
            let size = match size {
                "p" => i64t.const_int(u64::from(self.word_bits / 8), false),
                n => i64t.const_int(n.parse().map_err(|_| "bad offset".to_string())?, false),
            };
            let bytes = b.build_int_mul(int(1), size, "bytes").map_err(failed)?;
            return ret(&self.after(int(0), bytes)?);
        }
        if let Some(target) = f.name.strip_prefix("__fogu_fnaddr.") {
            // the address of a function (a task's entry point)
            let mut function = self.module.get_function(&super::llvm::symbol(target)).ok_or("unknown task entry")?;
            if self.wasm && target.starts_with("$shown$") {
                function = self.without_result(function)?;
            }
            let pointer = function.as_global_value().as_pointer_value();
            return ret(&b.build_ptr_to_int(pointer, i64t, "fn").map_err(failed)?);
        }
        if let Some(spec) = f.name.strip_prefix("__fogu_callback.") {
            let pointer = self.callback(spec, None)?;
            return ret(&b.build_ptr_to_int(pointer, i64t, "fn").map_err(failed)?);
        }
        if let Some((name, spec)) = f.name.strip_prefix("__fogu_for_c.").and_then(|n| n.split_once('.')) {
            self.callback(spec, Some(name))?;
            b.build_return(None).map_err(failed)?;
            return Ok(());
        }
        if let Some(spec) = f.name.strip_prefix("__fogu_ffi_apart.") {
            return self.define_ffi(spec, fv, true);
        }
        if let Some(spec) = f.name.strip_prefix("__fogu_ffi.") {
            return self.define_ffi(spec, fv, false);
        }
        if f.name.starts_with("__fogu_range.") {
            let (v, lo, hi) = (int(0), int(1), int(2));
            let below = b.build_int_compare(IntPredicate::SLT, v, lo, "lo").map_err(failed)?;
            let above = b.build_int_compare(IntPredicate::SGT, v, hi, "hi").map_err(failed)?;
            self.guard(fv, b.build_or(below, above, "out").map_err(failed)?, 1)?;
            return ret(&v);
        }
        if let Some(kind) = f.name.strip_prefix("__fogu_wrap.") {
            let (signed, bits) = kind.split_at(1);
            let small = match bits {
                "8" => ctx.i8_type(),
                "16" => ctx.i16_type(),
                _ => ctx.i32_type(),
            };
            let cut = b.build_int_truncate(int(0), small, "cut").map_err(failed)?;
            let wide = if signed == "i" {
                b.build_int_s_extend(cut, i64t, "w")
            } else {
                b.build_int_z_extend(cut, i64t, "w")
            };
            return ret(&wide.map_err(failed)?);
        }
        match &f.name["__fogu_".len()..] {
            op @ ("add" | "sub" | "mul") => {
                let v = self.checked(fv, &format!("s{op}"), int(0), int(1))?;
                ret(&v)
            }
            "and" => ret(&b.build_and(int(0), int(1), "and").map_err(failed)?),
            "or" => ret(&b.build_or(int(0), int(1), "or").map_err(failed)?),
            "xor" => ret(&b.build_xor(int(0), int(1), "xor").map_err(failed)?),
            op @ ("shl" | "shr" | "ushr") => {
                let (x, by) = (int(0), int(1));
                let negative = b.build_int_compare(IntPredicate::SLT, by, i64t.const_zero(), "neg").map_err(failed)?;
                self.guard(fv, negative, 3)?;
                // 64 places or more leave nothing, or only the sign
                let last = i64t.const_int(63, false);
                let far = b.build_int_compare(IntPredicate::SGT, by, last, "far").map_err(failed)?;
                let places = b.build_select(far, last, by, "by").map_err(failed)?.into_int_value();
                if op == "shr" {
                    return ret(&b.build_right_shift(x, places, true, "shr").map_err(failed)?);
                }
                let moved = if op == "shl" { b.build_left_shift(x, places, "shl") } else { b.build_right_shift(x, places, false, "shr") };
                ret(&b.build_select(far, i64t.const_zero(), moved.map_err(failed)?, "r").map_err(failed)?)
            }
            "neg" => {
                let v = self.checked(fv, "ssub", i64t.const_zero(), int(0))?;
                ret(&v)
            }
            op @ ("div" | "rem") => {
                let (x, y) = (int(0), int(1));
                let cmp = |a, c, name| b.build_int_compare(IntPredicate::EQ, a, c, name).map_err(failed);
                self.guard(fv, cmp(y, i64t.const_zero(), "zero")?, 0)?;
                let m1 = cmp(y, i64t.const_all_ones(), "m1")?;
                if op == "div" {
                    let min = cmp(x, i64t.const_int(1u64 << 63, false), "min")?;
                    self.guard(fv, b.build_and(m1, min, "ovf").map_err(failed)?, 1)?;
                    ret(&b.build_int_signed_div(x, y, "div").map_err(failed)?)
                } else {
                    // x % -1 is 0 (also for the smallest integer, where `srem` would be undefined)
                    let safe = b
                        .build_select(m1, i64t.const_int(1, false), y, "d")
                        .map_err(failed)?
                        .into_int_value();
                    ret(&b.build_int_signed_rem(x, safe, "rem").map_err(failed)?)
                }
            }
            op @ ("uadd" | "usub" | "umul") => {
                let v = self.checked(fv, op, int(0), int(1))?;
                ret(&v)
            }
            op @ ("udiv" | "urem") => {
                let (x, y) = (int(0), int(1));
                let zero = b.build_int_compare(IntPredicate::EQ, y, i64t.const_zero(), "zero").map_err(failed)?;
                self.guard(fv, zero, 0)?;
                if op == "udiv" {
                    ret(&b.build_int_unsigned_div(x, y, "div").map_err(failed)?)
                } else {
                    ret(&b.build_int_unsigned_rem(x, y, "rem").map_err(failed)?)
                }
            }
            op @ ("ult" | "ule") => {
                let p = if op == "ult" { IntPredicate::ULT } else { IntPredicate::ULE };
                ret(&b.build_int_compare(p, int(0), int(1), "c").map_err(failed)?)
            }
            "p2i" => ret(&b.build_ptr_to_int(arg(0).into_pointer_value(), i64t, "p").map_err(failed)?),
            "u2f" => ret(&b.build_unsigned_int_to_float(int(0), ctx.f64_type(), "f").map_err(failed)?),
            "fround" => {
                let small = b.build_float_trunc(flt(0), ctx.f32_type(), "s").map_err(failed)?;
                ret(&b.build_float_ext(small, ctx.f64_type(), "d").map_err(failed)?)
            }
            "fconst" => ret(&b.build_bit_cast(int(0), ctx.f64_type(), "f").map_err(failed)?),
            "fadd" => ret(&b.build_float_add(flt(0), flt(1), "f").map_err(failed)?),
            "fsub" => ret(&b.build_float_sub(flt(0), flt(1), "f").map_err(failed)?),
            "fmul" => ret(&b.build_float_mul(flt(0), flt(1), "f").map_err(failed)?),
            "fdiv" => ret(&b.build_float_div(flt(0), flt(1), "f").map_err(failed)?),
            "fneg" => ret(&b.build_float_neg(flt(0), "f").map_err(failed)?),
            op @ ("feq" | "fne" | "flt" | "fle") => {
                let p = match op {
                    "feq" => FloatPredicate::OEQ,
                    "fne" => FloatPredicate::UNE,
                    "flt" => FloatPredicate::OLT,
                    _ => FloatPredicate::OLE,
                };
                ret(&b.build_float_compare(p, flt(0), flt(1), "c").map_err(failed)?)
            }
            "i2f" => ret(&b.build_signed_int_to_float(int(0), ctx.f64_type(), "f").map_err(failed)?),
            op @ ("i2s" | "u2s") => {
                let small = if op == "i2s" { b.build_signed_int_to_float(int(0), ctx.f32_type(), "s") } else { b.build_unsigned_int_to_float(int(0), ctx.f32_type(), "s") };
                ret(&b.build_float_ext(small.map_err(failed)?, ctx.f64_type(), "d").map_err(failed)?)
            }
            // as `struct List` of crates/fogu-std/src/runtime/list.rs: length, capacity, items
            "list_len" => ret(&self.header(int(0), 0)?),
            "list_at" => {
                let (list, k) = (int(0), self.inside(fv, int(0), int(1), "fogu_list_at", &[int(0).into(), int(1).into()])?);
                let bytes = b.build_int_mul(k, i64t.const_int(8, false), "bytes").map_err(failed)?;
                ret(&self.after(self.header(list, 16)?, bytes)?)
            }
            // when `src/ir/once.rs` already knows that the position is inside
            "list_item" => {
                let bytes = b.build_int_mul(int(1), i64t.const_int(8, false), "bytes").map_err(failed)?;
                ret(&self.after(self.header(int(0), 16)?, bytes)?)
            }
            "bytes_item" => {
                let addr = self.address(self.after(self.header(int(0), 16)?, int(1))?)?;
                let v = b.build_load(ctx.i8_type(), addr, "v").map_err(failed)?;
                self.tag(v.as_instruction_value(), "byte");
                ret(&b.build_int_z_extend(v.into_int_value(), i64t, "w").map_err(failed)?)
            }
            // the place of a new element: the runtime makes room when there is none
            "list_grow" => {
                let list = int(0);
                let (length, capacity) = (self.header(list, 0)?, self.header(list, 8)?);
                let room = b.build_int_compare(IntPredicate::SLT, length, capacity, "room").map_err(failed)?;
                let (full, ok) = (ctx.append_basic_block(fv, "full"), ctx.append_basic_block(fv, "ok"));
                b.build_conditional_branch(room, ok, full).map_err(failed)?;
                b.position_at_end(full);
                let grow = self.module.get_function("fogu_list_grow").unwrap_or_else(|| {
                    let f = self.module.add_function("fogu_list_grow", i64t.fn_type(&[i64t.into()], false), None);
                    for name in ["cold", "nounwind"] {
                        f.add_attribute(AttributeLoc::Function, ctx.create_enum_attribute(Attribute::get_named_enum_kind_id(name), 0));
                    }
                    f
                });
                let addr = b.build_call(grow, &[list.into()], "addr").map_err(failed)?.try_as_basic_value().unwrap_basic();
                ret(&addr)?;
                b.position_at_end(ok);
                let bytes = b.build_int_mul(length, i64t.const_int(8, false), "bytes").map_err(failed)?;
                let addr = self.after(self.header(list, 16)?, bytes)?;
                b.build_store(self.address(addr)?, i64t.const_zero()).map_err(failed)?;
                let more = b.build_int_add(length, i64t.const_int(1, false), "more").map_err(failed)?;
                self.tag(Some(b.build_store(self.address(list)?, more).map_err(failed)?), "header");
                ret(&addr)
            }
            // as `struct Bytes` of crates/fogu-std/src/runtime/bytes.rs: length, capacity, data
            "bytes_len" => ret(&self.header(int(0), 0)?),
            "bytes_get" => {
                let k = self.inside(fv, int(0), int(1), "fogu_bytes_get", &[int(0).into(), int(1).into()])?;
                let addr = self.address(self.after(self.header(int(0), 16)?, k)?)?;
                let v = b.build_load(ctx.i8_type(), addr, "v").map_err(failed)?;
                self.tag(v.as_instruction_value(), "byte");
                ret(&b.build_int_z_extend(v.into_int_value(), i64t, "w").map_err(failed)?)
            }
            "bytes_set" => {
                let (h, i, v) = (int(0), int(1), int(2));
                // the runtime says which of the two is wrong
                let big = b.build_int_compare(IntPredicate::UGT, v, i64t.const_int(255, false), "big").map_err(failed)?;
                let i = b.build_select(big, i64t.const_int(i64::MAX as u64, false), i, "i").map_err(failed)?.into_int_value();
                let k = self.inside(fv, h, i, "fogu_bytes_set", &[h.into(), int(1).into(), v.into()])?;
                let addr = self.address(self.after(self.header(h, 16)?, k)?)?;
                let v = b.build_int_truncate(v, ctx.i8_type(), "cut").map_err(failed)?;
                self.tag(Some(b.build_store(addr, v).map_err(failed)?), "byte");
                b.build_return(None).map_err(failed)?;
                Ok(())
            }
            // of an index and a value already seen to be right (`ir/once.rs`)
            "bytes_put" => {
                let addr = self.address(self.after(self.header(int(0), 16)?, int(1))?)?;
                let v = b.build_int_truncate(int(2), ctx.i8_type(), "cut").map_err(failed)?;
                self.tag(Some(b.build_store(addr, v).map_err(failed)?), "byte");
                b.build_return(None).map_err(failed)?;
                Ok(())
            }
            "b2i" => ret(&b.build_int_z_extend(int(0), i64t, "z").map_err(failed)?),
            other => Err(format!("unknown helper __fogu_{other}")),
        }
    }

    /// In-memory (and C ABI) type of a code, and whether it is signed.
    fn c_type(&self, code: &str) -> (BasicTypeEnum<'ctx>, bool) {
        let ctx = self.context;
        let signed = code.starts_with('i');
        let t = match code {
            "b" => ctx.bool_type().into(),
            "i8" | "u8" => ctx.i8_type().into(),
            "i16" | "u16" => ctx.i16_type().into(),
            "i32" | "u32" => ctx.i32_type().into(),
            "usize" | "isize" => self.word().into(),
            "f32" => ctx.f32_type().into(),
            "f64" => ctx.f64_type().into(),
            "p" | "s" => ctx.ptr_type(Default::default()).into(),
            _ => ctx.i64_type().into(),
        };
        (t, signed)
    }

    /// `size_t`.
    fn word(&self) -> inkwell::types::IntType<'ctx> {
        self.context.custom_width_int_type(std::num::NonZeroU32::new(self.word_bits).expect("a pointer has bits")).expect("32 or 64")
    }

    /// What memory this instruction uses, for LLVM: a write to one kind is never a write to another. `header` is the
    /// length and the place of a list or of a `bytes`; the others are what the program keeps, by its type (`kept_as` in
    /// `src/frontend/lower.rs`), and `contents` may be any of those.
    pub(super) fn tag(&self, i: Option<InstructionValue<'ctx>>, what: &str) {
        let ctx = self.context;
        let node = |name: &str, parent: MetadataValue<'ctx>| {
            ctx.metadata_node(&[ctx.metadata_string(name).into(), parent.into(), ctx.i64_type().const_zero().into()])
        };
        let root = ctx.metadata_node(&[ctx.metadata_string("fogu").into()]);
        let ty = match what {
            "header" | "contents" => node(what, root),
            kind => node(kind, node("contents", root)),
        };
        let tag = ctx.metadata_node(&[ty.into(), ty.into(), ctx.i64_type().const_zero().into()]);
        if let Some(i) = i {
            i.set_metadata(tag, ctx.get_kind_id("tbaa")).expect("an instruction takes metadata");
        }
    }

    /// The word at `offset` of a list or of a `bytes`.
    fn header(&self, h: IntValue<'ctx>, offset: u64) -> Result<IntValue<'ctx>, String> {
        let (b, i64t) = (&self.builder, self.context.i64_type());
        let field = self.after(h, i64t.const_int(offset, false))?;
        let v = b.build_load(i64t, self.address(field)?, "word").map_err(failed)?;
        self.tag(v.as_instruction_value(), "header");
        if let (true, Some(i)) = (offset < 16, v.as_instruction_value()) {
            // a length and a capacity are not negative
            let range = self.context.metadata_node(&[i64t.const_zero().into(), i64t.const_int(1 << 63, false).into()]);
            i.set_metadata(range, self.context.get_kind_id("range")).expect("a load takes metadata");
        }
        Ok(v.into_int_value())
    }

    /// The address `bytes` after another one. With 64 bits LLVM is told that it is a place in the same memory.
    fn after(&self, address: IntValue<'ctx>, bytes: IntValue<'ctx>) -> Result<IntValue<'ctx>, String> {
        let (b, ctx) = (&self.builder, self.context);
        if self.word_bits != 64 {
            return b.build_int_add(address, bytes, "addr").map_err(failed);
        }
        let from = self.address(address)?;
        let to = unsafe { b.build_gep(ctx.i8_type(), from, &[bytes], "place") }.map_err(failed)?;
        b.build_ptr_to_int(to, ctx.i64_type(), "addr").map_err(failed)
    }

    /// The position of `i` in the list or `bytes` `h`: a negative one counts from the end. Outside, `ends`, a function
    /// of the runtime, looks again and ends the program with its message.
    fn inside(&self, fv: FunctionValue<'ctx>, h: IntValue<'ctx>, i: IntValue<'ctx>, ends: &str, args: &[BasicMetadataValueEnum<'ctx>]) -> Result<IntValue<'ctx>, String> {
        let (ctx, b, i64t) = (self.context, &self.builder, self.context.i64_type());
        let length = self.header(h, 0)?;
        let negative = b.build_int_compare(IntPredicate::SLT, i, i64t.const_zero(), "neg").map_err(failed)?;
        let from_end = b.build_int_add(i, length, "end").map_err(failed)?;
        let k = b.build_select(negative, from_end, i, "k").map_err(failed)?.into_int_value();
        let out = b.build_int_compare(IntPredicate::UGE, k, length, "out").map_err(failed)?;
        let (fail, ok) = (ctx.append_basic_block(fv, "fail"), ctx.append_basic_block(fv, "ok"));
        b.build_conditional_branch(out, fail, ok).map_err(failed)?;
        b.position_at_end(fail);
        let place = fv.get_last_param().expect("the place of the check");
        let args = [args, &[place.into()]].concat();
        let ends = self.module.get_function(ends).unwrap_or_else(|| {
            let mut params: Vec<BasicMetadataTypeEnum> = fv.get_type().get_param_types();
            // the runtime takes the handle as a number
            params[0] = i64t.into();
            // WebAssembly wants its whole type, also here, where it does not return
            let t = if self.wasm && ends != "fogu_bytes_set" { i64t.fn_type(&params, false) } else { ctx.void_type().fn_type(&params, false) };
            let f = self.module.add_function(ends, t, None);
            for name in ["cold", "noreturn", "nounwind"] {
                f.add_attribute(AttributeLoc::Function, ctx.create_enum_attribute(Attribute::get_named_enum_kind_id(name), 0));
            }
            f
        });
        b.build_call(ends, &args, "").map_err(failed)?;
        b.build_unreachable().map_err(failed)?;
        b.position_at_end(ok);
        Ok(k)
    }

    /// A function that calls this one, which takes a number, and gives nothing. WebAssembly checks the type of a function
    /// when its address is called, and the runtime wants nothing from it.
    fn without_result(&self, f: FunctionValue<'ctx>) -> Result<FunctionValue<'ctx>, String> {
        let t = self.context.void_type().fn_type(&[self.context.i64_type().into()], false);
        let of = self.module.add_function(&format!("{}$void", f.get_name().to_string_lossy()), t, Some(Linkage::Internal));
        let b = self.context.create_builder();
        b.position_at_end(self.context.append_basic_block(of, "entry"));
        b.build_call(f, &[of.get_nth_param(0).expect("one parameter").into()], "").map_err(failed)?;
        b.build_return(None).map_err(failed)?;
        Ok(of)
    }

    fn address(&self, v: IntValue<'ctx>) -> Result<PointerValue<'ctx>, String> {
        let t = self.context.ptr_type(Default::default());
        self.builder.build_int_to_ptr(v, t, "addr").map_err(failed)
    }

    /// In-memory value -> IR value (i64, f64, i1 or text pointer).
    fn widen(&self, v: BasicValueEnum<'ctx>, code: &str, signed: bool) -> Result<BasicValueEnum<'ctx>, String> {
        let b = &self.builder;
        let i64t = self.context.i64_type();
        Ok(match code {
            "isize" => b.build_int_s_extend_or_bit_cast(v.into_int_value(), i64t, "w").map_err(failed)?.into(),
            "usize" => b.build_int_z_extend_or_bit_cast(v.into_int_value(), i64t, "w").map_err(failed)?.into(),
            "i8" | "i16" | "i32" if signed => b.build_int_s_extend(v.into_int_value(), i64t, "w").map_err(failed)?.into(),
            "u8" | "u16" | "u32" => b.build_int_z_extend(v.into_int_value(), i64t, "w").map_err(failed)?.into(),
            "f32" => b.build_float_ext(v.into_float_value(), self.context.f64_type(), "w").map_err(failed)?.into(),
            "p" => b.build_ptr_to_int(v.into_pointer_value(), i64t, "w").map_err(failed)?.into(),
            _ => v,
        })
    }

    /// IR value -> in-memory value.
    fn narrow(&self, v: BasicValueEnum<'ctx>, code: &str) -> Result<BasicValueEnum<'ctx>, String> {
        let b = &self.builder;
        Ok(match code {
            "i8" | "i16" | "i32" | "u8" | "u16" | "u32" => {
                let t = self.c_type(code).0.into_int_type();
                b.build_int_truncate(v.into_int_value(), t, "n").map_err(failed)?.into()
            }
            "usize" | "isize" => b.build_int_truncate_or_bit_cast(v.into_int_value(), self.word(), "n").map_err(failed)?.into(),
            "f32" => b.build_float_trunc(v.into_float_value(), self.context.f32_type(), "n").map_err(failed)?.into(),
            "p" => self.address(v.into_int_value())?.into(),
            _ => v,
        })
    }

    /// `name.return.param...`: calls the C function with its own types; `apart`, in another thread.
    fn define_ffi(&self, spec: &str, fv: FunctionValue<'ctx>, apart: bool) -> Result<(), String> {
        let b = &self.builder;
        let mut parts = spec.split('.');
        let name = parts.next().ok_or("bad ffi helper")?;
        let ret = parts.next().ok_or("bad ffi helper")?;
        let codes: Vec<&str> = parts.collect();
        let params: Vec<BasicMetadataTypeEnum> = codes.iter().map(|c| self.c_type(c).0.into()).collect();
        let ty = match ret {
            "v" => self.context.void_type().fn_type(&params, false),
            r => self.c_type(r).0.fn_type(&params, false),
        };
        // an instruction of the processor, or a function of the numbers it receives: the memory stays as it is
        if let Some(op) = name.strip_prefix("fogu_math_") {
            if let "sqrt" | "floor" | "ceil" | "trunc" = op {
                let f64t = self.context.f64_type();
                let decl = Intrinsic::find(&format!("llvm.{op}")).and_then(|i| i.get_declaration(&self.module, &[f64t.into()]));
                let decl = decl.ok_or_else(|| format!("missing intrinsic llvm.{op}"))?;
                let x = fv.get_first_param().ok_or("missing ffi parameter")?;
                let v = b.build_call(decl, &[x.into()], "v").map_err(failed)?.try_as_basic_value().unwrap_basic();
                b.build_return(Some(&v)).map_err(failed)?;
                return Ok(());
            }
        }
        let target = match self.module.get_function(name) {
            Some(f) if f.get_type() == ty => f,
            Some(_) => return Err(format!("'{name}' is already used by the runtime with another signature")),
            None => {
                let f = self.module.add_function(name, ty, None);
                // the C ABI requires sign or zero extension for the small types
                for (i, c) in codes.iter().enumerate() {
                    let ext = match *c {
                        "i8" | "i16" => "signext",
                        "u8" | "u16" | "b" => "zeroext",
                        _ => continue,
                    };
                    let a = self.context.create_enum_attribute(Attribute::get_named_enum_kind_id(ext), 0);
                    f.add_attribute(AttributeLoc::Param(i as u32), a);
                }
                f
            }
        };
        let mut args: Vec<BasicMetadataValueEnum> = Vec::new();
        for (i, c) in codes.iter().enumerate() {
            let v = fv.get_nth_param(i as u32).ok_or("missing ffi parameter")?;
            args.push(self.narrow(v, c)?.into());
        }
        if apart {
            let v = self.apart(target, &codes, &args, ret)?;
            return b.build_return(v.as_ref().map(|v| v as &dyn BasicValue)).map(|_| ()).map_err(failed);
        }
        let call = b.build_call(target, &args, "c").map_err(failed)?;
        if ret == "v" {
            b.build_return(None).map_err(failed)?;
        } else {
            let v = call.try_as_basic_value().unwrap_basic();
            let v = self.widen(v, ret, ret.starts_with('i'))?;
            b.build_return(Some(&v)).map_err(failed)?;
        }
        Ok(())
    }

    /// Calls `target` in another thread, while the other tasks go on. The arguments go in places of 8 bytes, that the
    /// runtime copies, and a function made here takes them from there; the first place gets the result.
    fn apart(&self, target: FunctionValue<'ctx>, codes: &[&str], args: &[BasicMetadataValueEnum<'ctx>], ret: &str) -> Result<Option<BasicValueEnum<'ctx>>, String> {
        let (ctx, b) = (self.context, &self.builder);
        let (i64t, ptr) = (ctx.i64_type(), ctx.ptr_type(AddressSpace::default()));
        let here = b.get_insert_block().ok_or("no place for a call")?;
        let at = |places: PointerValue<'ctx>, i: usize| unsafe { b.build_gep(i64t, places, &[i64t.const_int(i as u64, false)], "at").map_err(failed) };
        let name = format!("fogu.apart.{}", target.get_name().to_string_lossy());
        let other = self.module.add_function(&name, ctx.void_type().fn_type(&[ptr.into()], false), Some(Linkage::Internal));
        b.position_at_end(ctx.append_basic_block(other, "entry"));
        let places = other.get_first_param().ok_or("missing places")?.into_pointer_value();
        let mut given: Vec<BasicMetadataValueEnum> = Vec::new();
        for (i, code) in codes.iter().enumerate() {
            given.push(b.build_load(self.c_type(code).0, at(places, i + 1)?, "a").map_err(failed)?.into());
        }
        let call = b.build_call(target, &given, "c").map_err(failed)?;
        if ret != "v" {
            b.build_store(at(places, 0)?, call.try_as_basic_value().unwrap_basic()).map_err(failed)?;
        }
        b.build_return(None).map_err(failed)?;
        b.position_at_end(here);
        let places = b.build_alloca(i64t.array_type(codes.len() as u32 + 1), "places").map_err(failed)?;
        let mut texts = 0u64;
        for (i, (code, v)) in codes.iter().zip(args).enumerate() {
            let v = BasicValueEnum::try_from(*v).map_err(|_| "bad argument for C")?;
            b.build_store(at(places, i + 1)?, v).map_err(failed)?;
            if *code == "s" {
                texts |= 1 << (i + 1);
            }
        }
        let run = self.module.get_function("fogu_c_apart").unwrap_or_else(|| {
            self.module.add_function("fogu_c_apart", ctx.void_type().fn_type(&[ptr.into(), ptr.into(), i64t.into(), i64t.into()], false), None)
        });
        let count = i64t.const_int(codes.len() as u64 + 1, false);
        b.build_call(run, &[other.as_global_value().as_pointer_value().into(), places.into(), count.into(), i64t.const_int(texts, false).into()], "").map_err(failed)?;
        if ret == "v" {
            return Ok(None);
        }
        let v = b.build_load(self.c_type(ret).0, at(places, 0)?, "r").map_err(failed)?;
        self.widen(v, ret, ret.starts_with('i')).map(Some)
    }

    /// `return.param,param.name`: a function with the calling rules of C that calls this one of the program. With a
    /// name, the C of `link` can call it by that name.
    fn callback(&self, spec: &str, known: Option<&str>) -> Result<PointerValue<'ctx>, String> {
        let mut parts = spec.splitn(3, '.');
        let (Some(ret), Some(codes), Some(name)) = (parts.next(), parts.next(), parts.next()) else { return Err("bad callback helper".into()) };
        let codes: Vec<&str> = codes.split(',').filter(|c| !c.is_empty()).collect();
        let params: Vec<BasicMetadataTypeEnum> = codes.iter().map(|c| self.c_type(c).0.into()).collect();
        let ty = match ret {
            "v" => self.context.void_type().fn_type(&params, false),
            r => self.c_type(r).0.fn_type(&params, false),
        };
        let target = self.module.get_function(&super::llvm::symbol(name)).ok_or("unknown function for C")?;
        // a small number may come with anything in the bits that it does not use: only what goes back is extended
        let f = match known {
            Some(known) if self.module.get_function(known).is_some() => return Err(format!("'{known}' is already used by the runtime")),
            Some(known) => self.module.add_function(known, ty, Some(Linkage::External)),
            None => self.module.add_function(&format!("fogu.callback.{name}"), ty, Some(Linkage::Internal)),
        };
        let extended = match ret {
            "i8" | "i16" => Some("signext"),
            "u8" | "u16" | "b" => Some("zeroext"),
            _ => None,
        };
        if let Some(kind) = extended {
            f.add_attribute(AttributeLoc::Return, self.context.create_enum_attribute(Attribute::get_named_enum_kind_id(kind), 0));
        }
        let b = &self.builder;
        let before = b.get_insert_block();
        b.position_at_end(self.context.append_basic_block(f, "entry"));
        let enter = self.module.get_function("fogu_callback_enter").unwrap_or_else(|| {
            self.module.add_function("fogu_callback_enter", self.context.void_type().fn_type(&[], false), None)
        });
        b.build_call(enter, &[], "").map_err(failed)?;
        let mut args: Vec<BasicMetadataValueEnum> = Vec::new();
        for (i, code) in codes.iter().enumerate() {
            let v = f.get_nth_param(i as u32).ok_or("missing callback parameter")?;
            args.push(self.widen(v, code, code.starts_with('i'))?.into());
        }
        let call = b.build_call(target, &args, "r").map_err(failed)?;
        // the compiler gives its own functions a quicker way to be called than that of C
        call.set_call_convention(target.get_call_conventions());
        if ret == "v" {
            b.build_return(None).map_err(failed)?;
        } else {
            let v = self.narrow(call.try_as_basic_value().unwrap_basic(), ret)?;
            b.build_return(Some(&v)).map_err(failed)?;
        }
        if let Some(block) = before {
            b.position_at_end(block);
        }
        Ok(f.as_global_value().as_pointer_value())
    }

    /// Where the files of `fogu:embedded` are: a constant, that is there once.
    pub(super) fn define_files(&self, f: &ir::Func, fv: FunctionValue<'ctx>, files: &[u8]) -> Result<(), String> {
        let b = &self.builder;
        fv.set_linkage(Linkage::Internal);
        b.position_at_end(self.context.append_basic_block(fv, "entry"));
        let content = self.context.const_string(files, false);
        let g = self.module.add_global(content.get_type(), None, ".fg.files");
        g.set_initializer(&content);
        g.set_constant(true);
        g.set_linkage(Linkage::Private);
        let at = g.as_pointer_value();
        if f.ret == crate::types::Ty::I64 && !self.gives_address(f) {
            let n = b.build_ptr_to_int(at, self.context.i64_type(), "at").map_err(failed)?;
            return b.build_return(Some(&n)).map(|_| ()).map_err(failed);
        }
        b.build_return(Some(&at)).map(|_| ()).map_err(failed)
    }

    fn global(&self, n: &str, ty: crate::types::Ty) -> inkwell::values::PointerValue<'ctx> {
        let name = format!(".fg.global.{n}");
        let g = self.module.get_global(&name).unwrap_or_else(|| {
            let t = self.basic_ty(ty);
            let g = self.module.add_global(t, None, &name);
            g.set_linkage(Linkage::Internal);
            g.set_initializer(&t.const_zero());
            g
        });
        g.as_pointer_value()
    }

    /// If `bad`, calls `fogu_panic(code, place)`, where the place is the last parameter; continues in a new block.
    fn guard(&self, fv: FunctionValue<'ctx>, bad: IntValue<'ctx>, code: u64) -> Result<(), String> {
        let ctx = self.context;
        let b = &self.builder;
        let panic = self.module.get_function("fogu_panic").unwrap_or_else(|| {
            let t = ctx.void_type().fn_type(&[ctx.i64_type().into(), ctx.ptr_type(AddressSpace::default()).into()], false);
            let panic = self.module.add_function("fogu_panic", t, None);
            for name in ["cold", "noreturn", "nounwind"] {
                let attr = ctx.create_enum_attribute(Attribute::get_named_enum_kind_id(name), 0);
                panic.add_attribute(AttributeLoc::Function, attr);
            }
            panic
        });
        let place = fv.get_last_param().expect("the place of the check");
        let fail = ctx.append_basic_block(fv, "fail");
        let ok = ctx.append_basic_block(fv, "ok");
        b.build_conditional_branch(bad, fail, ok).map_err(failed)?;
        b.position_at_end(fail);
        b.build_call(panic, &[ctx.i64_type().const_int(code, false).into(), place.into()], "").map_err(failed)?;
        b.build_unreachable().map_err(failed)?;
        b.position_at_end(ok);
        Ok(())
    }

    fn checked(
        &self,
        fv: FunctionValue<'ctx>,
        op: &str,
        x: IntValue<'ctx>,
        y: IntValue<'ctx>,
    ) -> Result<BasicValueEnum<'ctx>, String> {
        let i64t = self.context.i64_type();
        let name = format!("llvm.{op}.with.overflow");
        let decl = Intrinsic::find(&name)
            .and_then(|i| i.get_declaration(&self.module, &[i64t.into()]))
            .ok_or_else(|| format!("missing intrinsic {name}"))?;
        let pair = self
            .builder
            .build_call(decl, &[x.into(), y.into()], "ovf")
            .map_err(failed)?
            .try_as_basic_value()
            .unwrap_basic()
            .into_struct_value();
        let value = self.builder.build_extract_value(pair, 0, "v").map_err(failed)?;
        let flag = self.builder.build_extract_value(pair, 1, "f").map_err(failed)?.into_int_value();
        self.guard(fv, flag, 1)?;
        Ok(value)
    }
}
