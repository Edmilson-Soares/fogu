//! The examples and the bench programs in every configuration, and the command line.

use super::*;
use std::env::consts::EXE_SUFFIX;

/// Small N for the programs in `bench/programs`: the tests do not measure performance.
const SMALL_N: [(&str, &str); 6] = [
    ("collatz", "2000"),
    ("primes", "5000"),
    ("gcd_sum", "60"),
    ("state_machine", "2000"),
    ("redundancy", "2000"),
    ("nested_sum", "25"),
];

struct Program {
    name: String,
    src: String,
    /// From the `// expect-out:` and `// expect-exit:` comments of the examples.
    expected: Option<(String, i32)>,
}

fn programs() -> Vec<Program> {
    let mut all: Vec<Program> = std::fs::read_dir(root().join("examples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "fg"))
        .map(|p| {
            let src = std::fs::read_to_string(&p).unwrap();
            let header = |key: &str| -> Vec<String> {
                let start = format!("// {key}: ");
                src.lines().filter_map(|l| l.strip_prefix(&start)).map(str::to_string).collect()
            };
            let out: String = header("expect-out").iter().map(|l| format!("{l}\n")).collect();
            let exit = header("expect-exit").first().map_or(0, |e| e.trim().parse().unwrap());
            let name = format!("example_{}", p.file_stem().unwrap().to_string_lossy());
            assert!(!out.is_empty(), "{name} has no `// expect-out:`");
            Program { name, expected: Some((out, exit)), src }
        })
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    assert!(all.len() >= 15, "{} examples", all.len());
    for (name, n) in SMALL_N {
        let src = std::fs::read_to_string(root().join(format!("bench/programs/{name}.fg"))).unwrap();
        assert!(src.contains("@N@"), "{name}");
        all.push(Program { name: format!("bench_{name}"), src: src.replace("@N@", n), expected: None });
    }
    all
}

#[test]
fn programs_give_the_expected_result_in_every_configuration() {
    let dir = Scratch::new("programs");
    let mut native = Native::new("programs");
    let mut runs = Vec::new();
    for p in programs() {
        let file = dir.write(&format!("{}.fg", p.name), &p.src);
        // the programs without a declared result are compared with the first configuration, without passes
        let mut expected = p.expected;
        for c in &CONFIGS {
            let o = fogu("jit", c.flags, &file);
            let got = (stdout(&o), o.status.code().unwrap());
            let expected = expected.get_or_insert_with(|| {
                assert!(got.1 == 0 && !got.0.is_empty(), "{}: {}", p.name, stderr(&o));
                got.clone()
            });
            assert_eq!(&got, expected, "{}: jit {:?}\n{}", p.name, c.flags, stderr(&o));
            runs.push((native.add(&p.src, c), format!("{}: native {:?}", p.name, c.flags), expected.clone()));
        }
    }
    let exe = native.link();
    for (n, what, expected) in runs {
        let o = exe.run(n);
        assert_eq!((stdout(&o), o.status.code().unwrap()), expected, "{what}\n{}", stderr(&o));
    }
}

#[test]
fn every_program_emits_ir_and_objects() {
    let dir = Scratch::new("emit");
    for p in programs() {
        let m = compile(&p.src, &Passes::default());
        assert!(m.to_string().contains("main"), "{}", p.name);
        assert!(fogu::driver::llvm_ir_text(&m, 0).unwrap().contains("define "), "{}", p.name);
        for level in [0, 3] {
            let object = dir.path(&format!("{}_{level}.o", p.name));
            fogu::driver::with_llvm(&m, level, |m, machine| fogu::codegen::llvm::write_object(m, machine, &object))
                .unwrap_or_else(|e| panic!("{} -O{level}: {e}", p.name));
            assert!(std::fs::metadata(&object).unwrap().len() > 0, "{} -O{level}", p.name);
        }
    }
}

// -------------------------------------------------------------- command line

/// `fogu <args>`.
fn cli(args: &[&str]) -> Output {
    Command::new(FOGU).args(args).output().unwrap()
}

pub fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or_else(|| panic!("ended by a signal: {o:?}"))
}

const COUNT: &str = "fn double(x: int): int { return x * 2 }

fn main() {
    let i = 0
    loop {
        i += 1
        if i == 6 { break }
    }
    print(double(i))
}
";

const FAILS: &str = "fn main() {
    let zero = 0
    print(\"before\")
    print(1 / zero)
}
";

#[test]
fn version_and_help() {
    for flag in ["--version", "-V"] {
        let o = cli(&[flag]);
        assert_eq!(code(&o), 0);
        let version = stdout(&o);
        let number = version.trim_end().strip_prefix("fogu ").unwrap_or_else(|| panic!("{version}"));
        assert!(number.starts_with(|c: char| c.is_ascii_digit()) && number.contains('.'), "{version}");
    }
    for args in [&["--help"][..], &["-h"], &[]] {
        let o = cli(args);
        assert_eq!(code(&o), 0);
        for word in ["USAGE", "fogu check", "fogu build", "fogu run", "fogu build run", "fogu jit", "--emit", "--gvn"] {
            assert!(stdout(&o).contains(word), "{args:?}: {word}");
        }
    }
}

#[test]
fn check_and_jit() {
    let dir = Scratch::new("cli_jit");
    let ok = dir.write("ok.fg", COUNT);
    let o = fogu("check", &[], &ok);
    assert_eq!(code(&o), 0);
    assert!(stdout(&o).is_empty() && stderr(&o).contains("ok: 1 function(s) checked"), "{}", stderr(&o));
    let o = fogu("jit", &[], &ok);
    assert_eq!((stdout(&o).as_str(), code(&o)), ("12\n", 0));
    // `check` does not run the program
    let fails = dir.write("fails.fg", FAILS);
    let o = fogu("check", &[], &fails);
    assert!(code(&o) == 0 && stdout(&o).is_empty(), "{}", stderr(&o));
    assert_result(&fogu("jit", &[], &fails), "before\n", Some("division by zero"), || "jit".into());
}

/// In memory: it needs no C compiler and leaves no file.
#[test]
fn run_is_the_jit() {
    let dir = Scratch::new("run_is_the_jit");
    let ok = dir.write("ok.fg", "import * as process from \"fogu:process\"\nfn main() { for a in process.args { print(a) } }\n");
    let ok = ok.to_str().unwrap();
    for (args, expected) in [(&["run", ok, "--", "a", "run"][..], "a\nrun\n"), (&[ok, "--", "b"], "b\n"), (&[ok], "")] {
        let o = Command::new(FOGU).args(args).env("FOGU_CC", "/nonexistent/cc").env("PATH", "").output().unwrap();
        assert_result(&o, expected, None, || format!("{args:?}"));
        assert!(o.stderr.is_empty(), "{args:?}: {}", stderr(&o));
    }
    assert_eq!(std::fs::read_dir(dir.path(".")).unwrap().count(), 1);
    // and the same arguments for the executable, which stays only with `-o`
    let out = dir.path(&format!("app{EXE_SUFFIX}"));
    for args in [&["build", "run", ok, "--", "a", "b"][..], &["build", "run", ok, "-o", out.to_str().unwrap(), "--", "a", "b"]] {
        assert!(!out.exists());
        assert_result(&cli(args), "a\nb\n", None, || format!("{args:?}"));
    }
    assert!(out.exists());
}

/// The short forms, as in Fogu 0.8.
#[test]
fn programs_run_without_a_command() {
    let dir = Scratch::new("cli_short");
    let args = "import * as process from \"fogu:process\"\nfn main() { print(add(1, 2)) for a in process.args { print(a) } }\n";
    let app = dir.write("app.fg", &format!("#!/usr/bin/env fogu\nimport {{ add }} from \"./add.fg\"\nimport * as again from \"./add\"\n{args}"));
    dir.write("add.fg", "export fn add(a: int, b: int): int { return a + b }\n");
    let app = app.to_str().unwrap();
    for (args, expected) in [
        (&[app, "a", "-O2"][..], "3\na\n-O2\n"),
        (&["run", "-O2", app, "a", "b"], "3\na\nb\n"),
        (&["run", app, "--", "-x"], "3\n-x\n"),
        (&["-p", "1 + 2"], "3\n"),
        (&["-p", "std.math.sqrt(9.0)"], "3.0\n"),
        (&["-e", "for a in std.io.process.args { print(a) }", "x", "-y"], "x\n-y\n"),
        (&["-e", "import { sqrt } from \"fogu:math\" let x = sqrt(4.0) print(x)"], "2.0\n"),
        (&["-e", "fn f(): int { return 5 } fn main() { print(f()) }"], "5\n"),
    ] {
        assert_result(&cli(args), expected, None, || format!("{args:?}"));
    }
    for (args, code_, message) in [
        (&["check", app, "more"][..], 2, "unexpected argument `more`"),
        (&["-e"], 2, "`-e` needs the code"),
        (&["-p", "missing"], 1, "undefined variable 'missing'"),
        (&["run", dir.path(".").to_str().unwrap()], 2, "is not a project"),
    ] {
        let o = cli(args);
        assert!(code(&o) == code_ && stderr(&o).contains(message), "{args:?}: {}", stderr(&o));
    }
}

#[test]
fn build_and_run_give_native_programs() {
    let dir = Scratch::new("cli_native");
    let ok = dir.write("ok.fg", COUNT);
    let o = fogu("build run", &[], &ok);
    assert_eq!((stdout(&o).as_str(), code(&o)), ("12\n", 0), "{}", stderr(&o));
    assert!(o.stderr.is_empty(), "{}", stderr(&o));
    // the exit code and the messages of the program are those of `fogu build run`
    let fails = dir.write("fails.fg", FAILS);
    assert_result(&fogu("build run", &["-O2"], &fails), "before\n", Some("division by zero"), || "build run".into());
    // without `-o`, the executable is next to the source and nothing else is left there
    let o = fogu("build", &[], &ok);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_result(&Command::new(dir.path("ok")).output().unwrap(), "12\n", None, || "build".into());
    let named = dir.path("named");
    let o = fogu("build", &["-O3", "-o", named.to_str().unwrap()], &fails);
    assert!(code(&o) == 0 && stderr(&o).contains("wrote"), "{}", stderr(&o));
    assert_result(&Command::new(&named).output().unwrap(), "before\n", Some("division by zero"), || "build -o".into());
    let mut files: Vec<String> = std::fs::read_dir(dir.path("."))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    files.sort();
    let mut expected = ["fails.fg", "ok.fg", &format!("named{EXE_SUFFIX}"), &format!("ok{EXE_SUFFIX}")].map(String::from);
    expected.sort();
    assert_eq!(files, expected);
}

#[test]
fn emit_writes_each_phase() {
    let dir = Scratch::new("cli_emit");
    let f = dir.write("p.fg", COUNT);
    for (what, has) in [
        ("tokens", &["Ident(", "\"double\"", "Punct("][..]),
        ("ast", &["Program", "Loop", "Break", "\"double\""][..]),
        ("fogu-ir", &["double$", "ret"][..]),
        ("llvm-ir", &["define ", "i32 @main()"][..]),
    ] {
        let o = fogu("build", &["--emit", what], &f);
        assert_eq!(code(&o), 0, "{what}: {}", stderr(&o));
        for text in has {
            assert!(stdout(&o).contains(text), "{what}: `{text}`\n{}", stdout(&o));
        }
        // with `-o`, the same text goes to a file
        let out = dir.path(&format!("{what}.txt"));
        let to_file = fogu("build", &["--emit", what, "-o", out.to_str().unwrap()], &f);
        assert!(code(&to_file) == 0 && to_file.stdout.is_empty(), "{what}");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), stdout(&o), "{what}");
    }
    // the passes are visible in the IR: variables in memory without them, phis with them
    let slots = stdout(&fogu("build", &["--emit", "fogu-ir", "--no-opt"], &f));
    let ssa = stdout(&fogu("build", &["--emit", "fogu-ir"], &f));
    assert!(slots.contains("slot") && !slots.contains("phi"), "{slots}");
    assert!(ssa.contains("phi") && !ssa.contains("slot"), "{ssa}");
    for (what, extension) in [("asm", "s"), ("obj", "o")] {
        for level in ["-O0", "-O1", "-O2", "-O3"] {
            let o = fogu("build", &["--emit", what, level], &f);
            assert_eq!(code(&o), 0, "{what} {level}: {}", stderr(&o));
            let out = dir.path(&format!("p.{extension}"));
            assert!(std::fs::metadata(&out).unwrap().len() > 0, "{what} {level}");
            std::fs::remove_file(out).unwrap();
        }
    }
    // tokens and AST do not depend on the program being correct, only on what comes before
    let wrong = dir.write("wrong.fg", "fn main() { let a = nothing }");
    assert_eq!(code(&fogu("build", &["--emit", "ast"], &wrong)), 0);
    assert_eq!(code(&fogu("build", &["--emit", "fogu-ir"], &wrong)), 1);
    let broken = dir.write("broken.fg", "fn main( {");
    assert_eq!(code(&fogu("build", &["--emit", "tokens"], &broken)), 0);
    assert_eq!(code(&fogu("build", &["--emit", "ast"], &broken)), 1);
}

