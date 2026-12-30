//! Command-line interface.

use super::*;
use crate::frontend::modules::{Start, TEST_FILE};
use std::path::PathBuf;
use std::process::ExitCode;

/// The tag of a release is `v` and this; also in Cargo.toml and Cargo.lock.
pub(super) const VERSION: &str = "0.9.3";

const USAGE: &str = "\
fogu - experimental compiler (Rust + Inkwell + LLVM)

USAGE:
    fogu new   <name>                         create a project in a new folder
    fogu init [-y]                            create a project in this folder (-y: without questions)
                                            (--lib, in both: a library, with exports and no main)
    fogu --abi <c,rust,go,zig>                add code in these languages to the project, ready to be called
                                            (also with `new` and `init`: fogu new app --abi rust)
    fogu add <source>...                      add packages to the project (also: fogu get)
    fogu remove <name>...                     remove packages from the project
    fogu install [--frozen]                   install the packages of fogu.json (--frozen: fogu.lock must not change)
    fogu update [name]...                     move to the latest versions that fogu.json allows
    fogu list                                 the packages of the project
    fogu audit [--json]                       compare what is installed with fogu.lock, and show the licenses
                                            (-g, in these six: the packages of ~/.fogu, for files without a project)
    fogu <file.fg> [args]                    run it at once, in memory (JIT): no file is written and no C
                                            compiler is needed
    fogu run [options] <file.fg> [args]      the same, with options (also: fogu jit). What begins with `-`
                                            goes to the program only after `--`
    fogu .                                    run the project of this folder: its script `start`, or else its
                                            entry (also: fogu <folder>)
    fogu <package>/<file.fg> [args]           run a file of an installed package
    fogu -e '<code>' [args]                   run the code; it can use all of `std`
    fogu -p '<expression>' [args]             print its value
    fogu build <file.fg> [-o out] [options]  compile to a native executable
    fogu build run [options] <file.fg> [-o out] [args]
                                            compile to a native executable and run it
    fogu --compile [file|folder] [-o dist] [--target <system>,...|all]
                                            the executable to distribute, in dist/, with everything inside
                                            (-O2 without another level; also: fogu build --compile)
    fogu build --targets                      the systems, and those that this machine can compile for
    fogu check <file.fg>                     type-check only
    fogu <script> [args]                      run a script of fogu.json (also: fogu run <script>)
    fogu --watch <file.fg> [args]            run it again when a .fg, fogu.json or .env changes. Also an option
                                            of `fogu run`, `fogu check` and `fogu test`
    fogu test [path]... [-t text | --filter text] [--timeout 30s]
                                            run the tests of the files *.test.fg: test(name, fn) and fn test_*()
    fogu fmt [path]... [--check]              give the files the usual layout: indentation, spaces and blank
                                            lines (--check: only say which would change)
    fogu --version                            print the version

Inside a project (a folder with fogu.json) the file can be omitted: `fogu run`, `fogu build`, `fogu build run`, `fogu check`.
A program starts in `fn main()`. `fogu run`, `fogu build run` and `fogu test` give it the variables of the file .env,
of the project or of this folder, that the system does not have (FOGU_DOTENV=0: none).

