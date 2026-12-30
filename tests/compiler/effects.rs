//! `fogu check --effects`: what each function and each package may use. What is not certain is there with a `?`.

use super::*;
use fogu::frontend::{effects, modules::Start};

fn report(src: &str, start: Start) -> String {
    effects(src, "t.fg", start).unwrap_or_else(|e| panic!("should be accepted: {e}\n{src}")).0.text()
}

/// The lines of what has this name in the report.
fn part<'a>(report: &'a str, name: &str) -> Vec<&'a str> {
    let is = |l: &str| l == name || l.strip_prefix(name).is_some_and(|rest| rest.starts_with('('));
    let lines: Vec<&str> = report.lines().skip_while(|l| !is(l)).skip(1).take_while(|l| l.starts_with("    ")).collect();
    assert!(!lines.is_empty(), "no '{name}' in\n{report}");
    lines
}

/// The capabilities of what has this name in the report, in a line; `errors` are apart.
fn uses(report: &str, name: &str) -> String {
    let word = |l: &&str| l[4..].split_whitespace().next().filter(|w| !["errors", "and", "not"].contains(w)).map(str::to_string);
    let words: Vec<String> = part(report, name).iter().map_while(word).collect();
    words.join(" ")
}

const IMPORTS: &str = "import * as fs from \"fogu:fs\"\nimport * as time from \"fogu:time\"\nimport * as math from \"fogu:math\"\n";

/// Each case: the program, and what some of its functions use.
fn finds(cases: &[(&str, &[(&str, &str)])]) {
    for (src, expected) in cases {
        let text = report(&format!("{IMPORTS}{src}"), Start::Main);
        for (name, what) in *expected {
            assert_eq!(uses(&text, name), *what, "{name} in\n{src}\n{text}");
        }
    }
}

#[test]
fn each_capability() {
    for (module, call, what) in [
        ("fs", "print(m.exists(\"a\"))", "files"),
        ("net/tcp", "const s, e = m.connect(\"127.0.0.1:1\") if e { print(e) return } s.close()", "network clock"),
        ("process", "const r, e = m.run(\"true\", []) if e { print(e) return } print(r.code)", "files processes environment clock"),
        ("process", "print(m.env(\"HOME\"))", "environment"),
        ("time", "print(m.now())", "clock"),
        ("time", "m.sleep(1)", "clock"),
        ("math", "print(m.random())", "randomness"),
        ("crypto", "print(m.uuid())", "randomness"),
        ("json", "print(m.stringify([1]))", "nothing"),
    ] {
        let text = report(&format!("import * as m from \"fogu:{module}\"\nfn f() {{ {call} }}\nfn main() {{ f() }}"), Start::Main);
        assert_eq!(uses(&text, "f"), what, "{module}\n{text}");
        assert_eq!(uses(&text, "main").replace("environment ", ""), what.replace("environment ", ""), "{module}\n{text}");
    }
    finds(&[
        ("fn f(p: *int): int { unsafe { return *p } } fn main() { let n = 1 unsafe { print(f(&n)) } }", &[("f", "unsafe"), ("main", "unsafe")]),
        // a C function may do everything
        (
            "extern fn labs(n: int): int\nfn f(): int { unsafe { return labs(-1) } } fn main() { print(f()) }",
            &[("f", "files? network? processes? environment? clock? randomness? foreign unsafe")],
        ),
        ("fn f(n: int): int { return n + 1 } fn main() { print(f(1)) }", &[("f", "nothing"), ("main", "nothing"), ("== all of this program", "nothing")]),
    ]);
}

