//! Which programs have the collector of cycles (docs/COLLECTOR.md): those that may put, inside what an `any` or a
//! closure has, an `any` that was there before. In all of them nothing is left at the end, and the executables of the
//! others do not have one function of the collector.

use super::*;

/// The programs that may make a cycle. Most of these do, 50 times.
const WITH: &[(&str, &str)] = &[
    ("a map in itself", "fn turn(i: int) { let a: any = { i: i }\n a.me = a }"),
    ("by index", "fn turn(i: int) { let a: any = { i: i }\n let k = \"k\" + str(i)\n a[k] = a }"),
    ("by `set`", "fn turn(i: int) { let a: any = { i: i }\n a.set(\"me\", a) }"),
    ("by `setText`", "fn turn(i: int) { let a: any = { i: i }\n a.setText(\"me\", a) }"),
    ("a list in itself", "fn turn(i: int) { let a: any = [i]\n a.push(a) }"),
    ("by `unshift` and `insert`", "fn turn(i: int) { let a: any = [i]\n a.unshift(a)\n a.insert(1, a) }"),
    ("by the place in a list", "fn turn(i: int) { let a: any = [i, i]\n a[0] = a }"),
    ("two maps", "fn turn(i: int) { let a: any = { i: i }\n let b: any = { back: a }\n a.b = b }"),
    ("in something new", "fn turn(i: int) { let a: any = { i: i }\n a.kids = [{ parent: a }, { parent: a }] }"),
    ("through two lists added", "fn turn(i: int) { let b: any = [i]\n let a: any = [b]\n b.push(a + [1]) }"),
    ("a function that keeps it", "fn turn(i: int) { let a: any = { i: i }\n a.f = fn(): any { return a } }"),
    ("a struct", "struct P { me: any = nil }\nfn turn(i: int) { let p: any = new P()\n p.me = p }"),
    ("a struct, by a method", "struct P { me: any = nil\n join(o: any) { self.me = o } }\nfn turn(i: int) { let p: any = new P()\n p.join(p) }"),
    ("a typed list of a struct", "struct P { all: list<any> = []\n join(o: any) { self.all.push(o) } }\nfn turn(i: int) { let p: any = new P()\n p.join(p) }"),
    ("a typed map of a struct", "struct P { all: map<str, any> = {}\n join(o: any) { self.all[\"me\"] = o } }\nfn turn(i: int) { let p: any = new P()\n p.join(p) }"),
    ("a list of a struct, by a reference", "struct P { all: list<any> = []\n join(o: any) { put(&mut self.all, o) } }\nfn put(l: &mut list<any>, o: any) { l.push(o) }\nfn turn(i: int) { let p: any = new P()\n p.join(p) }"),
    ("a struct inside a struct", "struct Q { v: any = nil }\nstruct P { q: Q = new Q()\n join(o: any) { self.q.v = o } }\nfn turn(i: int) { let p: any = new P()\n p.join(p) }"),
    ("a function of a struct", "struct P { f: fn(): any = fn(): any { return nil }\n set(f: fn(): any) { self.f = f } }\nfn turn(i: int) { let p: any = new P()\n p.set(fn(): any { return p }) }"),
    ("the result of a function that can fail", "fn same(a: any) { if a == nil { return nil, error(\"no\") }\n return a, nil }\nfn turn(i: int) { let a: any = { i: i }\n a.me = same(a) }"),
    ("in a task", "fn link(a: any, done: chan<int>) { a.me = a\n done <- 1 }\nfn turn(i: int) { let a: any = { i: i }\n const done: chan<int> = chan(1)\n fg link(a, done)\n const _ = <-done }"),
];