#[test]
fn stats_go_to_stderr() {
    let dir = Scratch::new("cli_stats");
    let f = dir.write("p.fg", COUNT);
    let o = fogu("jit", &["--stats", "--gvn", "--sccp"], &f);
    assert_eq!((stdout(&o).as_str(), code(&o)), ("12\n", 0));
    for text in ["fogu-ir lowered", "fogu-opt passes", "ssa (mem2reg)", "sccp", "gvn", "fogu-ir final", "llvm-ir -O0", "time (ms)"] {
        assert!(stderr(&o).contains(text), "{text}\n{}", stderr(&o));
    }
}

#[test]
fn errors_in_the_program_have_exit_code_1_and_a_position() {
    let dir = Scratch::new("cli_errors");
    for (name, src, message, at) in [
        ("lexer", "fn main() {\n    print(\"a)\n}\n", "unterminated string", "2:11"),
        ("parser", "fn main() {\n    let = 1\n}\n", "expected a name", "2:9"),
        ("check", "fn main() {\n    const k = 1\n    k += 1\n}\n", "cannot assign to the constant 'k'", "3:5"),
        ("type", "fn main() {\n    const é = 1 const b: bool = é\n}\n", "type mismatch: expected bool, got int", "2:33"),
    ] {
        let f = dir.write(&format!("{name}.fg"), src);
        for cmd in ["check", "build", "build run", "run", "jit"] {
            let o = fogu(cmd, &[], &f);
            let e = stderr(&o);
            assert_eq!(code(&o), 1, "{cmd} {name}: {e}");
            assert!(o.stdout.is_empty(), "{cmd} {name}");
            assert!(e.starts_with(&format!("error: {message}")), "{cmd} {name}: {e}");
            assert!(e.contains(&format!("{}:{at}\n", f.display())), "{cmd} {name}: {e}");
            assert!(e.contains("aborting due to 1 error"), "{cmd} {name}: {e}");
        }
        assert!(!dir.path(name).exists(), "no executable is written");
    }
    for cmd in ["check", "run"] {
        let o = cli(&[cmd, "/nonexistent/x.fg"]);
        assert_eq!(code(&o), 1);
        assert!(stderr(&o).contains("/nonexistent/x.fg"), "{}", stderr(&o));
    }
}