#[test]
fn through_what_it_calls() {
    finds(&[
        ("fn a() { print(fs.exists(\"a\")) } fn b() { a() } fn c() { b() } fn other() { } fn main() { c() other() }", &[("c", "files"), ("other", "nothing"), ("main", "files")]),
        // two that call each other
        ("fn a(n: int) { if n > 0 { b(n - 1) } } fn b(n: int) { print(time.now()) a(n) } fn main() { a(2) }", &[("a", "clock"), ("b", "clock")]),
        // a task, as a statement and with its result
        ("fn a(): int { return time.now() } fn b() { fg a() } fn c() { const t = fg a() print(<-t) } fn main() { b() c() }", &[("b", "clock"), ("c", "clock")]),
        ("fn a() { print(time.now()) } fn b() { defer a() print(1) } fn main() { b() }", &[("b", "clock")]),
        // methods and constructors, also those of a field with a default value
        (
            "struct A { n: int = 0 new() { self.n = time.now() } save() { print(fs.exists(\"a\")) } }
             struct B { a: A = new A() }
             fn f() { const a = new A() print(a.n) } fn g(a: &A) { a.save() } fn h() { const b = new B() print(b.a.n) }
             fn main() { f() h() const a = new A() g(&a) }",
            &[("f", "clock"), ("g", "files"), ("h", "clock"), ("main", "files clock")],
        ),
        // the top level runs when the program starts
        ("const at = time.now()\nfn f(): int { return at } fn main() { print(f()) }", &[("f", "nothing"), ("main", "clock")]),
        // the default value of a parameter
        ("fn f(n: int = time.now()): int { return n } fn g() { print(f(1)) } fn h() { print(f()) } fn main() { g() h() }", &[("g", "nothing"), ("h", "clock")]),
        // what a struct has from another, and a worker
        ("struct A { n: int = 0 look() { print(fs.exists(\"a\")) } } struct B { embed A } fn f() { const b = new B() b.look() } fn main() { f() }", &[("f", "files")]),
        ("import * as sync from \"fogu:sync\"\nfn work(n: int): int { return n + time.now() } fn f() { const w = sync.Worker(work) const r, e = w.call(1) if e { return } print(r) w.close() } fn main() { f() }", &[("f", "clock")]),
        // inside a block that gives a value, a condition, a select
        (
            "fn f(b: bool): int { const x = if b { fs.exists(\"a\") ? 1 : 2 } else { 3 } return x }
             fn g(c: chan<int>) { select { case v = <-c: print(v) case <-timeout(5): print(0) } }
             fn main() { print(f(true)) const c = chan<int>(1) c <- 1 g(c) }",
            &[("f", "files"), ("g", "clock")],
        ),
    ]);
}

#[test]
fn values_that_are_functions() {
    finds(&[
        // who gives the function is who uses what it does, and this is certain
        (
            "fn apply(f: fn(int): int): int { return f(1) }
             fn a() { print(apply((x) => x + 1)) } fn b() { print(apply(fn(x) { return x + time.now() })) } fn c() { const f = fn(x: int): int { return x + time.now() } print(apply(f)) }
             fn main() { a() b() c() }",
            &[("apply", "clock?"), ("a", "nothing"), ("b", "clock"), ("c", "clock")],
        ),
        // through two functions, and kept by another
        (
            "fn inner(f: fn(): int): int { return f() } fn outer(f: fn(): int): int { return inner(f) }
             fn twice(f: fn(): int): fn(): int { return () => f() + f() }
             fn a() { print(outer(() => time.now())) } fn b() { print(outer(() => 1)) } fn c() { const g = twice(() => time.now()) print(g()) }
             fn main() { a() b() c() }",
            &[("a", "clock"), ("b", "nothing"), ("c", "clock?")],
        ),
        // the methods of a list
        ("fn a(l: list<int>) { print(l.map((x) => x + 1)) } fn b(l: list<int>) { print(l.map((x) => x + time.now())) } fn main() { a([1]) b([1]) }", &[("a", "nothing"), ("b", "clock")]),
        // a parameter that changes is not what was given
        (
            "fn f(g: fn(): int, h: fn(): int): int { let k = g if h() > 0 { k = h } return k() } fn a() { print(f(() => 1, () => time.now())) } fn main() { a() }",
            &[("a", "clock")],
        ),
        // from a list, a map, a field, a channel, a variable of the module, and a result: it may be any with the same type
        ("fn f(l: list<fn(): int>) { for g in l { print(g()) } } fn main() { f([() => 1, () => time.now()]) }", &[("f", "clock?")]),
        ("fn f(m: &map<str, fn(): int>) { const g = m[\"a\"] if g != nil { print(g()) } } fn main() { const m = {a: () => time.now()} f(&m) }", &[("f", "clock?")]),
        ("struct A { f: fn(): int = () => 1 } fn f(a: &A) { print(a.f()) } fn main() { let a = new A() a.f = () => time.now() f(&a) }", &[("f", "clock?")]),
        ("fn f(c: chan<fn(): int>) { const g = <-c if g != nil { print(g()) } } fn main() { const c = chan<fn(): int>(1) c <- () => time.now() f(c) }", &[("f", "clock?")]),
        ("const g = () => time.now()\nfn f() { print(g()) } fn main() { f() }", &[("f", "clock?")]),
        // another type: it cannot be this one
        ("fn f(l: list<fn(): int>) { for g in l { print(g()) } } fn main() { f([() => 1]) const h = (x: str) => fs.exists(x) print(h(\"a\")) }", &[("f", "nothing"), ("main", "files")]),
        // a task of a value
        ("fn f(l: list<fn(): int>) { for g in l { fg g() } } fn main() { f([() => time.now()]) }", &[("f", "clock?")]),
    ]);
}

