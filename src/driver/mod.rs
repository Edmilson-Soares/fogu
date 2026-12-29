//! Orchestration of the complete pipeline.

pub mod app;
pub mod cli;
mod compile;
mod json;
pub mod packages;
pub mod project;
pub mod semver;
pub mod tests;
pub mod native;
pub mod prebuilt;
pub mod resources;
pub(crate) mod target;
mod env;
mod fmt;
mod service;
mod watch;
pub mod toolchain;

use crate::codegen::llvm::{self, LlvmBackend};
use crate::ir;
use inkwell::context::Context;
use inkwell::module::Module;
use inkwell::targets::TargetMachine;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Verifies the Fogu IR; an error here is a defect in the compiler, not in the program.
pub fn check_ir(ir: &ir::Module, stage: &str) -> Result<(), String> {
    ir::verify::verify(ir)
        .map_err(|e| format!("internal compiler error: invalid Fogu IR after {stage}:\n{e}\n"))
}

/// Verifies the promoted IR (after `mem2reg`), with the strict SSA guarantees.
pub fn check_promoted(ir: &ir::Module, stage: &str) -> Result<(), String> {
    ir::verify::verify_promoted(ir)
        .map_err(|e| format!("internal compiler error: invalid promoted Fogu IR after {stage}:\n{e}\n"))
}

/// What ran among Fogu IR's own passes.
#[derive(Debug, Default, Clone)]
pub struct PassReport {
    pub opt_slots: Option<ir::opt::Stats>,
    pub ssa: Option<ir::ssa::SsaStats>,
    pub opt_ssa: Option<ir::opt::Stats>,
    pub sccp: Option<ir::sccp::SccpStats>,
    pub opt_sccp: Option<ir::opt::Stats>,
    pub after_sccp: Option<ir::metrics::Metrics>,
    pub gvn: Option<ir::gvn::GvnStats>,
    pub opt_gvn: Option<ir::opt::Stats>,
    pub after_gvn: Option<ir::metrics::Metrics>,
    pub after_opt: Option<ir::metrics::Metrics>,
    pub after_ssa: Option<ir::metrics::Metrics>,
}

/// Which of our own passes run. The normal configuration is optimiser + SSA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Passes {
    /// Fogu IR optimiser (folding, propagation, DCE, block merging).
    pub opt: bool,
    /// Pruned `mem2reg` + phi cleanup.
    pub ssa: bool,
    /// Global value numbering (requires `ssa`).
    pub gvn: bool,
    /// SCCP (requires `ssa`).
    pub sccp: bool,
}

impl Default for Passes {
    fn default() -> Self {
        Passes { opt: true, ssa: true, gvn: false, sccp: false }
    }
}

impl Passes {
    /// None of our own passes: the IR goes from lowering to LLVM.
    pub const NONE: Passes = Passes { opt: false, ssa: false, gvn: false, sccp: false };
}

/// Fogu IR pipeline: optimiser (slots) -> mem2reg -> optimiser (SSA) -> SCCP -> optimiser
/// (SSA) -> GVN -> optimiser (SSA). The IR is verified after each phase.
pub fn run_fogu_passes(m: &mut ir::Module, fogu_opt: bool, ssa: bool) -> Result<PassReport, String> {
    run_passes(m, &Passes { opt: fogu_opt, ssa, gvn: false, sccp: false })
}

/// Like `run_fogu_passes`, with optional GVN (requires `ssa`).
pub fn run_fogu_passes_gvn(m: &mut ir::Module, fogu_opt: bool, ssa: bool, gvn: bool) -> Result<PassReport, String> {
    run_passes(m, &Passes { opt: fogu_opt, ssa, gvn, sccp: false })
}

