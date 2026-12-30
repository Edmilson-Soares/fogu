//! Tests of the compiler: lexer, parser, checks, lowering, Fogu IR passes, command line, examples and
//! generated programs. The programs in `tests/m1` to `tests/m5` cover each feature of the language.

mod abi;
mod fogu_test;
mod check;
mod cli;
mod cycles;
mod dev;
mod effects;
mod embedded;
mod gen;
mod integration;
mod ir;
mod lexer;
mod lowering;
mod parser;
mod packages;
mod project;
mod robust;
mod wasm;

use fogu::driver::Passes;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The compiler, as a user runs it.
pub const FOGU: &str = env!("CARGO_BIN_EXE_fogu");

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A combination of passes and LLVM level, as options of `fogu` and as the library takes it.
#[derive(Debug)]
pub struct Config {
    pub flags: &'static [&'static str],
    pub passes: Passes,
    pub opt: u8,
}

const fn config(flags: &'static [&'static str], opt: bool, ssa: bool, gvn: bool, sccp: bool, llvm: u8) -> Config {
    Config { flags, passes: Passes { opt, ssa, gvn, sccp }, opt: llvm }
}

/// Every program gives the same result in all of them.
pub static CONFIGS: [Config; 11] = [
    config(&["--no-opt"], false, false, false, false, 0),
    config(&["--no-ssa"], true, false, false, false, 0),
    config(&[], true, true, false, false, 0),
    config(&["--no-opt", "--ssa"], false, true, false, false, 0),
    config(&["--no-opt", "--ssa", "--gvn", "--sccp"], false, true, true, true, 0),
    config(&["--gvn"], true, true, true, false, 0),
    config(&["--sccp"], true, true, false, true, 0),
    config(&["--gvn", "--sccp"], true, true, true, true, 0),
    config(&["-O2", "--gvn", "--sccp"], true, true, true, true, 2),
    config(&["-O3"], true, true, false, false, 3),
    config(&["-O3", "--no-ssa"], true, false, false, false, 3),
];

/// A temporary folder, deleted at the end of the test.
pub struct Scratch(PathBuf);

impl Scratch {
    /// `tag` is unique to each test.
    pub fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("fogu_compiler_{}_{tag}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub fn write(&self, name: &str, text: &str) -> PathBuf {
        let p = self.path(name);
        std::fs::write(&p, text).unwrap();
        p
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `fogu <cmd> <flags> <file>`.
pub fn fogu(cmd: &str, flags: &[&str], file: &Path) -> Output {
    Command::new(FOGU).args(cmd.split(' ')).args(flags).arg(file).output().unwrap()
}

pub fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string()
}

pub fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).to_string()
}

/// Compiles to verified Fogu IR and runs the passes, which verify it again after each phase.
pub fn compile(src: &str, passes: &Passes) -> fogu::ir::Module {
    let (mut m, _) = fogu::frontend::compile(src, "t.fg").unwrap_or_else(|e| panic!("should compile: {e}\n{src}"));
    fogu::driver::run_passes(&mut m, passes).unwrap_or_else(|e| panic!("{passes:?}: {e}\n{src}"));
    if passes.ssa {
        fogu::driver::check_owned(&m, "the passes").unwrap_or_else(|e| panic!("{passes:?}: {e}\n{src}"));
    }
    m
}

/// Many programs in one native executable, which runs the one whose number it receives.
/// Each executable costs a link and, on macOS, about a second the first time it starts.
pub struct Native {
    dir: Scratch,
    objects: Vec<PathBuf>,
}

pub struct Executable {
    path: PathBuf,
    _dir: Scratch,
}

impl Native {
    pub fn new(tag: &str) -> Native {
        Native { dir: Scratch::new(&format!("native_{tag}")), objects: Vec::new() }
    }

    /// Compiles the program to an object; returns its number.
    pub fn add(&mut self, src: &str, c: &Config) -> usize {
        let n = self.objects.len();
        let mut m = compile(src, &c.passes);
        fogu::driver::check_once(&mut m, &c.passes, c.opt).unwrap_or_else(|e| panic!("{c:?}: {e}\n{src}"));
        // the functions of each program get names of their own; `main` later, as it is the only one that others can call
        for f in &mut m.funcs {
            if !f.external && f.name != "main" {
                f.name = format!("p{n}_{}", f.name);
            } else if let Some(task) = f.name.strip_prefix("__fogu_fnaddr.") {
                f.name = format!("__fogu_fnaddr.p{n}_{task}");
            }
        }
        let object = self.dir.path(&format!("p{n}.o"));
        fogu::driver::with_llvm_for(&m, c.opt, fogu::driver::toolchain::find().unwrap().triple, |m, machine| {
            let main = format!("fogu_p{n}_main");
            m.get_function("main").expect("a program has it").as_global_value().set_name(&main);
            fogu::codegen::llvm::write_object(m, machine, &object)
        })
            .unwrap_or_else(|e| panic!("{c:?}: {e}\n{src}"));
        self.objects.push(object);
        n
    }

    pub fn link(self) -> Executable {
        let names: Vec<String> = (0..self.objects.len()).map(|n| format!("fogu_p{n}_main")).collect();
        let declarations: String = names.iter().map(|n| format!("int {n}(void);\n")).collect();
        let main = format!(
            "#include <stdlib.h>\n{declarations}int main(void) {{\n\
             \x20   static int (*const programs[])(void) = {{ {} }};\n\
             \x20   const char *n = getenv(\"FOGU_TEST_PROGRAM\");\n\
             \x20   return n ? programs[atoi(n)]() : 2;\n}}\n",
            names.join(", ")
        );
        let path = fogu::driver::executable_name(self.dir.path("programs"));
        let mut inputs = vec![self.dir.write("programs_main.c", &main)];
        inputs.extend_from_slice(&self.objects[1..]);
        let compiler = fogu::driver::toolchain::find().unwrap();
        for (name, content) in fogu::driver::prebuilt::files(compiler.prebuilt(), true).unwrap() {
            let library = self.dir.path(name);
            std::fs::write(&library, content).unwrap();
            inputs.push(library);
        }
        compiler.link(&self.objects[0], &inputs, &path).unwrap();
        Executable { path, _dir: self.dir }
    }
}

impl Executable {
    pub fn run(&self, n: usize) -> Output {
        // not an argument: the program would see it
        Command::new(&self.path).env("FOGU_TEST_PROGRAM", n.to_string()).output().unwrap()
    }
}

/// Checks what a program wrote and how it ended: exit code 0, or 1 and `error: <err>`.
/// `what` describes the program, and only runs if the check fails.
pub fn assert_result(o: &Output, out: &str, err: Option<&str>, what: impl Fn() -> String) {
    let got = stdout(o);
    if got != out {
        let line = got.lines().zip(out.lines()).take_while(|(a, b)| a == b).count();
        panic!(
            "output differs at line {}: expected {:?}, got {:?}\n{}\n{}",
            line + 1,
            out.lines().nth(line),
            got.lines().nth(line),
            stderr(o),
            what()
        );
    }
    assert_eq!(o.status.code(), Some(i32::from(err.is_some())), "exit code\n{}\n{}", stderr(o), what());
    if let Some(e) = err {
        assert!(stderr(o).lines().any(|l| l == format!("error: {e}")), "expected `{e}`\n{}\n{}", stderr(o), what());
    }
}

/// xorshift64: the same numbers on every machine.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }

    /// True once in `n` times.
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}