/// Those that cannot, although they have `any` values, change them and share them.
const WITHOUT: &[(&str, &str)] = &[
    ("no any", "fn turn(i: int) { let l = [i]\n l.push(i) }"),
    ("only read", "fn turn(i: int) { let a: any = { i: i, l: [1, \"a\", nil] }\n let b = a\n if b.i != i { print(\"wrong\") } }"),
    ("changed with numbers and text", "fn turn(i: int) { let a: any = { i: i }\n a.i = 2\n a.t = \"x\" + str(i)\n a.i += 1\n a[\"k\"] = 1.5\n a.n = nil\n a.b = true }"),
    ("changed with what is new", "fn turn(i: int) { let a: any = { i: i }\n a.l = [i, { t: \"x\" + str(i) }]\n a.o = { a: { b: [] } }\n a.l.push([i]) }"),
    ("two names", "fn turn(i: int) { let a: any = [i]\n let b = a\n b.push(\"x\" + str(i))\n let c: any = { x: a, y: b } }"),
    ("a typed list that no any has", "fn turn(i: int) { let rows: list<any> = []\n let row: any = { i: i }\n row.i += 1\n rows.push(row)\n rows.push(row) }"),
    ("a typed map that no any has", "fn turn(i: int) { let rows: map<str, any> = {}\n let row: any = { i: i }\n rows[\"a\"] = row\n rows[\"b\"] = row }"),
    ("a struct that no any has", "struct S { last: any = nil\n rows: list<any> = []\n add(r: any) { self.last = r\n self.rows.push(r) } }\nfn turn(i: int) { let s = new S()\n let r: any = [i]\n s.add(r)\n s.add(r) }"),
    ("functions that keep an any", "fn turn(i: int) { let a: any = { i: i }\n let f = fn(): any { return a.i }\n if f() != i { print(\"wrong\") } }"),
    ("in a channel", "fn turn(i: int) { let a: any = { i: i }\n const c: chan<any> = chan(1)\n c <- a\n const _ = <-c }"),
    ("json", "import json from \"fogu:json\"\nfn turn(i: int) { let a, err = json.parseAny(`{\"a\": [1, {\"b\": ${i}}]}`)\n if err != nil { print(\"wrong\") }\n a.n = i\n if json.stringify(a) == \"\" { print(\"wrong\") } }"),
    ("a const", "const K: any = { a: [1, 2] }\nfn turn(i: int) { if K.a[1] != 2 { print(\"wrong\") } }"),
    ("a child with a weak parent", "fn turn(i: int) { let a: any = { i: i, kids: [] }\n a.kids.push({ up: weak(a) })\n a.first = { up: weak(a), n: [weak(a)] }\n if a.kids[0].up.get().i != i { print(\"wrong\") } }"),
    ("a weak reference to itself", "fn turn(i: int) { let a: any = { i: i }\n a.me = weak(a)\n a.f = fn(): int { return 1 }\n if a.me.get().i != i { print(\"wrong\") } }"),
    ("copies", "fn turn(i: int) { let a: any = { l: [i] }\n let b = a.clone()\n let c = a.deep_clone()\n let d = a.merge(b)\n d.n = len(c) }"),
];

fn whole(turn: &str) -> String {
    format!("{turn}\nfn main() {{\n    for i in 0..50 {{ turn(i) }}\n    print(\"done\")\n}}\n")
}

/// Every form in the JIT, where all the runtime is: nothing is left, and the call that begins the collector is only
/// where it has to be.
#[test]
fn the_collector_is_only_in_programs_that_may_make_a_cycle() {
    let dir = Scratch::new("cycles");
    for (all, with) in [(WITH, true), (WITHOUT, false)] {
        for (name, turn) in all {
            let src = whole(turn);
            let (m, _) = fogu::frontend::compile(&src, "t.fg").unwrap_or_else(|e| panic!("{name}: {e}\n{src}"));
            let calls = m.funcs.iter().filter(|f| ["fogu_any_collector", "fogu_any_lost", "fogu_any_end"].contains(&f.name.as_str())).count();
            assert_eq!(calls > 0, with, "{name}\n{src}");
            assert_eq!(m.funcs.iter().any(|f| f.name == "fogu_any_collector"), with, "{name}\n{src}");
            nothing_left(Command::new(FOGU).arg("run").arg(dir.write("t.fg", &src)), name);
        }
    }
}