pub fn run_passes(m: &mut ir::Module, p: &Passes) -> Result<PassReport, String> {
    if (p.gvn || p.sccp) && !p.ssa {
        return Err("`--gvn` and `--sccp` require SSA (do not combine them with `--no-ssa`/`--no-opt`)".into());
    }
    let mut r = PassReport::default();
    if p.opt {
        r.opt_slots = Some(ir::opt::optimize(m));
        check_ir(m, "fogu-opt")?;
        r.after_opt = Some(ir::metrics::Metrics::of(m));
    }
    if p.ssa {
        r.ssa = Some(ir::ssa::mem2reg(m).map_err(|e| format!("internal compiler error: {e}\n"))?);
        check_promoted(m, "mem2reg")?;
        r.after_ssa = Some(ir::metrics::Metrics::of(m));
        if p.opt {
            r.opt_ssa = Some(ir::opt::optimize(m));
            check_promoted(m, "fogu-opt (ssa)")?;
        }
    }
    if p.sccp {
        r.sccp = Some(ir::sccp::sccp(m));
        check_promoted(m, "sccp")?;
        if p.opt {
            r.opt_sccp = Some(ir::opt::optimize(m));
            check_promoted(m, "fogu-opt (after sccp)")?;
        }
        r.after_sccp = Some(ir::metrics::Metrics::of(m));
    }
    if p.gvn {
        r.gvn = Some(ir::gvn::gvn(m, ir::gvn::Scope::Global));
        check_promoted(m, "gvn")?;
        if p.opt {
            r.opt_gvn = Some(ir::opt::optimize(m));
            check_promoted(m, "fogu-opt (after gvn)")?;
        }
        r.after_gvn = Some(ir::metrics::Metrics::of(m));
    }
    Ok(r)
}