#[test]
fn invalid_options_and_combinations() {
    let dir = Scratch::new("cli_options");
    let file = dir.write("p.fg", COUNT);
    let f = file.to_str().unwrap();
    // usage errors: code 2, and the options are shown
    for (args, message) in [
        (&["jit", "--no-opt", "--fogu-opt", f][..], "contradictory pass options"),
        (&["jit", "--no-ssa", "--ssa", f][..], "contradictory pass options"),
        (&["jit", "--bogus", f][..], "unknown option `--bogus`"),
        (&["jit", "--v04", f][..], "unknown option `--v04`"),
        (&["jit", "-O4", f][..], "unknown option `-O4`"),
        (&["jit"][..], "missing input file"),
        (&["dance", f][..], "unknown command `dance`"),
        (&["jit", f, "-o"][..], "`-o` needs a path"),
        (&["jit", f, "--emit"][..], "`--emit` needs a value"),
        (&["run", f, "-o", "x"][..], "`fogu run` writes no file"),
        (&["build", "run", "--target", "linux-x86_64", f][..], "`--target` is only for `fogu build`"),
        (&["build", f, "--", "a"][..], "unknown option `--`"),
    ] {
        let o = cli(args);
        assert_eq!(code(&o), 2, "{args:?}");
        assert!(stderr(&o).contains(message) && stderr(&o).contains("USAGE"), "{args:?}: {}", stderr(&o));
        assert!(o.stdout.is_empty(), "{args:?}");
    }
    for (args, message) in [
        (&["jit", "--no-ssa", "--gvn", f][..], "`--gvn` and `--sccp` require SSA"),
        (&["jit", "--no-opt", "--sccp", f][..], "`--gvn` and `--sccp` require SSA"),
        (&["build", "--emit", "poem", f][..], "unsupported combination: `build` with `--emit poem`"),
    ] {
        let o = cli(args);
        assert_eq!(code(&o), 1, "{args:?}");
        assert!(stderr(&o).contains(message), "{args:?}: {}", stderr(&o));
        assert!(o.stdout.is_empty(), "{args:?}");
    }
    // the order does not matter, and SSA does not need the optimiser
    for args in [&["jit", f, "-O2"][..], &["jit", "-O2", f, "--gvn"], &["jit", "--no-opt", f, "--ssa", "--sccp"]] {
        let o = cli(args);
        assert_eq!((stdout(&o).as_str(), code(&o)), ("12\n", 0), "{args:?}: {}", stderr(&o));
    }
}
