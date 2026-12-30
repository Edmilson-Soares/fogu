//! `link` in `fogu.json`: libraries of other languages, for the functions declared with `extern fn`.
//!
//! What is compiled stays in `build/.native/<target>/<package>/<name>/` of the project that is being
//! built, also for its packages: the store of packages never changes. For a package of the store, `<package>`
//! is its name, `@` and a key made of its checksum in `fogu.lock`, and the compilers read a verified copy of its
//! files that is in that folder (`.package`), not the store.

use super::packages;
use super::project::{self, Project, MANIFEST};
use super::target::{System, Target};
use super::toolchain::Toolchain;
use crate::ir;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// The functions that the program declares with `extern fn`, also those of the C library. The IR calls
/// them `__fogu_ffi.<name>.<types>`, and the same one may be there with several types.
fn functions(ir: &ir::Module) -> Vec<&str> {
    let names = ir.funcs.iter().filter_map(|f| f.name.strip_prefix("__fogu_ffi.").or_else(|| f.name.strip_prefix("__fogu_ffi_apart."))?.split('.').next());
    let names: std::collections::BTreeSet<_> = names.filter(|n| !n.starts_with("fogu_")).collect();
    names.into_iter().collect()
}

/// The functions of the program that C can call: the name, and the types of the result and of the parameters.
fn for_c(ir: &ir::Module) -> Vec<(&str, &str, Vec<&str>)> {
    let all = ir.funcs.iter().filter_map(|f| {
        let mut parts = f.name.strip_prefix("__fogu_for_c.")?.split('.');
        Some((parts.next()?, parts.next()?, parts.next()?.split(',').filter(|c| !c.is_empty()).collect()))
    });
    all.collect()
}

/// The arguments that link what a program uses. One without `extern fn` needs nothing.
pub fn for_program(ir: &ir::Module, input: &Path, compiler: &Toolchain, target: Option<&Target>) -> Result<Vec<String>, String> {
    if functions(ir).is_empty() && for_c(ir).is_empty() { Ok(Vec::new()) } else { libraries(input, compiler, target, false) }
}