fn nothing_left(program: &mut Command, name: &str) {
    let o = program.env("FOGU_MEMCHECK", "1").output().unwrap();
    assert_eq!((stdout(&o).trim(), stderr(&o).trim()), ("done", "fogu: 0 strings live"), "{name}");
}

/// The names of the functions are in the executables of these systems.
#[cfg(unix)]
#[test]
fn the_executables_of_the_others_do_not_have_it() {
    let dir = Scratch::new("cycles_native");
    let built = |name: &str, turn: &str| {
        let (src, exe) = (dir.write("t.fg", &whole(turn)), dir.path("t"));
        let o = Command::new(FOGU).args(["build", "-O2"]).arg(&src).arg("-o").arg(&exe).output().unwrap();
        assert!(o.status.success(), "{name}: {}", stderr(&o));
        nothing_left(&mut Command::new(&exe), name);
        nothing_left(Command::new(&exe).env("FOGU_CORES", "4"), name);
        let content = std::fs::read(&exe).unwrap();
        let has = |what: &str| content.windows(what.len()).any(|w| w == what.as_bytes());
        // `cycles::collect`, with the name that Rust gives it
        (has("fogu_any_release"), has("fogu_any_collector"), has("6cycles7collect"))
    };
    for (name, turn) in WITH {
        assert_eq!(built(name, turn), (true, true, true), "{name}");
    }
    for (name, turn) in WITHOUT {
        let (_, begins, collects) = built(name, turn);
        assert_eq!((begins, collects), (false, false), "{name}");
    }
}

/// In a global `const` a weak reference keeps the value, for the tasks of any core.
/// What had already ended when the `const` was made (the root of `ONE`) is `nil`.
#[test]
fn a_weak_reference_in_a_global_const_keeps_the_value() {
    let dir = Scratch::new("weak-const");
    let src = "fn tree(): any {\n    let root: any = { name: \"root\" }\n    root.kids = [{ up: weak(root) }]\n    return root\n}\nconst TREE: any = tree()\nconst ONE: any = tree().kids\nfn read(n: int): int {\n    let all = 0\n    for i in 0..n { all += TREE.kids[0].up.get().name.len() + TREE.kids[0].up.get().kids.len()\n        if ONE[0].up.get() != nil { all = -1000000 } }\n    return all\n}\nfn main() {\n    const a = fg read(20000)\n    const b = fg read(20000)\n    print(<-a + <-b)\n}\n";
    let out = dir.path("a");
    let made = fogu("build", &["-O2", "-o", out.to_str().unwrap()], &dir.write("a.fg", src));
    assert!(made.status.success(), "{}", stderr(&made));
    for cores in ["1", "4", "8"] {
        let ran = Command::new(&out).env("FOGU_CORES", cores).output().unwrap();
        assert_eq!(stdout(&ran), "200000\n", "{}", stderr(&ran));
    }
}

/// `--no-collector` says where a cycle may be made, and accepts the same program with `weak`.
#[test]
fn no_collector_refuses_only_what_needs_it() {
    let dir = Scratch::new("no-collector");
    for (link, accepted) in [("a", false), ("weak(a)", true)] {
        let file = dir.write("a.fg", &format!("fn main() {{\n    let a: any = {{ n: 1 }}\n    a.child = {{ up: {link} }}\n    print(a.n)\n}}\n"));
        let ran = fogu("check", &["--no-collector"], &file);
        let said = stderr(&ran);
        assert_eq!(ran.status.success(), accepted, "{said}");
        assert!(accepted || (said.contains("needs the collector") && said.contains("a.fg:3:")), "{said}");
    }
}
