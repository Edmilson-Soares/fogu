//! Whatever the text, the compiler answers with a program or with an error that can be shown: it never
//! panics, gets stuck or blames itself. The texts are mutations of the programs of the other tests.

use super::*;
use std::panic::{catch_unwind, AssertUnwindSafe};

const ALL: Passes = Passes { opt: true, ssa: true, gvn: true, sccp: true };

const PIECES: [&str; 64] = [
    "{", "}", "(", ")", "[", "]", ";", ",", ":", ".", "..", "->", "=>", "=", "+=", "-", "*", "**", "/", "%", "&&", "||", "!",
    "?", "??", "&", "&mut ", "<-", "<", ">", "`", "${", "'", "\"", "\\", "/*", "*/", "//", "\n", "á", "ç", "漢", "\u{FEFF}",
    "\0", "0x1", "1_0", "1.5", "10ms", "99999999999999999999", "fn ", "let ", "const ", "return ", "for ", "in ", "loop ", "fg ",
    "select ", "new ", "nil", "self", "struct ", "import ", "export ",
];

/// Words (letters, digits and `_`) and the characters between them.
fn words(src: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut in_word = false;
    for c in src.chars() {
        let word = c.is_alphanumeric() || c == '_';
        match all.last_mut() {
            Some(last) if word && in_word => last.push(c),
            _ => all.push(c.to_string()),
        }
        in_word = word;
    }
    all
}

/// One to three changes: characters (which the lexer and the parser refuse) or whole words (which often get
/// as far as the checks).
fn mutate(src: &str, rng: &mut Rng) -> String {
    let mut parts = if rng.one_in(2) { words(src) } else { src.chars().map(String::from).collect() };
    for _ in 0..1 + rng.below(3) {
        if parts.is_empty() {
            break;
        }
        let at = rng.below(parts.len());
        let other = rng.below(parts.len());
        match rng.below(16) {
            0..=2 => {
                parts.remove(at);
            }
            3..=5 => parts.insert(at, rng.pick(&PIECES).to_string()),
            6..=8 => parts.swap(at, other),
            9..=14 => parts[at] = parts[other].clone(),
            _ => parts.truncate(at),
        }
    }
    parts.concat()
}

/// Compiles and runs every pass; true if the program is accepted.
fn survives(src: &str, file: &str) -> bool {
    let compiled = catch_unwind(AssertUnwindSafe(|| {
        let (mut m, _) = fogu::frontend::compile(src, file)?;
        fogu::driver::run_passes(&mut m, &ALL).map(|_| ())
    }));
    match compiled.unwrap_or_else(|_| panic!("the compiler panicked:\n{src}")) {
        Ok(()) => true,
        Err(e) => {
            let shown = e.starts_with("error: ") && e.contains("--> ") && e.contains(" | ") && e.contains("aborting due to");
            assert!(shown, "{e}\n{src}");
            false
        }
    }
}

/// Every `.fg` below a folder, in a fixed order.
fn sources(dir: &Path) -> Vec<PathBuf> {
    let mut all = Vec::new();
    for e in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let p = e.unwrap().path();
        if p.is_dir() {
            all.extend(sources(&p));
        } else if p.extension().is_some_and(|x| x == "fg") {
            all.push(p);
        }
    }
    all.sort();
    all
}

#[test]
fn mutated_programs_never_panic_and_errors_are_always_shown() {
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    let mut files = sources(&root().join("examples"));
    for suite in ["m1", "m2", "m3", "m4"] {
        files.extend(sources(&root().join("tests").join(suite)));
    }
    assert!(files.len() > 200, "{}", files.len());
    let (mut accepted, mut rejected) = (0, 0);
    for f in files {
        let src = std::fs::read_to_string(&f).unwrap();
        for _ in 0..20 {
            if survives(&mutate(&src, &mut rng), "m.fg") {
                accepted += 1;
            } else {
                rejected += 1;
            }
        }
    }
    assert!(accepted > 100 && rejected > 2000, "the mutations are degenerate: {accepted} {rejected}");
}

