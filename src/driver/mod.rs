//! Orchestration of the complete pipeline.

pub mod app;
pub mod cli;
mod compile;
pub mod embedded;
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
mod interop;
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

/// Changes a file of the user: whole, or not at all. The new text goes to a file beside it, which then takes its
/// name; if something fails, as with a full disk, the file stays as it was.
pub(crate) fn replace_file(file: &Path, text: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // what a link points to is what changes
    let target = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let new = target.with_file_name(format!(".{name}.{}.fogu-tmp", std::process::id()));
    // a file that cannot be changed says so, and not only its folder
    if target.exists() {
        std::fs::OpenOptions::new().write(true).open(&target)?;
    }
    let beside = std::fs::OpenOptions::new().write(true).create_new(true).open(&new);
    if beside.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) && target.exists() {
        // a folder where nothing can be created: the file itself is all there is
        return std::fs::write(&target, text);
    }
    let mut out = beside?;
    let written = (|| {
        out.write_all(text)?;
        out.sync_all()?;
        if let Ok(old) = std::fs::metadata(&target) {
            std::fs::set_permissions(&new, old.permissions())?;
        }
        std::fs::rename(&new, &target)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    written
}

/// Are they one file, also by a link or by a name that only differs in case?
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    if let (Ok(a), Ok(b)) = (std::fs::metadata(a), std::fs::metadata(b)) {
        use std::os::unix::fs::MetadataExt;
        return (a.dev(), a.ino()) == (b.dev(), b.ino());
    }
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// A new folder that only this build uses, for what goes to the linker. It ends with all that it has.
struct Work(PathBuf);
impl Work {
    fn new() -> Result<Work, String> {
        for n in 0..1000 {
            let folder = std::env::temp_dir().join(format!("fogu-build-{}-{n}", std::process::id()));
            let mut new = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut new, 0o700);
            match new.create(&folder) {
                Ok(()) => return Ok(Work(folder)),
                // of another build of this process, or one that was left behind
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("{}: {e}", folder.display())),
            }
        }
        Err("could not make a temporary folder".into())
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Verifies the Fogu IR; an error here is a defect in the compiler, not in the program.
pub fn check_ir(ir: &ir::Module, stage: &str) -> Result<(), String> {
    ir::verify::verify(ir)
        .map_err(|e| format!("internal compiler error: invalid Fogu IR after {stage}:\n{e}\n"))
}

/// Verifies the promoted IR (after `mem2reg`), with the strict SSA guarantees.
pub fn check_promoted(ir: &ir::Module, stage: &str) -> Result<(), String> {
    ir::verify::verify_promoted(ir)
        .map_err(|e| format!("internal compiler error: invalid promoted Fogu IR after {stage}:\n{e}\n"))?;
    if cfg!(debug_assertions) { check_owned(ir, stage) } else { Ok(()) }
}

/// Verifies what the promoted IR does with the values that have an owner. A release build only does it in the tests.
pub fn check_owned(ir: &ir::Module, stage: &str) -> Result<(), String> {
    let errs: Vec<String> = ir::owned::verify_owned(ir).iter().map(|e| e.to_string()).collect();
    if errs.is_empty() {
        return Ok(());
    }
    Err(format!("internal compiler error: a value without one owner after {stage}:\n{}\n", errs.join("\n")))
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

/// With `-O2`: the checks of a loop that can be made before it (`src/ir/once.rs`). Needs SSA.
pub fn check_once(m: &mut ir::Module, p: &Passes, opt: u8) -> Result<(), String> {
    if opt < 2 || !p.opt || !p.ssa || ir::once::check_once(m) == 0 {
        return Ok(());
    }
    // takes away the loops that are not used any more, and the phi that have one value left
    ir::opt::optimize(m);
    check_promoted(m, "fogu-opt (after once)")
}

/// Generates, verifies and optimises the LLVM module, to run here, and hands it to the callback.
pub fn with_llvm<R>(
    ir: &ir::Module,
    opt: u8,
    f: impl FnOnce(&Module<'_>, &TargetMachine) -> Result<R, String>,
) -> Result<R, String> {
    with_machine(ir, opt, None, true, f)
}

/// For another target than the default one of LLVM (`Toolchain::triple`).
pub fn with_llvm_for<R>(
    ir: &ir::Module,
    opt: u8,
    triple: Option<&str>,
    f: impl FnOnce(&Module<'_>, &TargetMachine) -> Result<R, String>,
) -> Result<R, String> {
    with_machine(ir, opt, triple, false, f)
}

fn with_machine<R>(
    ir: &ir::Module,
    opt: u8,
    triple: Option<&str>,
    here: bool,
    f: impl FnOnce(&Module<'_>, &TargetMachine) -> Result<R, String>,
) -> Result<R, String> {
    let ctx = Context::create();
    let machine = llvm::target_machine(opt, triple)?;
    let backend = LlvmBackend::new(&ctx, "fogu", &machine, opt);
    backend.lower_module(ir)?;
    if here && opt > 1 {
        llvm::for_this_processor(&backend.module);
    }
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
    check_once(&mut module, p, opt)?;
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
    let work = Work::new()?;
    // the names say nothing of the program: the same source always gives the same executable
    let part = work.0.join("program");
    let resources = app::file(&resources, system, arch, &compiler, &part)?;
    native.extend(resources.iter().map(|(file, _)| file.display().to_string()));
    let obj = part.with_extension("o");
    let wasm = target.is_some_and(|t| t.is_wasm());
    let tls = with_llvm_for(ir, opt, compiler.triple, |m, machine| {
        if wasm {
            // without optimisation there are functions that nothing calls, which may need what is not there
            llvm::write_object(&llvm::for_wasm(m, machine)?, machine, &obj)?;
            return Ok(false);
        }
        // `fogu:http` can do more than the program asks of it. A library of `[link]` can call by its name any
        // function that has one that C can write, so with one those stay
        let secure = |m| llvm::declares(m, "fogu_tls_") || llvm::declares(m, "fogu_webrtc_");
        let rest = if secure(m) { Some(llvm::reached(m, machine, !native.is_empty())?) } else { None };
        let m = rest.as_ref().unwrap_or(m);
        llvm::write_object(m, machine, &obj)?;
        Ok(secure(m))
    })?;
    // the runtime is only linked when the program uses it; for WebAssembly the C library comes with it
    let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    if wasm || ir.funcs.iter().any(|f| f.external && (f.name.starts_with("fogu_") || f.name.starts_with("__fogu_"))) {
        for (name, content) in prebuilt::files(compiler.prebuilt(), tls)? {
            files.push((part.with_extension(name), content));
        }
    }
    let all = || files.iter().chain(&resources);
    let written = all().try_for_each(|(file, content)| std::fs::write(file, content).map_err(|e| format!("{}: {e}", file.display())));
    let runtime: Vec<_> = files.iter().map(|(file, _)| file.clone()).collect();
    written.and_then(|_| compiler.link_with(&obj, &runtime, &native, out))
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
    let extension = target.map_or(target::host(), |t| t.system).extension();
    if !extension.is_empty() && path.extension().is_none() { path.with_extension(extension) } else { path }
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
