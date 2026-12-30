//! The C compiler of the machine, which links the executables.

use super::target::{self, System, Target};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Toolchain {
    command: String,
    /// What comes before the other arguments, such as `cc -target x86_64-linux-gnu`.
    arguments: Vec<String>,
    system: System,
    is_static: bool,
    /// What to compile for, when the C compiler decides it: on Windows there are two C libraries.
    pub triple: Option<&'static str>,
    target: Option<&'static Target>,
}

fn chosen() -> Option<String> {
    std::env::var("FOGU_CC").ok().filter(|c| !c.is_empty())
}

/// For a target: `FOGU_CC`, the C compiler of Apple between two Macs, the cross compiler of GCC, or `zig`.
pub(super) fn find_for(target: Option<&'static Target>) -> Result<Toolchain, String> {
    let Some(target) = target.filter(|t| !t.is_host()) else { return find() };
    let toolchain = |command: &str, arguments: &[&str]| Toolchain {
        command: command.to_string(),
        arguments: arguments.iter().map(|a| a.to_string()).collect(),
        system: target.system,
        is_static: target.is_static,
        triple: Some(target.triple),
        target: Some(target),
    };
    if target.system == System::MacOs && target::host() == System::MacOs {
        let arch = if target.arch == "aarch64" { "arm64" } else { target.arch };
        return Ok(toolchain(chosen().as_deref().unwrap_or("cc"), &["-arch", arch]));
    }
    if let Some(command) = chosen() {
        let o = Command::new(&command).arg("-dumpmachine").output().map_err(|e| format!("could not run `{command}` (FOGU_CC): {e}"))?;
        let machine = String::from_utf8_lossy(&o.stdout);
        if !target.matches(machine.trim()) {
            return Err(format!("`{command}` (FOGU_CC) compiles for `{}`, not for `{}`", machine.trim(), target.name));
        }
        return Ok(toolchain(&command, &[]));
    }
    let exists = |command: &str, argument: &str| Command::new(command).arg(argument).output().is_ok_and(|o| o.status.success());
    if let Some(gcc) = target.gcc.filter(|gcc| exists(gcc, "-dumpmachine")) {
        return Ok(toolchain(gcc, &[]));
    }
    if exists("zig", "version") {
        // without optimisation, zig adds checks that need its own library
        let mut zig = toolchain("zig", &["cc", "-target", target.zig, "-fno-sanitize=undefined"]);
        if !target.cpu.is_empty() {
            zig.arguments.push(format!("-mcpu={}", target.cpu));
        }
        return Ok(zig);
    }
    let or = target.gcc.map_or(String::new(), |gcc| format!(", or `{gcc}`"));
    Err(format!("no C compiler for `{}`: install zig (https://ziglang.org/download){or}", target.name))
}

/// The libraries of Windows that the runtime takes functions from. They are all said, for every linker: `gcc` adds
/// some of them on its own (such as advapi32), and `clang` for MSVC does not. scripts/std.sh reads this line, and
/// fails if the runtime needs one that is not here.
const WINDOWS_LIBRARIES: &[&str] = &["-lkernel32", "-lntdll", "-luserenv", "-lws2_32", "-ldbghelp", "-lbcrypt", "-ladvapi32"];

/// For this machine: `FOGU_CC`, or the first one that exists.
pub fn find() -> Result<Toolchain, String> {
    let chosen = chosen();
    let toolchain = |command: &str, triple| Toolchain { command: command.to_string(), arguments: Vec::new(), system: target::host(), is_static: false, triple, target: None };
    let names = match &chosen {
        Some(c) => vec![c.as_str()],
        None if cfg!(windows) => vec!["gcc", "clang", "cc"],
        None => vec!["cc", "clang", "gcc"],
    };
    let mut last = String::new();
    for name in names {
        match Command::new(name).arg("-dumpmachine").output() {
            Ok(o) if !cfg!(windows) => {
                let _ = o;
                return Ok(toolchain(name, None));
            }
            Ok(o) => match windows_triple(String::from_utf8_lossy(&o.stdout).trim()) {
                Some(triple) => return Ok(toolchain(name, Some(triple))),
                None => last = format!("`{name}` does not compile for 64-bit Windows"),
            },
            Err(e) => last = format!("could not run `{name}`: {e}"),
        }
    }
    let note = if cfg!(windows) {
        "\ninstall one, such as MinGW-w64: winget install BrechtSanders.WinLibs.POSIX.UCRT"
    } else {
        ""
    };
    Err(format!("no C compiler available ({last}){note}"))
}