#[test]
fn mutated_modules_never_panic_and_errors_are_always_shown() {
    let mut rng = Rng::new(0xC2B2_AE3D_27D4_EB4F);
    let m5 = root().join("tests/m5");
    let (mut accepted, mut rejected) = (0, 0);
    for main in sources(&m5).into_iter().filter(|p| p.ends_with("main.fg")) {
        let from = main.parent().unwrap();
        let dir = Scratch::new(&format!("robust_{}", from.file_name().unwrap().to_string_lossy()));
        // a copy of the program, with one file changed each time
        let files: Vec<(PathBuf, String)> = sources(from)
            .into_iter()
            .map(|p| (dir.path(p.strip_prefix(from).unwrap().to_str().unwrap()), std::fs::read_to_string(&p).unwrap()))
            .collect();
        for (to, text) in &files {
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, text).unwrap();
        }
        let entry = dir.path("main.fg");
        for _ in 0..40 {
            let (changed, text) = &files[rng.below(files.len())];
            std::fs::write(changed, mutate(text, &mut rng)).unwrap();
            if survives(&std::fs::read_to_string(&entry).unwrap(), entry.to_str().unwrap()) {
                accepted += 1;
            } else {
                rejected += 1;
            }
            std::fs::write(changed, text).unwrap();
        }
    }
    assert!(accepted > 10 && rejected > 300, "the mutations are degenerate: {accepted} {rejected}");
}

#[test]
fn incomplete_programs_are_errors() {
    // every prefix of a program with a bit of everything
    let src = "import { a } from \"./a\"\nextern fn abs(x: i32): i32\nstruct P {\n x: int = 1\n new(x) { self.x = x }\n fn f(): int { return self.x }\n}\n\
               fn g(l: list<int>, m: map<str, int>): (int, error) {\n for i, x in l { if x > 1 && i != 2 { return m[\"á\"], nil } }\n return 0, error(`n ${l.len() + 1}`)\n}\n\
               fn main() {\n let c = chan<int>(1)\n fg g([1], {a: 1})\n select { case v = <-c: print(v) case <-timeout(1ms): default: }\n const p = new P(-2 ** 2)\n print(p.f() ?? 3, true ? 1.5 : 2.0)\n}\n";
    for (at, _) in src.char_indices() {
        assert!(!survives(&src[..at], "p.fg"), "{}", &src[..at]);
    }
    for src in [
        "\n\n", ";;;", "{", "}", "(", "fn", "fn f", "fn f(", "fn f()", "fn f() {", "extern", "extern fn", "struct", "struct S",
        "struct S {", "struct S { x", "import", "import {", "export", "let", "if", "\"", "/*", "`", "`${", "`${`${", "'", "\\", "\0",
        "\u{FEFF}", "á", "fn main() { return", "fn main() { if a { } else", "fn main() { let", "fn main() { int(", "fn main() { f(1,",
        "fn main() { select { case", "fn main() { x.", "fn main() { x[", "fn main() { <-", "fn main() { fg", "fn main() { new",
        "fn main() { for", "fn main() { for i in", "fn main() { for i in 0..", "fn main() { a ?", "fn main() { a ? b :", "fn main() { &",
    ] {
        assert!(!survives(src, "p.fg"), "{src}");
    }
}

/// With the stack of the compiler's main thread, since the threads of the tests have a smaller one.
fn with_main_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(8 << 20).spawn(f).unwrap().join().unwrap();
}

#[test]
fn nesting_has_a_limit_instead_of_overflowing_the_stack() {
    with_main_stack(|| {
        let nested = |before: &str, middle: &str, after: &str, n: usize| format!("{}{middle}{}", before.repeat(n), after.repeat(n));
        for (before, middle, after) in [
            ("(", "1", ")"),
            ("[", "1", "]"),
            ("-", "1", ""),
            ("if a { ", "", "}"),
            ("loop { ", "", "break }"),
            ("{ ", "", "}"),
            ("if a { } else ", "{ }", ""),
        ] {
            let what = format!("{before}{middle}{after}");
            let expression = middle == "1";
            let program = |n: usize| {
                let text = nested(before, middle, after, n);
                if expression { format!("fn main() {{ print({text}) }}") } else { format!("fn main() {{ let a = true {text} }}") }
            };
            let accepted = match before {
                "[" => 80,
                _ => 150,
            };
            assert!(survives(&program(accepted), "p.fg"), "{what}");
            for n in [1000, 5000] {
                let e = fogu::frontend::compile(&program(n), "p.fg").unwrap_err();
                assert!(e.starts_with("error: program is nested too deeply"), "{what}: {}", e.lines().next().unwrap());
            }
        }
        // the types also nest
        let e = fogu::frontend::compile(&format!("fn f(x: {}int{}) {{ }}\nfn main() {{ }}", "list<".repeat(5000), ">".repeat(5000)), "p.fg");
        assert!(e.unwrap_err().starts_with("error: "));
    });
}