/// Builds the libraries of the project that has the file `input`, and returns the arguments that link them.
/// With `ready` they were already built: `fogu test` does it once for all its tests.
pub fn libraries(input: &Path, compiler: &Toolchain, target: Option<&Target>, ready: bool) -> Result<Vec<String>, String> {
    let input = super::canonicalize(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let Some(project) = project::find(input.parent().unwrap_or(&input))? else { return Ok(Vec::new()) };
    let name = target.map(|t| t.name).or(compiler.triple).unwrap_or("host");
    // no project has this name: its executable is also in `build`
    let folder = project.root.join("build/.native").join(name);
    let mut args = Vec::new();
    let build = |owner: &Project, stored: bool, args: &mut Vec<String>| {
        for (name, source) in &owner.link {
            let b = Builder { compiler, target, ready, stored, root: &owner.root, out: folder.join(&owner.name).join(name) };
            let more = b.library(name, source).map_err(|e| format!("{}: \"link\": {name}: {e}", owner.root.join(MANIFEST).display()))?;
            args.extend(more);
        }
        Ok::<(), String>(())
    };
    let mut own = Project { root: project.root.clone(), name: project.name.clone(), entry: project.entry.clone(), ..Project::default() };
    let mut allowed = Vec::new();
    for (name, source) in &project.link {
        if source == "package" { allowed.push(name) } else { _ = own.link.insert(name.clone(), source.clone()) }
    }
    build(&own, false, &mut args)?;
    let packages = packages::installed(&project)?;
    if let Some(name) = allowed.iter().find(|n| !packages.iter().any(|p| p.name == ***n)) {
        return Err(format!("{}: \"link\": {name}: there is no package with this name", project.root.join(MANIFEST).display()));
    }
    for installed in packages {
        // of the files that were verified: a package of the lock may have native code also if nothing imports it
        let Some(mut package) = installed.manifest()?.filter(|p| !p.link.is_empty()) else { continue };
        if installed.downloaded && !allowed.contains(&&installed.name) {
            return Err(format!(
                "the package '{}' has native code, and to build it can run commands of its author\n  if you trust it, add to {MANIFEST}:\n\n    \"link\": {{ \"{}\": \"package\" }}\n",
                installed.name, installed.name
            ));
        }
        let mut name = installed.name.clone();
        if installed.stored {
            // its code is compiled even if no file imports the package: from a verified copy of its own, and
            // what is built of it is kept by its checksum, so that an object of other files is never linked
            name = format!("{name}@{}", installed.key(&compiler.command_line()));
            let home = folder.join(&name);
            forget_others(&home);
            let root = installed.private_copy(&home)?;
            // the copy is in `build/` of the project, which is trusted as the project is, and was just summed:
            // its `fogu.json` has the paths of the copy, and is the same text as the verified one
            package = project::read(&root)?.ok_or_else(|| format!("{}: there is no {MANIFEST}", root.display()))?;
        }
        // the authorisations of a package are for nobody
        package.link.retain(|_, source| source != "package");
        package.name = name;
        build(&package, installed.stored, &mut args)?;
    }
    Ok(args)
}

/// `home` is `<package>@<key>`: what was built of the same package with another checksum, or by another
/// compiler, is of no use any more. Nor is `<package>`, where it was built before the checksum was in the name,
/// nor what another `fogu` was making an hour ago and left (`<package>@<key>.<process>.new`).
fn forget_others(home: &Path) {
    let (Some(parent), Some(own)) = (home.parent(), home.file_name().and_then(|n| n.to_str())) else { return };
    let Some((package, _)) = own.rsplit_once('@') else { return };
    let key = |text: &str| text.len() == 16 && text.bytes().all(|b| b.is_ascii_hexdigit());
    for e in std::fs::read_dir(parent).into_iter().flatten().flatten() {
        let other = e.file_name().to_string_lossy().into_owned();
        let left = || e.metadata().and_then(|m| m.modified()).is_ok_and(|then| then.elapsed().is_ok_and(|age| age.as_secs() > 3600));
        let useless = match other.rsplit_once('@') {
            None => other == package,
            Some((name, rest)) if name == package => match rest.split('.').collect::<Vec<_>>().as_slice() {
                [other_key] => key(other_key) && other != own,
                [other_key, process, "new" | "old"] => key(other_key) && process.bytes().all(|b| b.is_ascii_digit()) && left(),
                _ => false,
            },
            Some(_) => false,
        };
        if useless && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

struct Builder<'a> {
    compiler: &'a Toolchain,
    target: Option<&'a Target>,
    ready: bool,
    /// The folder is a copy, in the store of packages.
    stored: bool,
    /// The folder with the `fogu.json`.
    root: &'a Path,
    out: PathBuf,
}

impl Builder<'_> {
    fn library(&self, name: &str, source: &str) -> Result<Vec<String>, String> {
        let wasm = self.target.is_some_and(|t| t.is_wasm());
        if source == "system" && wasm {
            return Err("WebAssembly has no libraries of the system, besides that of C: give the files of this one in \"link\"".into());
        }
        if source == "system" {
            return Ok(self.system(name));
        }
        if !source.starts_with("./") && !source.starts_with("../") {
            return Err(format!("unknown source '{source}': use \"./folder\", \"./file.c\", \"./library.a\", \"system\" or \"package\""));
        }
        if self.stored && Path::new(source).components().any(|c| c == Component::ParentDir) {
            return Err("a package cannot use files outside it".into());
        }
        let path = self.root.join(source);
        let path = super::canonicalize(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        std::fs::create_dir_all(&self.out).map_err(|e| format!("{}: {e}", self.out.display()))?;
        if wasm && (path.join("Cargo.toml").is_file() || path.join("go.mod").is_file() || extension(&path) == "zig") {
            return Err("with --target wasm32-wasi, \"link\" takes C, or a library that is already compiled for wasm32-wasi (.a, .o)".into());
        }
        if path.join("Cargo.toml").is_file() {
            return self.rust(name, &path);
        }
        if path.join("go.mod").is_file() {
            return self.go(name, &path);
        }
        if path.is_dir() {
            let files = std::fs::read_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut files: Vec<_> = files.flatten().map(|e| e.path()).filter(|p| extension(p) == "c").collect();
            files.sort();
            if files.is_empty() {
                return Err(format!("{} has no Cargo.toml, go.mod or .c files", path.display()));
            }
            return self.c(&path, &files);
        }
        match extension(&path) {
            "c" => self.c(path.parent().unwrap_or(&path), std::slice::from_ref(&path)),
            "zig" => self.zig(name, &path),
            "a" | "lib" | "o" | "obj" => Ok(vec![path.display().to_string()]),
            _ => Err(format!("{}: expected a .c or .zig file, a static library (.a, .lib) or a folder", path.display())),
        }
    }

    /// A library of this machine; `pkg-config`, if it knows it, says where it is.
    fn system(&self, name: &str) -> Vec<String> {
        if self.target.is_none_or(|t| t.is_host()) {
            if let Ok(o) = Command::new("pkg-config").args(["--libs", name]).output() {
                if o.status.success() {
                    return String::from_utf8_lossy(&o.stdout).split_whitespace().map(String::from).collect();
                }
            }
        }
        vec![format!("-l{name}")]
    }

    fn c(&self, folder: &Path, files: &[PathBuf]) -> Result<Vec<String>, String> {
        let newest = if self.ready { None } else { newest(folder) };
        let mut objects = Vec::new();
        for file in files {
            let object = self.out.join(file.file_stem().unwrap_or_default()).with_extension("o");
            let built = std::fs::metadata(&object).and_then(|m| m.modified()).ok();
            if !self.ready && (built.is_none() || newest >= built) {
                // another `fogu` may be doing the same
                let new = object.with_extension(format!("{}.o", std::process::id()));
                self.compiler.compile(file, folder, &new)?;
                std::fs::rename(&new, &object).map_err(|e| format!("{}: {e}", object.display()))?;
            }
            objects.push(object.display().to_string());
        }
        Ok(objects)
    }

    /// Zig compiles for every system by itself.
    fn zig(&self, name: &str, file: &Path) -> Result<Vec<String>, String> {
        let library = self.out.join(format!("{name}.a"));
        let system = self.target.filter(|t| !t.is_host()).map_or(super::target::host(), |t| t.system);
        let mut args = vec![library.display().to_string()];
        // on Windows its standard library (the panics of ReleaseSafe) calls ntdll directly, which only the linker
        // of zig adds by itself: not gcc, and not the DLL of `fogu run`, which has no library of Rust after it
        if system == System::Windows {
            args.extend(["-lntdll", "-lkernel32"].map(String::from));
        }
        if self.ready {
            return Ok(args);
        }
        let mut command = Command::new("zig");
        command.arg("build-lib").arg(file).args(["-O", "ReleaseSafe", "-fPIC", "-lc", "-fno-emit-h", "--name", name]);
        // with the functions of its own runtime, which no C compiler has
        command.arg("-fcompiler-rt").arg(format!("-femit-bin={}", library.display())).current_dir(&self.out);
        if let Some(t) = self.target.filter(|t| !t.is_host()) {
            command.args(["-target", t.zig]);
            if !t.cpu.is_empty() {
                command.arg(format!("-mcpu={}", t.cpu));
            }
        } else if let Some(triple) = self.compiler.triple {
            command.args(["-target", if triple.ends_with("msvc") { "x86_64-windows-msvc" } else { "x86_64-windows-gnu" }]);
        }
        run(command, "zig", "https://ziglang.org/download")?;
        Ok(args)
    }

    /// Go needs a C compiler too (cgo): the one that links the program.
    fn go(&self, name: &str, folder: &Path) -> Result<Vec<String>, String> {
        let library = self.out.join(format!("{name}.a"));
        let target = self.target.filter(|t| !t.is_host());
        let system = target.map_or(super::target::host(), |t| t.system);
        if self.compiler.triple.is_some_and(|t| t.ends_with("msvc")) {
            return Err("Go needs MinGW-w64 on Windows: choose it with FOGU_CC=gcc".into());
        }
        if let Some(t) = target.filter(|t| t.is_static) {
            if t.arch == "arm" {
                return Err("a Go library does not run in a static program, the only kind for 32-bit ARM".into());
            }
            let gnu = t.name.replace("musl", "gnu");
            return Err(format!("a Go library does not run in a static program: use --target {gnu}"));
        }
        if !self.ready {
            let mut command = Command::new("go");
            command.args(["build", "-buildmode=c-archive", "-o"]).arg(&library).arg(".").current_dir(folder);
            command.env("CGO_ENABLED", "1").env("CC", self.compiler.command_line());
            if let Some(t) = target {
                let os = match t.system { System::Linux => "linux", System::MacOs => "darwin", System::Windows => "windows", System::Wasi => "wasip1" };
                command.env("GOOS", os).env("GOARCH", if t.arch == "aarch64" { "arm64" } else { "amd64" });
            }
            run(command, "go", "https://go.dev/dl")?;
            if system == System::Windows && target.is_some() {
                self.compiler.index_archive(&library)?;
            }
        }
        let mut args = vec![library.display().to_string()];
        match system {
            System::MacOs => args.extend(["-framework", "CoreFoundation", "-framework", "Security", "-lresolv"].map(String::from)),
            System::Linux => args.extend(["-lpthread", "-lresolv"].map(String::from)),
            System::Windows | System::Wasi => {}
        }
        Ok(args)
    }

    /// Cargo says where the library is and what it needs from the system; the tests read it from a file.
    fn rust(&self, name: &str, folder: &Path) -> Result<Vec<String>, String> {
        let arguments = self.out.join("arguments");
        if self.ready {
            let text = std::fs::read_to_string(&arguments).map_err(|e| format!("{}: {e}", arguments.display()))?;
            return Ok(text.lines().map(String::from).collect());
        }
        let triple = match self.target.filter(|t| !t.is_host()) {
            Some(t) => Some(t.name),
            None => self.compiler.triple, // only on Windows, which has two C libraries
        };
        let mut command = Command::new("cargo");
        command.args(["rustc", "--release", "--lib", "--crate-type", "staticlib", "--message-format=json-render-diagnostics"]);
        command.arg("--target-dir").arg(self.out.join("cargo")).current_dir(folder);
        if self.stored {
            command.arg("--locked"); // its folder does not change
        }
        if let Some(triple) = triple {
            command.args(["--target", triple]);
            if triple.ends_with("msvc") {
                command.env("RUSTFLAGS", "-C target-feature=+crt-static"); // as the rest of the program
            }
        }
        command.args(["--", "--print", "native-static-libs"]);
        let o = command.output().map_err(|e| format!("cannot run `cargo`, which compiles Rust: {e}\n  install it from https://rustup.rs"))?;
        let messages = String::from_utf8_lossy(&o.stderr);
        if !o.status.success() {
            let note = match triple {
                Some(t) if messages.contains("target may not be installed") => format!("\n  run: rustup target add {t}"),
                _ => String::new(),
            };
            return Err(format!("cargo failed for '{name}':\n{messages}{note}"));
        }
        let report = String::from_utf8_lossy(&o.stdout);
        let library = static_library(&report).ok_or("cargo did not say where the library is")?;
        let mut args = vec![library];
        // such as `-lSystem`, `kernel32.lib` or `/defaultlib:libcmt`
        for needed in messages.lines().filter_map(|l| l.split_once("native-static-libs:")).flat_map(|(_, l)| l.split_whitespace()) {
            args.push(match needed.strip_suffix(".lib") {
                Some(name) => format!("-l{name}"), // clang takes the other one for a file of this folder
                None if needed.starts_with('/') => format!("-Wl,{needed}"),
                None => needed.to_string(),
            });
        }
        std::fs::write(&arguments, args.join("\n")).map_err(|e| format!("{}: {e}", arguments.display()))?;
        Ok(args)
    }
}

fn run(mut command: Command, program: &str, from: &str) -> Result<(), String> {
    let o = command.output().map_err(|e| format!("cannot run `{program}`: {e}\n  install it from {from}"))?;
    if o.status.success() {
        return Ok(());
    }
    Err(format!("{program} failed:\n{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

fn extension(path: &Path) -> &str {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default()
}

/// The static library of the last artifact in the messages of Cargo, one JSON object per line.
fn static_library(report: &str) -> Option<String> {
    let artifact = report.lines().rfind(|l| l.contains("\"reason\":\"compiler-artifact\""))?;
    let files = artifact.split_once("\"filenames\":[")?.1.split_once(']')?.0;
    let file = files.split('"').find(|f| f.ends_with(".a") || f.ends_with(".lib"))?;
    Some(file.replace("\\\\", "\\"))
}

/// When the last change was made in a folder of C: the headers count too.
fn newest(folder: &Path) -> Option<SystemTime> {
    let entries = std::fs::read_dir(folder).ok()?.flatten();
    entries.filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        match e.file_type().ok()? {
            t if t.is_dir() && !name.starts_with('.') && name != "build" => newest(&e.path()),
            t if t.is_dir() => None,
            _ => e.metadata().ok()?.modified().ok(),
        }
    }).max()
}

/// The libraries in this process, for the JIT.
pub struct Loaded {
    /// Name and address of each function.
    pub functions: Vec<(String, usize)>,
    /// Name of each function of the program that the libraries can call, and where they look for its address.
    pub wanted: Vec<(String, usize)>,
    /// Writes what the C library of the functions still keeps.
    pub flush: usize,
    #[cfg(windows)]
    file: PathBuf,
}

/// Links everything that `ir` declares into a shared library and loads it. `None` if there is nothing to load.
pub fn load(ir: &ir::Module, input: &Path, ready: bool) -> Result<Option<Loaded>, String> {
    let names = functions(ir);
    let given = for_c(ir);
    if names.is_empty() && given.is_empty() || !has_libraries(input) {
        return Ok(None);
    }
    let compiler = super::toolchain::find()?;
    let args = libraries(input, &compiler, None, ready)?;
    let dir = std::env::temp_dir().join(format!("fogu-native-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let (source, library) = (dir.join("table.c"), dir.join("native.dll"));
    let result = std::fs::write(&source, table(&names, &given))
        .map_err(|e| format!("{}: {e}", source.display()))
        .and_then(|_| compiler.link_shared(&source, &args, &library))
        .and_then(|_| open(&library, &names, &given.iter().map(|f| f.0).collect::<Vec<_>>()));
    // Windows does not remove a library in use
    let _ = if cfg!(windows) { std::fs::remove_file(&source) } else { std::fs::remove_dir_all(&dir) };
    result.map(Some)
}

/// Builds the libraries for the tests of a file.
pub fn prepare(input: &Path) -> Result<(), String> {
    if has_libraries(input) {
        libraries(input, &super::toolchain::find()?, None, false)?;
    }
    Ok(())
}

/// Without `link`, here or in a package, a program only uses the C library and nothing is compiled.
fn has_libraries(input: &Path) -> bool {
    let Ok(input) = super::canonicalize(input) else { return false };
    let Ok(Some(project)) = project::find(input.parent().unwrap_or(&input)) else { return false };
    let packages = packages::installed(&project).unwrap_or_default();
    // a package that is not what the lock says is refused where the libraries are built, with its reason
    !project.link.is_empty() || packages.iter().any(|p| p.manifest().map_or(true, |p| p.is_some_and(|p| !p.link.is_empty())))
}

/// The C names in strings, because a header may already declare them with another type. The functions of the program
/// are not made yet: here each one is a function that calls the address that is put in its place afterwards.
fn table(names: &[&str], given: &[(&str, &str, Vec<&str>)]) -> String {
    let mut text = String::from(
        "#include <stdint.h>\n#include <stdio.h>\n\
         #if defined(_WIN32)\n#define EXPORT __declspec(dllexport)\n#else\n#define EXPORT __attribute__((visibility(\"default\")))\n#endif\n\
         #define TEXT_(x) #x\n#define TEXT(x) TEXT_(x)\n#define NAMED(x) __asm__(TEXT(__USER_LABEL_PREFIX__) x)\n",
    );
    for (i, name) in names.iter().enumerate() {
        text += &format!("extern void f{i}(void) NAMED(\"{name}\");\n");
    }
    let all: Vec<_> = (0..names.len()).map(|i| format!("f{i}")).collect();
    // C has no empty lists
    text += &format!("EXPORT void (*fogu_native_functions[])(void) = {{ {} }};\n", if all.is_empty() { "0".into() } else { all.join(", ") });
    for (i, (name, ret, params)) in given.iter().enumerate() {
        let types: Vec<_> = params.iter().map(|c| c_type(c)).collect();
        let types = if types.is_empty() { "void".into() } else { types.join(", ") };
        let named: Vec<_> = params.iter().enumerate().map(|(k, c)| format!("{} a{k}", c_type(c))).collect();
        let named = if named.is_empty() { "void".into() } else { named.join(", ") };
        let values: Vec<_> = (0..params.len()).map(|k| format!("a{k}")).collect();
        let (r, back) = (c_type(ret), if *ret == "v" { "" } else { "return " });
        text += &format!("static {r} (*p{i})({types});\nextern {r} g{i}({types}) NAMED(\"{name}\");\n{r} g{i}({named}) {{ {back}p{i}({}); }}\n", values.join(", "));
    }
    let places: Vec<_> = (0..given.len()).map(|i| format!("&p{i}")).collect();
    text += &format!("EXPORT void *fogu_native_wanted[] = {{ {} }};\n", if places.is_empty() { "0".into() } else { places.join(", ") });
    text + "EXPORT void fogu_native_flush(void) { fflush(NULL); }\n"
}

/// The codes of `code` in `src/frontend/lower.rs`, as C writes them.
fn c_type(code: &str) -> &'static str {
    match code {
        "v" => "void",
        "b" => "_Bool",
        "i8" => "int8_t",
        "u8" => "uint8_t",
        "i16" => "int16_t",
        "u16" => "uint16_t",
        "i32" => "int32_t",
        "u32" => "uint32_t",
        "u64" => "uint64_t",
        "usize" => "size_t",
        "isize" => "intptr_t",
        "f32" => "float",
        "f64" => "double",
        "p" => "void *",
        _ => "int64_t",
    }
}

#[cfg(unix)]
fn open(library: &Path, names: &[&str], given: &[&str]) -> Result<Loaded, String> {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::os::unix::ffi::OsStrExt;
    extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlerror() -> *const c_char;
    }
    const NOW: c_int = 2;
    let path = CString::new(library.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    unsafe {
        let library = dlopen(path.as_ptr(), NOW);
        if library.is_null() {
            return Err(format!("cannot load the libraries of \"link\": {}", CStr::from_ptr(dlerror()).to_string_lossy()));
        }
        let wanted = dlsym(library, c"fogu_native_wanted".as_ptr());
        let (table, flush) = (dlsym(library, c"fogu_native_functions".as_ptr()), dlsym(library, c"fogu_native_flush".as_ptr()));
        Ok(Loaded { functions: addresses(table as *const usize, names), wanted: addresses(wanted as *const usize, given), flush: flush as usize })
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(path: *const u16) -> *mut std::ffi::c_void;
    fn GetProcAddress(library: *mut std::ffi::c_void, name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
}

#[cfg(windows)]
fn open(library: &Path, names: &[&str], given: &[&str]) -> Result<Loaded, String> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = library.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let module = LoadLibraryW(path.as_ptr());
        if module.is_null() {
            return Err(format!("cannot load the libraries of \"link\": {}", std::io::Error::last_os_error()));
        }
        let wanted = GetProcAddress(module, c"fogu_native_wanted".as_ptr());
        let (table, flush) = (GetProcAddress(module, c"fogu_native_functions".as_ptr()), GetProcAddress(module, c"fogu_native_flush".as_ptr()));
        Ok(Loaded { functions: addresses(table as *const usize, names), wanted: addresses(wanted as *const usize, given), flush: flush as usize, file: library.to_path_buf() })
    }
}

/// Safety: `table` has one address for each name.
unsafe fn addresses(table: *const usize, names: &[&str]) -> Vec<(String, usize)> {
    names.iter().enumerate().map(|(i, name)| (name.to_string(), unsafe { *table.add(i) })).collect()
}

#[cfg(windows)]
impl Drop for Loaded {
    /// The library stays in use until the process ends: the system removes it when it starts again.
    fn drop(&mut self) {
        extern "system" {
            fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        }
        use std::os::windows::ffi::OsStrExt;
        let path: Vec<u16> = self.file.as_os_str().encode_wide().chain([0]).collect();
        const WHEN_THE_SYSTEM_STARTS: u32 = 4;
        unsafe { MoveFileExW(path.as_ptr(), std::ptr::null(), WHEN_THE_SYSTEM_STARTS) };
    }
}

/// How a shared library is asked for.
pub fn shared_arguments(system: System) -> &'static [&'static str] {
    match system {
        System::MacOs => &["-dynamiclib"],
        System::Linux => &["-shared", "-fPIC", "-Wl,-z,defs"],
        System::Windows | System::Wasi => &["-shared"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_library_of_cargo() {
        let line = |files: &str| format!("{{\"reason\":\"compiler-artifact\",\"filenames\":[{files}],\"fresh\":true}}\n");
        let report = line("\"/t/libdep.rlib\"") + &line("\"/t/libengine.a\"") + "{\"reason\":\"build-finished\",\"success\":true}\n";
        assert_eq!(static_library(&report).as_deref(), Some("/t/libengine.a"));
        assert_eq!(static_library(&line(r#""C:\\t\\engine.lib""#)).as_deref(), Some(r"C:\t\engine.lib"));
        assert_eq!(static_library(&line("\"/t/libdep.rlib\"")), None);
    }
}