/// Generates, verifies and optimises the LLVM module and hands it to the callback.
pub fn with_llvm<R>(
    ir: &ir::Module,
    opt: u8,
    f: impl FnOnce(&Module<'_>, &TargetMachine) -> Result<R, String>,
) -> Result<R, String> {
    with_llvm_for(ir, opt, None, f)
}

/// For another target than the default one of LLVM (`Toolchain::triple`).
pub fn with_llvm_for<R>(
    ir: &ir::Module,
    opt: u8,
    triple: Option<&str>,
    f: impl FnOnce(&Module<'_>, &TargetMachine) -> Result<R, String>,
) -> Result<R, String> {
    let ctx = Context::create();
    let machine = llvm::target_machine(opt, triple)?;
    let backend = LlvmBackend::new(&ctx, "fogu", &machine);
    backend.lower_module(ir)?;
    llvm::prepare_module(&backend.module, &machine, opt)?;
    f(&backend.module, &machine)
}

pub fn llvm_ir_text(ir: &ir::Module, opt: u8) -> Result<String, String> {
    llvm_ir_text_for(ir, opt, None)
}

fn llvm_ir_text_for(ir: &ir::Module, opt: u8, triple: Option<&str>) -> Result<String, String> {
    with_llvm_for(ir, opt, triple, |m, _| Ok(m.print_to_string().to_string()))
}

/// Compiles and runs `main` through the JIT; returns the return value.
pub fn jit_run(src: &str, opt: u8) -> Result<i32, String> {
    jit_run_with(src, opt, false)
}

/// Like `jit_run`, optionally going through the Fogu IR optimiser first.
pub fn jit_run_with(src: &str, opt: u8, fogu_opt: bool) -> Result<i32, String> {
    jit_run_cfg(src, opt, fogu_opt, false)
}

/// Like `jit_run_with`, with the option of converting the IR to SSA (`mem2reg`) before LLVM.
pub fn jit_run_cfg(src: &str, opt: u8, fogu_opt: bool, ssa: bool) -> Result<i32, String> {
    jit_run_full(src, opt, fogu_opt, ssa, false)
}

/// Complete pipeline, including optional GVN.
pub fn jit_run_full(src: &str, opt: u8, fogu_opt: bool, ssa: bool, gvn: bool) -> Result<i32, String> {
    jit_run_passes(src, opt, &Passes { opt: fogu_opt, ssa, gvn, sccp: false })
}

/// Arbitrary pipeline of our own passes, then JIT.
pub fn jit_run_passes(src: &str, opt: u8, p: &Passes) -> Result<i32, String> {
    let (mut module, _) = crate::frontend::compile(src, "<jit>")?;
    run_passes(&mut module, p)?;
    with_llvm(&module, opt, |m, _| llvm::jit_main(m, opt))
}

/// Compiles to a native executable at `out`.
pub fn build_executable(ir: &ir::Module, opt: u8, out: &Path) -> Result<(), String> {
    build_executable_for(ir, opt, None, None, out)
}

/// For another system or processor (`--target`), with the libraries of the project that has `input`.
fn build_executable_for(ir: &ir::Module, opt: u8, target: Option<&'static target::Target>, input: Option<&Path>, out: &Path) -> Result<(), String> {
    // the icon is checked before anything is compiled, also without a C compiler
    let resources = app::resources(app::project_of(input)?.as_ref(), out)?;
    let compiler = toolchain::find_for(target)?;
    let mut native = input.map_or(Ok(Vec::new()), |i| native::for_program(ir, i, &compiler, target))?;
    let (system, arch) = target.map_or((target::host(), std::env::consts::ARCH), |t| (t.system, t.arch));
    // only for Windows: the other executables do not change
    let resources = app::file(&resources, system, arch, &compiler, out)?;
    native.extend(resources.iter().map(|(file, _)| file.display().to_string()));
    let obj = out.with_extension("o");
    let tls = with_llvm_for(ir, opt, compiler.triple, |m, machine| {
        // `fogu:http` can do more than the program asks of it. A library of `[link]` can call by its name any
        // function that has one that C can write, so with one those stay
        let secure = |m| llvm::declares(m, "fogu_tls_") || llvm::declares(m, "fogu_webrtc_");
        let rest = if secure(m) { Some(llvm::reached(m, machine, !native.is_empty())?) } else { None };
        let m = rest.as_ref().unwrap_or(m);
        llvm::write_object(m, machine, &obj)?;
        Ok(secure(m))
    })?;
    // the runtime is only linked when the program uses it
    let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    if ir.funcs.iter().any(|f| f.external && (f.name.starts_with("fogu_") || f.name.starts_with("__fogu_"))) {
        for (name, content) in prebuilt::files(compiler.prebuilt(), tls)? {
            files.push((out.with_extension(name), content));
        }
    }
    let all = || files.iter().chain(&resources);
    let written = all().try_for_each(|(file, content)| std::fs::write(file, content).map_err(|e| format!("{}: {e}", file.display())));
    let runtime: Vec<_> = files.iter().map(|(file, _)| file.clone()).collect();
    let result = written.and_then(|_| compiler.link_with(&obj, &runtime, &native, out));
    let _ = std::fs::remove_file(&obj);
    for (file, _) in all() {
        let _ = std::fs::remove_file(file);
    }
    result
}

/// `canonicalize`, without the `\\?\` that Windows puts before the drive and few programs accept.
pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    let full = std::fs::canonicalize(path)?;
    let plain = full.to_str().and_then(|p| p.strip_prefix(r"\\?\")).filter(|p| p.as_bytes().get(1) == Some(&b':'));
    Ok(plain.map_or(full.clone(), PathBuf::from))
}

/// The name that an executable has on this system.
pub fn executable_name(path: PathBuf) -> PathBuf {
    executable_name_for(path, None)
}

/// The name on the system of the target.
fn executable_name_for(path: PathBuf, target: Option<&target::Target>) -> PathBuf {
    let system = target.map_or(target::host(), |t| t.system);
    if system == target::System::Windows && path.extension().is_none() { path.with_extension("exe") } else { path }
}

/// Why the system ended a process, if it did not end by itself.
pub fn crash(status: &std::process::ExitStatus) -> Option<String> {
    match status.code() {
        None => Some(status.to_string()),
        // an exception that nothing handled, such as 0xC0000005
        Some(c) if cfg!(windows) && c as u32 >= 0xC000_0000 => Some(format!("exception {:#X}", c as u32)),
        Some(_) => None,
    }
}