PACKAGES (fogu add):
    name, name@1.2.0           a library of the Fogu server (FOGU_SERVER is another one)
    user/repo                  GitHub; also gitlab:, bitbucket: and codeberg:
    user/repo@^1.2.0           the highest tag v1.2.3 in the range (^ ~ 1.x \">=1.0.0 <2.0.0\")
    user/repo#main             a branch, a tag or a commit
    https://host/repo.git      any git repository (https, ssh, git@host:user/repo.git)
    https://host/pkg.tar.gz    an archive
    ./folder                   a local folder or .tar.gz file, copied; after a change: fogu update
    link:./folder              a local folder, used in place
    name@<source>              another name for the imports

OPTIONS:
    -O0 | -O1 | -O2 | -O3      LLVM optimisation level (default -O0)
    --target <system>          with build: compile for another system or processor (see TARGETS)
    --emit <what>              tokens | ast | fogu-ir | llvm-ir | asm | obj | exe (default exe)
    --json                     with check: the error as one line of JSON in stdout, for editors
    --stdin                    with check: the text of <file> comes from stdin (it may not be saved yet)
    --lib                      with check: the file is a module or a library, without main
    --effects                  with check, experimental: what each function and each package may use (files,
                               network, processes, environment, clock, randomness, C, unsafe), and how it
                               gets there. It is not a sandbox. With --json: one line of JSON
    --no-collector             refuse a program that may make a value lead to itself, and say where: without that,
                               it has no garbage collector (docs/COLLECTOR.md)
    --cores <n | all>          first, or after `run`: how many cores the tasks may use (also FOGU_CORES)
    --stats                    print Fogu IR / LLVM IR metrics, pass statistics and phase times (stderr)
PASSES (default: Fogu optimiser + SSA, i.e. fold/forward/DCE, then pruned mem2reg):
    --gvn                      also run global value numbering (optional)
    --sccp                     also run sparse conditional constant propagation (optional)
    --no-ssa                   keep variables in slots (diagnostics / comparison, not recommended)
    --no-opt                   no Fogu passes at all (implies --no-ssa): lowering goes straight to LLVM
    --fogu-opt, --ssa           explicit forms of the default; they override --no-opt / --no-ssa
                               (--gvn and --sccp need SSA)
    -o <path>                  output file (text outputs go to stdout without it)

TARGETS (--target):
    x86_64-unknown-linux-musl  or linux-x64          static: it runs on any Linux
    aarch64-unknown-linux-musl or linux-arm64        also a Raspberry Pi with a 64-bit system
    armv7-unknown-linux-musleabihf or linux-armv7    32 bits: a Raspberry Pi 2 or later
    arm-unknown-linux-musleabihf   or linux-armv6    32 bits: any Raspberry Pi, also the first and the Zero
    x86_64-unknown-linux-gnu   or linux-x64-gnu      with the C library of the system
    aarch64-unknown-linux-gnu  or linux-arm64-gnu
    x86_64-apple-darwin        or macos-x64
    aarch64-apple-darwin       or macos-arm64
    x86_64-pc-windows-gnu      or windows-x64
    wasm32-wasip1              or wasm32-wasi        experimental: WebAssembly, for node, wasmtime or a browser; without
                                                     tasks, network, other programs or signals (docs/WASM.md)

The C compiler that links the programs is the first of cc, clang and gcc, or the one in FOGU_CC.
For another system it is the cross compiler of GCC (such as x86_64-w64-mingw32-gcc), or zig.
";

/// A script with one of these names runs only with `fogu run <name>`.
const COMMANDS: [&str; 24] = [
    "new", "init", "add", "a", "get", "remove", "rm", "uninstall", "install", "i", "update", "up", "upgrade", "list", "ls", "audit", "test", "run", "jit",
    "build", "check", "modules", "help", "version",
];

struct Opts {
    cmd: String,
    /// `fogu build run`: the executable also runs.
    run: bool,
    input: PathBuf,
    /// `fogu -e`: the text, instead of that of the file.
    code: Option<String>,
    output: Option<PathBuf>,
    target: Option<&'static target::Target>,
    opt: u8,
    emit: String,
    passes: Passes,
    stats: bool,
    /// A library has no `main`: it can only be checked.
    library: bool,
    json: bool,
    types: bool,
    /// docs/EFFECTS.md
    effects: bool,
    /// A program that needs the collector of cycles is refused.
    no_collector: bool,
    stdin: bool,
    /// For `fogu test`: the function that takes the place of `main`.
    test: Option<String>,
    /// For the program: what comes after `--`.
    args: Vec<String>,
}

fn parse_args(args: &[String]) -> Result<Opts, String> {
    let mut it = args.iter();
    let cmd = it.next().ok_or("missing command")?.clone();
    if !["check", "build", "run", "jit"].contains(&cmd.as_str()) {
        return Err(format!("unknown command `{cmd}`"));
    }
    // the first name after `build`: a file of the program ends in .fg
    let run = cmd == "build" && it.as_slice().first().is_some_and(|a| a == "run");
    if run {
        it.next();
    }
    let runs = run || cmd == "run" || cmd == "jit";
    let (mut input, mut output, mut opt, mut emit) = (None, None, 0u8, "exe".to_string());
    let (mut fogu_opt, mut ssa, mut gvn, mut sccp, mut stats) = (false, false, false, false, false);
    let (mut no_opt, mut no_ssa) = (false, false);
    let mut target = None;
    let mut effects = false;
    let mut no_collector = false;
    let (mut library, mut json, mut types, mut stdin, mut test, mut program_args) = (false, false, false, false, None, Vec::new());
    while let Some(a) = it.next() {
        match a.as_str() {
            "-O0" => opt = 0,
            "-O1" => opt = 1,
            "-O2" => opt = 2,
            "-O3" => opt = 3,
            "--fogu-opt" => fogu_opt = true,
            "--ssa" => ssa = true,
            "--gvn" => gvn = true,
            "--sccp" => sccp = true,
            "--no-ssa" => no_ssa = true,
            "--no-opt" => no_opt = true,
            "--stats" => stats = true,
            "--test" if cmd == "jit" => test = Some(it.next().ok_or("`--test` needs a name")?.clone()),
            "--json" | "--types" | "--stdin" | "--lib" | "--effects" if cmd != "check" => return Err(format!("`{a}` is only for `fogu check`")),
            "--json" => json = true,
            "--types" => types = true,
            "--effects" => effects = true,
            "--no-collector" => no_collector = true,
            "--stdin" => stdin = true,
            "--lib" => library = true,
            "--" if runs => program_args = it.by_ref().cloned().collect(),
            "--target" if cmd != "build" || run => return Err("`--target` is only for `fogu build`".into()),
            "--target" => target = Some(target::parse(it.next().ok_or("`--target` needs a value")?)?),
            "-o" => output = Some(PathBuf::from(it.next().ok_or("`-o` needs a path")?)),
            "--emit" => emit = it.next().ok_or("`--emit` needs a value")?.clone(),
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s if input.is_none() => input = Some(PathBuf::from(s)),
            s if runs => {
                program_args.push(s.to_string());
                program_args.extend(it.by_ref().cloned());
            }
            s => return Err(format!("unexpected argument `{s}`")),
        }
    }
    if (cmd == "run" || cmd == "jit") && emit == "exe" && output.is_some() {
        return Err(format!("`fogu {cmd}` writes no file: for an executable, `fogu build run -o <path>`"));
    }
    let input = match input {
        Some(path) if !path.is_dir() => path,
        folder => {
            let here = std::env::current_dir().map_err(|e| e.to_string())?;
            let project = match folder {
                Some(folder) => {
                    let folder = canonicalize(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
                    project::read(&folder)?.ok_or_else(|| format!("'{}' is not a project (no fogu.json)", folder.display()))?
                }
                None => project::find(&here)?.ok_or("missing input file, and this is not a project (no fogu.json)")?,
            };
            library |= project.is_library();
            if library && cmd != "check" {
                return Err(format!("'{}' is a library: it has nothing to run (use `fogu check`)", project.name));
            }
            if cmd == "build" && emit == "exe" && output.is_none() {
                let executable = project.executable(target);
                std::fs::create_dir_all(executable.parent().expect("a file in build/")).map_err(|e| e.to_string())?;
                output = Some(executable);
            }
            // shorter paths in the messages
            project.entry.strip_prefix(&here).map(PathBuf::from).unwrap_or(project.entry)
        }
    };
    if (fogu_opt && no_opt) || (ssa && no_ssa) {
        return Err("contradictory pass options (--fogu-opt/--ssa versus --no-opt/--no-ssa)".into());
    }
    let passes = Passes {
        opt: fogu_opt || !no_opt,
        ssa: ssa || (!no_ssa && !no_opt),
        gvn,
        sccp,
    };
    Ok(Opts { cmd, run, input, code: None, output, target, opt, emit, passes, stats, library, json, types, effects, no_collector, stdin, test, args: program_args })
}

fn finish(result: Result<u8, String>) -> ExitCode {
    result.map_or_else(
        |e| {
            eprintln!("fogu: {e}");
            ExitCode::from(1)
        },
        ExitCode::from,
    )
}

/// Takes `--watch` out, if it is one of `fogu` and not of the program: that is, before `--` and, when a program
/// runs, before its second name.
fn take_watch(args: &mut Vec<String>) -> bool {
    let runs = args.first().is_some_and(|a| a == "run" || a == "jit");
    let mut names = 0;
    for i in 1..args.len() {
        match args[i].as_str() {
            "--watch" | "-w" => {
                args.remove(i);
                return true;
            }
            "--" => return false,
            a if !a.starts_with('-') => {
                names += 1;
                if runs && names == 2 {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

fn watch(args: &[String]) -> Result<u8, String> {
    let command = args[0].as_str();
    if !["run", "jit", "check", "test"].contains(&command) {
        return Err("`--watch` is for `fogu run`, `fogu check` and `fogu test`".into());
    }
    // the first one that is a file or a folder, and not the value of an option
    let given = args[1..].iter().take_while(|a| *a != "--").map(PathBuf::from).find(|a| a.exists());
    if given.is_none() && args.get(1).is_some_and(|a| !a.starts_with('-')) {
        return Err(format!("{}: there is no such file or folder (for a script, `--watch` goes in its command)", args[1]));
    }
    let folder = match given {
        Some(path) if path.is_dir() => path,
        Some(path) => path.parent().map(PathBuf::from).unwrap_or_default(),
        None => PathBuf::new(),
    };
    watch::run(args, &std::env::current_dir().map_err(|e| e.to_string())?.join(folder), command == "check" || command == "test")
}

/// The script with the name of `args[0]`, or of `args[1]` after `run`: the project, the name and its arguments.
fn script(args: &[String]) -> Result<Option<(project::Project, String, Vec<String>)>, String> {
    let (name, rest) = match args {
        [run, name, rest @ ..] if run == "run" => (name, rest),
        [name, rest @ ..] if !COMMANDS.contains(&name.as_str()) => (name, rest),
        _ => return Ok(None),
    };
    if name.starts_with('-') || name.ends_with(".fg") || Path::new(name).is_file() {
        return Ok(None);
    }
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let Some(project) = project::find(&here)? else { return Ok(None) };
    if !project.scripts.contains_key(name) {
        if Path::new(name).is_dir() {
            return Ok(None);
        }
        let known: Vec<_> = project.scripts.keys().map(String::as_str).collect();
        let known = if known.is_empty() { "fogu.json has no \"scripts\"".into() } else { format!("the scripts are: {}", known.join(", ")) };
        return Err(format!("`{name}` is not a command, a file or a script ({known})"));
    }
    Ok(Some((project, name.clone(), rest.to_vec())))
}

/// For `fogu .` and `fogu <folder>`: the script `start` of the project in that folder.
fn start_script(folder: &str, args: &[String]) -> Option<(project::Project, String, Vec<String>)> {
    let folder = canonicalize(Path::new(folder)).ok()?;
    // a mistake in fogu.json is reported when the project runs
    let project = project::read(&folder).ok().flatten()?;
    project.scripts.contains_key("start").then(|| (project, "start".to_string(), args.to_vec()))
}

/// An argument in the line of a script, for the shell that runs it.
#[cfg(not(windows))]
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Twice: for the program, where `\` protects a quote, and for `cmd`, which counts every quote and for which `^`
/// protects what is out of them. It always replaces `%NAME%`.
#[cfg(any(windows, test))]
fn quoted_for_cmd(text: &str) -> String {
    let plain = !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "-_./\\:=,+@".contains(c));
    let mut inner = String::new();
    let mut slashes = 0;
    for c in text.chars() {
        if c == '"' {
            inner.push_str(&"\\".repeat(slashes + 1));
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        inner.push(c);
    }
    if plain {
        return inner;
    }
    let mut out = String::new();
    let mut inside = false;
    for c in format!("\"{inner}{}\"", "\\".repeat(slashes)).chars() {
        inside ^= c == '"';
        if !inside && "&|<>^()".contains(c) {
            out.push('^');
        }
        out.push(c);
    }
    out
}

/// In the folder of the project, with this `fogu` as `fogu` and the variables of `.env`.
fn run_script(project: &project::Project, name: &str, args: &[String]) -> Result<u8, String> {
    #[cfg(windows)]
    use quoted_for_cmd as quoted;
    let line = std::iter::once(project.scripts[name].clone()).chain(args.iter().map(|a| quoted(a))).collect::<Vec<_>>().join(" ");
    eprintln!("$ {line}");
    let mut command;
    #[cfg(unix)]
    {
        command = Command::new("/bin/sh");
        command.arg("-c").arg(&line);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command = Command::new("cmd");
        command.raw_arg("/D /S /C").raw_arg(format!("\"{line}\""));
    }
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders = own.parent().map(PathBuf::from).into_iter().chain(std::env::split_paths(&path));
    command.env("PATH", std::env::join_paths(folders).map_err(|e| e.to_string())?).env("FOGU_PROJECT", &project.root);
    let variables = env::load(&project.root)?;
    let names: Vec<&str> = variables.iter().map(|v| v.0.as_str()).collect();
    command.env(env::FROM_FILE, names.join(",")).envs(variables.iter().map(|v| (&v.0, &v.1))).current_dir(&project.root);
    // in its place: what stops `fogu` stops the script
    #[cfg(unix)]
    return Err(std::os::unix::process::CommandExt::exec(&mut command).to_string());
    #[cfg(not(unix))]
    exit_code(command.status())
}

pub fn run(mut args: Vec<String>) -> ExitCode {
    watch::follow_parent();
    // `--cores 4`, first or after `run`, is FOGU_CORES=4
    let first = usize::from(args.first().is_some_and(|a| a == "run"));
    if args.get(first).is_some_and(|a| a == "--cores") {
        let Some(n) = args.get(first + 1).filter(|n| *n == "all" || n.parse::<u16>().is_ok_and(|n| n > 0)) else {
            return finish(Err("`--cores` needs a number or `all`".into()));
        };
        std::env::set_var("FOGU_CORES", n);
        args.drain(first..first + 2);
    }
    let watched = args.first().is_some_and(|a| a == "--watch" || a == "-w");
    if watched {
        args.remove(0);
        if args.is_empty() {
            args.push("run".into());
        }
    }
    let mut code = None;
    if let Some(first) = args.first().cloned() {
        let shown = first == "-p";
        if shown || first == "-e" {
            if args.len() < 2 {
                eprintln!("fogu: `{first}` needs the code");
                return ExitCode::from(2);
            }
            code = Some(program_of(&args.remove(1), shown));
            args[0] = "<code>".into();
        }
        // `fogu app.fg a -b` is `fogu run app.fg -- a -b`
        let folder = !COMMANDS.contains(&first.as_str()) && first != "fmt" && Path::new(&first).is_dir() && (is_path(&first) || !matches!(script(&args), Ok(Some(_))));
        if let Some((project, name, rest)) = start_script(&first, &args[1..]).filter(|_| folder && !watched) {
            return finish(run_script(&project, &name, &rest));
        }
        if first.ends_with(".fg") && !is_path(&first) && !Path::new(&first).exists() {
            match packages::file_of(&first) {
                Ok(Some(file)) => args[0] = file.display().to_string(),
                Ok(None) => {}
                Err(e) => return finish(Err(e)),
            }
        }
        if code.is_some() || folder || first.ends_with(".fg") {
            args.insert(0, "run".into());
            if args.get(2).is_some_and(|a| a != "--") {
                args.insert(2, "--".into());
            }
        }
    }
    if args.len() > 0 && (take_watch(&mut args) || watched) {
        return match code {
            Some(_) => finish(Err("`--watch` needs a file".into())),
            None => finish(watch(&args)),
        };
    }
    if args.first().is_some_and(|a| ["-V", "-v", "--version", "version"].contains(&a.as_str())) {
        println!("fogu {VERSION}");
        return ExitCode::SUCCESS;
    }
    if args.is_empty() || ["-h", "--help", "help"].contains(&args[0].as_str()) {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    // for editors: the text of the standard modules, with their comments
    if args[0] == "modules" {
        use crate::frontend::{modules::quoted, stdlib::MODULES};
        let all: Vec<String> = MODULES.iter().map(|m| format!("{}:{}", quoted(m.name), quoted(m.source))).collect();
        println!("{{{}}}", all.join(","));
        return ExitCode::SUCCESS;
    }
    if args[0] == "test" {
        return match tests::run(&args[1..]) {
            Ok(passed) => ExitCode::from(u8::from(!passed)),
            Err(e) => {
                eprintln!("fogu: {e}");
                ExitCode::from(2)
            }
        };
    }
    // a script with this name, from before the command existed, goes first
    if args[0] == "fmt" && !matches!(script(&args), Ok(Some(_))) {
        return match fmt::run(&args[1..]) {
            Ok(fine) => ExitCode::from(u8::from(!fine)),
            Err(e) => {
                eprintln!("fogu: {e}");
                ExitCode::from(2)
            }
        };
    }
    if args[0] == "--compile" {
        return finish(compile::run(&args));
    }
    // what comes after `fogu build run` is of the program
    if args[0] == "build" && args.get(1).is_none_or(|a| a != "run") {
        if args.iter().any(|a| a == "--targets") {
            compile::targets();
            return ExitCode::SUCCESS;
        }
        if args.iter().any(|a| a == "--compile" || a == "--build") {
            return finish(compile::run(&args[1..]));
        }
    }
    // `fogu --abi rust` in a project, and an option of `new` and `init`
    let first = args[0].split('=').next().unwrap_or_default();
    let mut languages = Vec::new();
    if matches!(first, "new" | "init" | "--abi") {
        match super::interop::take(&mut args) {
            Ok(found) => languages = found.unwrap_or_default(),
            Err(e) => return finish(Err(e)),
        }
        match args.first() {
            None => return finish(super::interop::add(&languages).map(|_| 0)),
            Some(a) if a != "new" && a != "init" => return finish(Err(format!("unknown argument '{a}'\n{}", super::interop::USAGE))),
            Some(_) => {}
        }
    }
    let project_command = match (args[0].as_str(), &args[1..]) {
        ("new", [name]) => Some(project::create(name, false, &languages)),
        ("new", [lib, name]) | ("new", [name, lib]) if lib == "--lib" => Some(project::create(name, true, &languages)),
        ("new", _) => Some(Err("usage: fogu new <name> [--lib] [--abi c,rust,go,zig]".into())),
        ("init", options) => Some(project::init(options, &languages)),
        ("add" | "a" | "get", packages) => Some(packages::add(packages)),
        ("remove" | "rm" | "uninstall", names) => Some(packages::remove(names)),
        ("install" | "i", options) => Some(packages::install(options)),
        ("update" | "up" | "upgrade", names) => Some(packages::update(names)),
        ("list" | "ls", options) => Some(packages::list(options)),
        ("audit", options) => return finish(packages::audit(options).map(|fine| u8::from(!fine))),
        _ => None,
    };
    if let Some(result) = project_command {
        return finish(result.map(|_| 0));
    }
    if code.is_none() {
        match script(&args) {
            Ok(None) => {}
            Ok(Some((project, name, rest))) => return finish(run_script(&project, &name, &rest)),
            Err(e) => {
                eprintln!("fogu: {e}");
                return ExitCode::from(2);
            }
        }
    }
    let opts = match parse_args(&args) {
        Ok(o) => Opts { code, ..o },
        Err(e) => {
            eprintln!("fogu: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match execute(&opts) {
        Ok(code) => ExitCode::from(code),
        Err(msg) => {
            eprint!("{msg}");
            if !msg.ends_with('\n') {
                eprintln!();
            }
            ExitCode::from(1)
        }
    }
}

fn emit_text(opts: &Opts, text: String) -> Result<u8, String> {
    match &opts.output {
        Some(p) => {
            not_a_source(p, &opts.input)?;
            std::fs::write(p, text).map_err(|e| format!("{}: {e}", p.display()))?
        }
        None => print!("{text}"),
    }
    Ok(0)
}

fn execute(opts: &Opts) -> Result<u8, String> {
    let file = opts.input.display().to_string();
    let src = match &opts.code {
        Some(code) => Ok(code.clone()),
        None if opts.stdin => std::io::read_to_string(std::io::stdin()),
        None => std::fs::read_to_string(&opts.input),
    };
    let src = src.map_err(|e| format!("{file}: {e}"))?;
    let name = file.clone();

    // the entry file only: nothing is checked and the imports are not read
    if opts.emit == "tokens" || opts.emit == "ast" {
        let text = crate::frontend::on_large_stack(|| {
            let tokens = crate::frontend::lexer::lex(&src)?;
            if opts.emit == "tokens" {
                return Ok(format!("{tokens:#?}\n"));
            }
            crate::frontend::parser::parse(tokens).map(|program| format!("{program:#?}\n"))
        });
        return emit_text(opts, text.map_err(|d: crate::diag::Diagnostic| d.render(&name, &src))?);
    }
    let start = match &opts.test {
        Some(name) => Start::Test(name),
        None if opts.cmd == "check" && file.ends_with(TEST_FILE) => Start::Tests,
        // `test("name", fn)` at the top level: they run
        None if file.ends_with(TEST_FILE) && !opts.library => Start::Suite,
        None if opts.library => Start::Library,
        None => Start::Main,
    };
    if opts.no_collector {
        crate::frontend::without_collector(&src, &file, start)?;
    }
    if opts.effects {
        // with `--json`, a program with an error gives that error, as without `--effects`
        match crate::frontend::effects(&src, &file, start) {
            Ok((report, took)) => {
                print!("{}", if opts.json { report.json() + "\n" } else { report.text() });
                if opts.stats {
                    eprintln!("[stats] time (ms)       : effects={:.2}", took.as_secs_f64() * 1000.0);
                }
                return Ok(0);
            }
            Err(e) if !opts.json => return Err(e),
            Err(_) => {}
        }
    }
    if opts.json {
        let (report, types) = crate::frontend::diagnose(&src, &file, start);
        if let Some(report) = &report {
            println!("{}", report.json());
        }
        if opts.types {
            println!("{types}");
        }
        return Ok(report.is_some() as u8);
    }
    let triple = opts.target.filter(|t| !t.is_host()).map(|t| t.triple);
    let t0 = std::time::Instant::now();
    let (mut module, nfunctions) = crate::frontend::compile_for(&src, &name, start, opts.target.is_some_and(|t| t.is_wasm()))?;
    let t_front = t0.elapsed();
    let before = crate::ir::metrics::Metrics::of(&module);
    let mut t_opt = None;
    let mut report = PassReport::default();
    if opts.passes != Passes::NONE {
        let t = std::time::Instant::now();
        report = run_passes(&mut module, &opts.passes)?;
        crate::driver::check_once(&mut module, &opts.passes, opts.opt)?;
        t_opt = Some(t.elapsed());
    }
    if opts.stats {
        eprintln!("[stats] fogu-ir lowered  : {before}");
        if let (Some(st), Some(m)) = (&report.opt_slots, &report.after_opt) {
            eprintln!("[stats] fogu-opt passes  : {st:?}");
            eprintln!("[stats] fogu-ir optimised: {m}");
        }
        if let (Some(st), Some(m)) = (&report.ssa, &report.after_ssa) {
            eprintln!("[stats] ssa (mem2reg)   : {st:?}");
            eprintln!("[stats] fogu-ir ssa      : {m}");
        }
        if let Some(st) = &report.opt_ssa {
            eprintln!("[stats] fogu-opt on ssa  : {st:?}");
        }
        if let (Some(st), Some(m)) = (&report.sccp, &report.after_sccp) {
            eprintln!("[stats] sccp            : {st:?}");
            eprintln!("[stats] fogu-ir sccp     : {m}");
        }
        if let (Some(st), Some(m)) = (&report.gvn, &report.after_gvn) {
            eprintln!("[stats] gvn             : {st:?}");
            eprintln!("[stats] fogu-ir gvn      : {m}");
        }
        if opts.passes != Passes::NONE {
            eprintln!("[stats] fogu-ir final    : {}", crate::ir::metrics::Metrics::of(&module));
        }
        let t = std::time::Instant::now();
        let lm = with_llvm_for(&module, opts.opt, triple, |m, _| Ok(llvm::llvm_metrics(m)))?;
        let t_llvm = t.elapsed();
        eprintln!("[stats] llvm-ir -O{}     : {lm}", opts.opt);
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        eprintln!(
            "[stats] time (ms)       : frontend={:.2} fogu-passes={} llvm(gen+passes)={:.2}",
            ms(t_front),
            t_opt.map_or("-".to_string(), |d| format!("{:.2}", ms(d))),
            ms(t_llvm)
        );
    }

    match (opts.cmd.as_str(), opts.emit.as_str()) {
        ("check", _) => {
            eprintln!("ok: {nfunctions} function(s) checked");
            Ok(0)
        }
        (_, "fogu-ir") => emit_text(opts, module.to_string()),
        (_, "llvm-ir") => emit_text(opts, llvm_ir_text_for(&module, opts.opt, triple)?),
        (_, "asm") | (_, "obj") => {
            let ext = if opts.emit == "asm" { "s" } else { "o" };
            let out = opts.output.clone().unwrap_or_else(|| opts.input.with_extension(ext));
            not_a_source(&out, &opts.input)?;
            with_llvm_for(&module, opts.opt, triple, |m, mc| {
                if ext == "s" { llvm::write_asm(m, mc, &out) } else { llvm::write_object(m, mc, &out) }
            })?;
            eprintln!("wrote {}", out.display());
            Ok(0)
        }
        ("run" | "jit", "exe") => {
            // `fogu test` already built them
            let ready = opts.test.is_some() || std::env::var_os("FOGU_TEST_EVENTS").is_some();
            let libraries = native::load(&module, &opts.input, ready)?;
            for (name, value) in env::load(opts.input.parent().unwrap_or(&opts.input))? {
                std::env::set_var(name, value);
            }
            let run = || with_llvm(&module, opts.opt, |m, _| llvm::jit_main_with(m, opts.opt, libraries.as_ref()));
            let code = crate::frontend::runtime::with_program_args(&opts.args, run)?;
            Ok((code & 0xff) as u8)
        }
        ("build", "exe") if !opts.run => {
            let out = executable_name_for(opts.output.clone().unwrap_or_else(|| opts.input.with_extension("")), opts.target);
            not_a_source(&out, &opts.input)?;
            let system = opts.target.map_or(super::target::host(), |t| t.system);
            super::app::note_if_ignored(super::app::project_of(Some(&opts.input))?.as_ref(), system);
            build_executable_for(&module, opts.opt, opts.target, Some(&opts.input), &out)?;
            eprintln!("wrote {}", out.display());
            Ok(0)
        }
        ("build", "exe") => {
            let variables = env::load(opts.input.parent().unwrap_or(&opts.input))?;
            // in a project, or with `-o`, the executable stays; that of a single file is only for now
            if let Some(out) = &opts.output {
                let exe = executable_name_for(out.clone(), None);
                not_a_source(&exe, &opts.input)?;
                build_executable_for(&module, opts.opt, None, Some(&opts.input), &exe)?;
                // a name without a folder would be looked for in the PATH
                let exe = std::path::absolute(&exe).map_err(|e| e.to_string())?;
                return exit_code(Command::new(&exe).args(crate::frontend::runtime::as_given(&opts.args)).envs(variables).status());
            }
            let dir = std::env::temp_dir().join(format!("fogu-run-{}", std::process::id()));
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let exe = dir.join(if cfg!(windows) { "a.exe" } else { "a.out" });
            let built = build_executable_for(&module, opts.opt, None, Some(&opts.input), &exe);
            let code = built.and_then(|_| exit_code(Command::new(&exe).args(crate::frontend::runtime::as_given(&opts.args)).envs(variables).status()));
            let _ = std::fs::remove_dir_all(&dir);
            code
        }
        (cmd, emit) => Err(format!("unsupported combination: `{cmd}` with `--emit {emit}`")),
    }
}

/// What is built does not take the place of a source.
fn not_a_source(out: &Path, input: &Path) -> Result<(), String> {
    if out.extension().is_some_and(|e| e == "fg") || super::same_file(out, input) {
        return Err(format!("the output '{}' would replace a source file: give another name with -o", out.display()));
    }
    Ok(())
}

/// Written as a path, and not as a name.
fn is_path(text: &str) -> bool {
    [".", ".."].contains(&text) || text.starts_with(['/', '\\']) || text.starts_with("./") || text.starts_with("../") || text.contains('\\')
}

/// That of a program that ended, or why the system ended it.
fn exit_code(status: std::io::Result<std::process::ExitStatus>) -> Result<u8, String> {
    let status = status.map_err(|e| e.to_string())?;
    match (status.code(), crash(&status)) {
        (Some(c), None) => Ok(c as u8),
        (_, why) => Err(format!("program terminated by the system: {}", why.unwrap_or_default())),
    }
}

/// The code of `fogu -e` as a program: its imports, then a `main` with the rest. `-p` prints it.
fn program_of(code: &str, print: bool) -> String {
    use crate::frontend::lexer::{self, Tok};
    let word = |t: &Tok, w: &str| matches!(t, Tok::Ident(s) if s == w);
    let tokens = lexer::lex(code).unwrap_or_default();
    // a whole program
    if tokens.windows(2).any(|t| word(&t[0].tok, "fn") && word(&t[1].tok, "main")) {
        return code.to_string();
    }
    // an import ends in the text after `from`
    let mut rest = 0;
    let mut at = 0;
    while tokens.get(at).is_some_and(|t| word(&t.tok, "import")) {
        let Some(n) = tokens[at..].iter().position(|t| matches!(t.tok, Tok::Str(_))) else { break };
        at += n + 1;
        rest = tokens[at - 1].span.end;
    }
    let (imports, body) = code.split_at(rest);
    // `std` does not need one, and an unused module costs nothing
    let std = if tokens[..at].iter().any(|t| word(&t.tok, "std")) { "" } else { "import * as std from \"fogu:std\"\n" };
    let body = if print { format!("print({body})") } else { body.to_string() };
    format!("{std}{imports}\nfn main() {{\n{body}\n}}\n")
}

#[cfg(test)]
mod unit_tests {
    #[test]
    fn arguments_for_cmd() {
        for (text, expected) in [
            ("abc", "abc"),
            ("a b", "\"a b\""),
            ("", "\"\""),
            ("c\"d", "\"c\\\"d\""),
            ("a b\\", "\"a b\\\\\""),
            ("a&b", "\"a&b\""),
            ("\"&calc", "\"\\\"^&calc\""),
        ] {
            assert_eq!(super::quoted_for_cmd(text), expected, "{text}");
        }
    }
}
