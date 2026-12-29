//! The Fogu compiler: Fogu 0.8 syntax with inferred static typing, modules and tasks.
//! text -> tokens -> AST -> type checking -> ownership -> Fogu IR.

pub mod ast;
pub mod check;
pub mod cores;
pub mod format;
pub mod lexer;
pub mod lower;
pub mod modules;
pub mod own;
pub mod parser;
pub mod runtime;
pub mod stdlib;
mod unread;

use crate::ir;
use modules::Start;

/// Each level of an expression takes some stack, and the limits of the parser allow many levels.
/// The memory is only reserved: a small program uses a few pages.
const STACK: usize = 1 << 30;

/// Runs `f` with enough stack for any program that the parser accepts.
pub fn on_large_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| {
        let thread = std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, f).expect("no memory for the compiler");
        thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Compiles the program to verified Fogu IR; also returns the number of functions.
pub fn compile(src: &str, file: &str) -> Result<(ir::Module, usize), String> {
    compile_file(src, file, Start::Main)
}

/// The same, for a file that may not be a program.
pub fn compile_file(src: &str, file: &str, start: Start) -> Result<(ir::Module, usize), String> {
    on_large_stack(|| pipeline(src, file, start))
}

fn pipeline(src: &str, file: &str, start: Start) -> Result<(ir::Module, usize), String> {
    let mut sources = modules::Sources::default();
    let (typed, functions) = analyse(src, file, start, &mut sources, &mut Seen::default()).map_err(|d| sources.render(&d))?;
    let names = sources.public_names();
    let module = lower::lower(&typed, &|span| sources.place_in(span, |i| &names[i]));
    crate::driver::check_ir(&module, "lowering")?;
    Ok((module, functions))
}

/// The first error of the program, and the types of its names, in JSON: for editors.
pub fn diagnose(src: &str, file: &str, start: Start) -> (Option<modules::Report>, String) {
    on_large_stack(|| {
        let mut sources = modules::Sources::default();
        let mut seen = Seen::default();
        let result = analyse(src, file, start, &mut sources, &mut seen);
        (result.err().map(|d| sources.report(&d)), sources.types(&seen.types.take(), &seen.modules))
    })
}

/// What an editor wants to know of a program, even of one with an error further on.
#[derive(Default)]
pub struct Seen {
    /// Each variable where it is used, with its type.
    pub types: std::cell::RefCell<Vec<(String, crate::diag::Span, String)>>,
    modules: Vec<String>,
}

/// The functions at the top level of a file that compiles.
pub fn function_names(src: &str) -> Vec<String> {
    on_large_stack(|| {
        let program = lexer::lex(src).and_then(parser::parse);
        program.map_or(Vec::new(), |p| p.functions.into_iter().map(|f| f.name).collect())
    })
}

/// Does the top level of this test file register tests, `test("name", fn)`?
pub fn registers_tests(src: &str) -> bool {
    on_large_stack(|| lexer::lex(src).and_then(parser::parse).is_ok_and(|p| p.script.is_some()))
}

/// Everything that can refuse a program; also returns the number of functions.
fn analyse(src: &str, file: &str, start: Start, sources: &mut modules::Sources, seen: &mut Seen) -> Result<(check::TProgram, usize), crate::diag::Diagnostic> {
    let dir = std::path::Path::new(file).parent().unwrap_or(std::path::Path::new(""));
    let dir = if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir };
    let program = modules::load(src, file, start, &|name| crate::driver::packages::locate(dir, name), sources)?;
    seen.modules = program.modules.clone();
    let mut typed = check::check(&program, seen)?;
    unread::check(&typed)?;
    own::check(&mut typed)?;
    Ok((typed, program.functions.len()))
}