#[test]
fn long_expressions_have_a_limit_instead_of_overflowing_the_stack() {
    with_main_stack(|| {
        let sum = |n: usize| format!("fn main() {{ print(1{}) }}", " + 1".repeat(n));
        assert!(survives(&sum(1000), "p.fg"));
        for src in [sum(1001), sum(100_000)] {
            let e = fogu::frontend::compile(&src, "p.fg").unwrap_err();
            assert!(e.starts_with("error: expression is too long"), "{}", e.lines().next().unwrap());
        }
        // many statements and functions are not a problem
        let functions: String = (0..2000).map(|n| format!("fn f{n}() {{ }}\n")).collect();
        let long = format!("{functions}fn main() {{ {} }}", "print(1) ".repeat(2000));
        assert!(survives(&long, "p.fg"));
    });
}

#[test]
fn programs_may_have_many_functions() {
    with_main_stack(|| {
        let chain = |n: usize| {
            let calls: String = (0..n).map(|i| format!("fn f{i}(x: int): int {{ return f{}(x) + 1 }}\n", i + 1)).collect();
            format!("{calls}fn f{n}(x: int): int {{ return x }}\nfn main() {{ print(f0(1)) }}")
        };
        assert!(survives(&chain(900), "p.fg"));
        let e = fogu::frontend::compile(&chain(1100), "p.fg").unwrap_err();
        assert!(e.starts_with("error: more than 1000 functions call each other in a row"), "{e}");
        let many: String = (0..3000).map(|i| format!("fn f{i}(x: int): int {{ return x }}\n")).collect();
        assert!(survives(&format!("{many}fn main() {{ print(f0(1)) }}"), "p.fg"));
        // without types, the same function may need another instance for ever
        let e = fogu::frontend::compile("fn f(x, n: int) { if n > 0 { f((a: int) => x, n - 1) } }\nfn main() { f(1, 3) }", "p.fg");
        assert!(e.unwrap_err().starts_with("error: "));
    });
}

/// Each of these took minutes when the work doubled with every level.
#[test]
fn the_cost_does_not_double_with_each_level() {
    let start = std::time::Instant::now();
    for src in [
        format!("fn main() {{ {}print(1) {} }}", "for i in 0..2 { ".repeat(40), "}".repeat(40)),
        format!("fn main() {{ let a = \"x\" + \"y\" {}a = \"b\" + \"c\" break {} }}", "loop { ".repeat(100), "}".repeat(100)),
        format!("fn s(): (int, error) {{ return 1, nil }}\nfn main() {{ print({}) }}", vec!["s()?"; 60].join(" - ")),
        format!("fn b() {{ return true }}\nfn main() {{ print({}1{}) }}", "b() ? ".repeat(60), " : 2".repeat(60)),
    ] {
        fogu::frontend::compile(&src, "p.fg").unwrap();
    }
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn long_expressions_inside_parentheses_fit_in_the_stack() {
    let n = 50;
    let src = format!("fn main() {{ print({}1{}) }}", "(".repeat(n), format!("{})", " + 1".repeat(1000)).repeat(n));
    with_main_stack(move || {
        fogu::frontend::compile(&src, "p.fg").unwrap();
    });
    let src = format!("fn main() {{ print({}1{}) }}", "`${".repeat(20_000), "}`".repeat(20_000));
    assert!(fogu::frontend::compile(&src, "p.fg").unwrap_err().contains("strings are nested too deeply"));
}