#[test]
fn an_any_may_be_everything_that_is_in_one() {
    finds(&[
        ("fn f(x: any) { print(x()) } fn main() { f(() => time.now()) f(() => 1) }", &[("f", "clock?")]),
        ("struct A { n: int = 0 go(): int { return time.now() } } fn f(x: any) { print(x.go()) } fn main() { f(new A()) }", &[("f", "clock?")]),
        ("fn f(x: any) { print(x.go()) } fn main() { f({go: () => time.now()}) }", &[("f", "clock?")]),
        // out of the `any` with its type
        ("fn g(h: fn(): int) { print(h()) } fn f(x: any) { const h: fn(): int = x g(h) } fn main() { f(() => time.now()) }", &[("f", "clock?")]),
    ]);
}

#[test]
fn what_c_can_call() {
    let src = "extern fn atexit(f: fn()): i32\nfn bye() { print(1) } fn f() { unsafe { print(atexit(bye)) } } fn main() { f() }";
    let text = report(&format!("{IMPORTS}{src}"), Start::Main);
    assert_eq!(uses(&text, "f"), "files? network? processes? environment? clock? randomness? foreign unsafe");
    assert!(text.contains("    foreign      f > atexit\n") && text.contains("    files?       f > atexit > unknown\n"), "{text}");
}

#[test]
fn a_library_is_called_by_anyone() {
    let src = format!("{IMPORTS}export fn apply(f: fn(int): int): int {{ return f(1) }}\nexport fn save(p: str) {{ print(fs.exists(p)) }}\nexport fn plain(): int {{ return apply((x) => x) }}\nexport fn loose(x) {{ return x }}");
    let text = report(&src, Start::Library);
    assert_eq!(uses(&text, "apply"), "files? network? processes? environment? clock? randomness? foreign? unsafe?");
    assert_eq!(uses(&text, "save"), "files");
    assert_eq!(uses(&text, "plain"), "nothing");
    assert_eq!(uses(&text, "== all of this program"), "files");
    assert!(text.contains("and all that the functions that it receives use"), "{text}");
    assert!(text.contains("not looked at (nothing calls them, and they have parameters without types): loose\n"), "{text}");
}