/// The target for LLVM, from what the C compiler says of itself.
fn windows_triple(machine: &str) -> Option<&'static str> {
    if !machine.starts_with("x86_64") {
        None
    } else if machine.contains("mingw") || machine.contains("windows-gnu") {
        Some("x86_64-pc-windows-gnu")
    } else if machine.contains("msvc") {
        Some("x86_64-pc-windows-msvc")
    } else {
        None // cygwin has another C library
    }
}

/// As the main stack of Rust there. The calls have another one, of the system that runs the program.
const WASM_STACK: &str = "stack-size=1048576";

impl Toolchain {
    pub fn link(&self, object: &Path, sources: &[PathBuf], out: &Path) -> Result<(), String> {
        self.link_with(object, sources, &[], out)
    }

    /// The name that Rust gives to what is compiled for: the one of the files of `prebuilt`.
    pub fn prebuilt(&self) -> &'static str {
        match (self.target, self.triple) {
            (Some(target), _) => target.name,
            (None, Some(triple)) => triple, // Windows
            (None, None) => target::host_name(),
        }
    }

    /// The linker of LLVM, that of `zig` or `wasm-ld`, with the C library that is in `prebuilt`. The stack comes first
    /// in the memory: what goes past its end is outside, and ends the program. A function that is called with other
    /// types than its own is an error here, as it would be one when the program calls it.
    fn link_wasm(&self, object: &Path, runtime: &[PathBuf], native: &[String], out: &Path) -> Result<(), String> {
        let mut command = Command::new(if self.command == "zig" { "zig" } else { "wasm-ld" });
        if self.command == "zig" {
            command.arg("wasm-ld");
        }
        command.args(["--stack-first", "-z", WASM_STACK, "--fatal-warnings", "--gc-sections", "--strip-debug"]);
        command.arg(object).args(native).args(runtime).arg("-o").arg(out);
        self.run(command, "linker")
    }

    /// `runtime`: the files of `prebuilt`; `native`: the arguments for the libraries of `link`.
    pub(super) fn link_with(&self, object: &Path, runtime: &[PathBuf], native: &[String], out: &Path) -> Result<(), String> {
        if self.system == System::Wasi {
            return self.link_wasm(object, runtime, native, out);
        }
        let msvc = self.triple.is_some_and(|t| t.ends_with("msvc"));
        let mut command = Command::new(&self.command);
        command.args(&self.arguments).arg(object);
        command.args(native);
        if !runtime.is_empty() {
            command.args(runtime);
            // what the library of Rust needs
            command.args(match self.system {
                System::MacOs => &[][..],
                System::Linux if self.is_static => &[],
                System::Linux if self.command == "zig" => &["-pthread", "-ldl", "-lunwind"],
                System::Linux => &["-pthread", "-ldl", "-static-libgcc"],
                System::Windows => WINDOWS_LIBRARIES,
                System::Wasi => &[],
            });
            if self.system == System::Windows && self.command == "zig" {
                command.arg("-lunwind");
            }
            // without the parts that the program does not use, nor the debug information of Rust
            command.args(match self.system {
                System::MacOs => &["-Wl,-dead_strip", "-Wl,-S"][..],
                System::Windows if msvc => &["-Wl,/OPT:REF"],
                System::Linux | System::Windows | System::Wasi => &["-Wl,--gc-sections", "-Wl,-S"],
            });
        }
        if !msvc && !(runtime.is_empty() && native.is_empty()) {
            command.arg("-lm");
        }
        if self.is_static {
            command.arg("-static");
        }
        // the same main stack as on the other systems
        if self.system == System::Windows {
            if msvc {
                command.arg("-Wl,/STACK:8388608");
            } else {
                command.args(["-Wl,--stack,8388608", "-static"]);
            }
        }
        command.arg("-o").arg(out);
        self.run(command, "linker")
    }

    /// For the programs that take the C compiler in a variable, such as `CC`.
    pub(super) fn command_line(&self) -> String {
        std::iter::once(&self.command).chain(&self.arguments).map(String::as_str).collect::<Vec<_>>().join(" ")
    }

    /// Go makes its library with the `ar` of this system, which does not know what the objects for Windows
    /// have. With zig, another one takes its place, with an index of the functions.
    pub(super) fn index_archive(&self, library: &Path) -> Result<(), String> {
        if self.command != "zig" {
            return Ok(());
        }
        let fail = |e: std::io::Error| format!("{}: {e}", library.display());
        let new = library.with_extension("new.a");
        let script = library.with_extension("ar");
        std::fs::write(&script, format!("CREATE {}\nADDLIB {}\nSAVE\nEND\n", new.display(), library.display())).map_err(fail)?;
        let mut command = Command::new("zig");
        command.args(["ar", "--format=gnu", "-M"]).stdin(std::fs::File::open(&script).map_err(fail)?);
        self.run(command, "archiver")?;
        let _ = std::fs::remove_file(&script);
        std::fs::rename(&new, library).map_err(fail)
    }

    /// A C file of `link`; `include` is the folder of its headers.
    pub(super) fn compile(&self, source: &Path, include: &Path, out: &Path) -> Result<(), String> {
        let mut command = Command::new(&self.command);
        command.args(&self.arguments).args(["-O2", "-c"]).arg("-I").arg(include);
        if !matches!(self.system, System::Windows | System::Wasi) {
            command.arg("-fPIC"); // `fogu jit` makes a shared library of it
        }
        command.arg(source).arg("-o").arg(out);
        self.run(command, "C compiler")
    }

    /// For the JIT.
    pub(super) fn link_shared(&self, source: &Path, native: &[String], out: &Path) -> Result<(), String> {
        let mut command = Command::new(&self.command);
        command.args(&self.arguments).args(super::native::shared_arguments(self.system)).arg(source).args(native).arg("-o").arg(out);
        if !self.triple.is_some_and(|t| t.ends_with("msvc")) {
            command.arg("-lm");
            if self.system == System::Windows {
                command.arg("-static");
            }
        }
        self.run(command, "linker")
    }

    fn run(&self, mut command: Command, what: &str) -> Result<(), String> {
        let o = command.output().map_err(|e| format!("could not run `{}`: {e}", self.command))?;
        if o.status.success() {
            return Ok(());
        }
        // Microsoft's linker writes its errors to stdout
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        let missing = ["Undefined symbols", "undefined reference", "undefined symbol", "unresolved external"];
        let note = if missing.iter().any(|m| text.contains(m)) {
            "\n  no library has a function that the program declares with `extern fn`: see \"link\" in docs/PACKAGES.md\n"
        } else {
            ""
        };
        let note = if text.contains("function signature mismatch") {
            "\n  a function of C has other types than those of its `extern fn`: for WebAssembly they are the same, such as\n  `usize` for `size_t`, which has 4 bytes there\n"
        } else {
            note
        };
        Err(format!("{what} `{}` failed:\n{text}{note}", self.command))
    }
}

#[cfg(test)]
mod tests {
    use super::windows_triple;

    #[test]
    fn windows_compilers() {
        assert_eq!(windows_triple("x86_64-w64-mingw32"), Some("x86_64-pc-windows-gnu"));
        assert_eq!(windows_triple("x86_64-w64-windows-gnu"), Some("x86_64-pc-windows-gnu"));
        assert_eq!(windows_triple("x86_64-pc-windows-msvc19.44.35207"), Some("x86_64-pc-windows-msvc"));
        for other in ["i686-w64-mingw32", "x86_64-pc-cygwin", "aarch64-pc-windows-msvc", ""] {
            assert_eq!(windows_triple(other), None, "{other}");
        }
    }
}