#[test]
fn the_chain_and_the_errors() {
    let src = "fn a(p: str): (int, error) { if p == \"\" { return nil, error(\"no name\", \"E_NAME\") } if p == \"b\" { return nil, error(`bad ${p}!`) } return 1, nil }
fn b(p: str): (int, error) { print(fs.exists(p)) return a(p)?, nil }
fn c(): int { const n, e = b(\"\") if e { return 0 } return n }
fn main() { print(c()) }";
    let text = report(&format!("{IMPORTS}{src}"), Start::Main);
    assert!(text.contains("    files        c > b > fogu:fs.exists > fogu:fs."), "{text}");
    let b = part(&text, "b").join("\n");
    assert!(b.contains("\"no name\" [E_NAME] at t.fg:4") && b.contains("\"bad ...!\" at t.fg:4"), "{text}");
    // `c` gives none
    assert!(!part(&text, "c").iter().any(|l| l.contains("errors")), "{text}");
}

#[test]
fn packages_and_options() {
    let dir = Scratch::new("effects");
    for folder in ["app", "greet"] {
        std::fs::create_dir_all(dir.path(folder)).unwrap();
    }
    dir.write("greet/fogu.json", "{ \"name\": \"greet\", \"entry\": \"lib.fg\" }");
    dir.write("greet/lib.fg", "import * as fs from \"fogu:fs\"\nimport * as time from \"fogu:time\"\nconst START = time.now()\nexport fn hello(f: fn(str)) { f(\"hi\") }\nexport fn save() { print(fs.exists(\"a\"), START) }\nexport fn loose(x) { return x }\n");
    dir.write("app/fogu.json", "{ \"name\": \"app\", \"entry\": \"main.fg\", \"dependencies\": { \"greet\": \"link:../greet\" } }");
    dir.write("app/main.fg", "import { hello } from \"greet\"\nimport * as math from \"fogu:math\"\nfn main() { hello((s) => print(s, math.random())) }\n");
    let at = |args: &[&str]| Command::new(fogu::driver::canonicalize(Path::new(FOGU)).unwrap()).args(args).current_dir(dir.path("app")).output().unwrap();
    let o = at(&["install"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let o = at(&["check", "--effects"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let text = stdout(&o);
    // the program calls nothing that uses files, but the top level of the package runs
    assert_eq!(uses(&text, "main"), "clock randomness", "{text}");
    assert_eq!(uses(&text, "== all of this program"), "clock randomness", "{text}");
    assert_eq!(uses(&text, "== package greet"), "files clock", "{text}");
    let package = text.split("== package greet").nth(1).unwrap();
    assert!(package.contains("top level of lib.fg > fogu:time.now > fogu_time_now"), "{text}");
    assert!(package.contains("and all that the functions that it receives use") && package.contains("): loose"), "{text}");

    let json = stdout(&at(&["check", "--effects", "--json"]));
    assert_eq!(json.lines().count(), 1, "{json}");
    assert!(json.contains("\"name\":\"main\",\"place\":\"\"") && json.contains("{\"name\":\"greet\",\"uses\":[{\"capability\":\"files\",\"certain\":true,\"chain\":[\"save\","), "{json}");
    assert!(json.contains("\"receives\":true,\"unseen\":[\"loose\"]"), "{json}");
    dir.write("app/main.fg", "fn main() { print(1 + true) }\n");
    let o = at(&["check", "--effects", "--json"]);
    assert!(o.status.code() == Some(1) && stdout(&o).starts_with("{\"file\":\"main.fg\",\"line\":1,"), "{}", stdout(&o));
    assert!(stderr(&at(&["run", "--effects", "main.fg"])).contains("`--effects` is only for `fogu check`"));

    // C that nothing calls runs too, before `main`
    dir.write("app/main.fg", "fn main() { print(1) }\n");
    dir.write("app/fogu.json", "{ \"name\": \"app\", \"entry\": \"main.fg\", \"link\": { \"z\": \"system\" } }");
    let text = stdout(&at(&["check", "--effects"]));
    assert!(uses(&text, "main").starts_with("files? network?") && text.contains("main > the libraries of \"link\" > unknown"), "{text}");
}

/// The programs of the repository: none makes it fail, and the examples say what they are.
#[test]
fn the_examples() {
    for (name, what) in [("hello.fg", "nothing"), ("extern_c.fg", "files? network? processes? environment? clock? randomness? foreign unsafe"), ("https.fg", "files network environment clock randomness")] {
        let o = fogu("check", &["--effects"], &root().join("examples").join(name));
        assert!(o.status.success(), "{}", stderr(&o));
        assert_eq!(uses(&stdout(&o).replace("? ", " ").replace("? ", " "), "main").replace('?', ""), what.replace('?', ""), "{name}");
    }
}
