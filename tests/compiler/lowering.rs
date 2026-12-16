//! Control flow, evaluation order and run-time errors, from the source to the result: every program runs
//! in the JIT and in native code in every configuration, and its IR is verified after each pass.

use super::*;

struct Program {
    name: &'static str,
    src: &'static str,
    out: &'static str,
    /// The run-time error that ends the program.
    err: Option<&'static str>,
}

/// Each entry is a program, what it writes and, after `!`, the error it ends in; and a test that runs it
/// in the JIT in every configuration.
macro_rules! programs {
    ($($name:ident: $src:literal => $out:literal $(! $err:literal)?;)*) => {
        const PROGRAMS: &[Program] = &[$(Program {
            name: stringify!($name),
            src: $src,
            out: $out,
            err: programs!(@error $($err)?),
        }),*];

        $(#[test]
        fn $name() {
            jit_everywhere(PROGRAMS.iter().find(|p| p.name == stringify!($name)).unwrap());
        })*
    };
    (@error) => { None };
    (@error $err:literal) => { Some($err) };
}

fn jit_everywhere(p: &Program) {
    let dir = Scratch::new(&format!("lowering_{}", p.name));
    let f = dir.write("p.fg", p.src);
    for c in &CONFIGS {
        assert_result(&fogu("jit", c.flags, &f), p.out, p.err, || format!("{}: jit {:?}", p.name, c.flags));
    }
}

#[test]
fn every_program_gives_the_same_result_in_native_code() {
    let mut native = Native::new("lowering");
    let mut runs = Vec::new();
    for p in PROGRAMS {
        for c in &CONFIGS {
            runs.push((native.add(p.src, c), p, c));
        }
    }
    let exe = native.link();
    for (n, p, c) in runs {
        assert_result(&exe.run(n), p.out, p.err, || format!("{}: native {:?}", p.name, c.flags));
    }
}

#[test]
fn verifiers_accept_every_program_in_every_configuration() {
    for p in PROGRAMS {
        for c in &CONFIGS {
            let m = compile(p.src, &c.passes);
            fogu::driver::check_ir(&m, "passes").unwrap_or_else(|e| panic!("{} {c:?}: {e}", p.name));
            if c.passes.ssa {
                fogu::driver::check_promoted(&m, "passes").unwrap_or_else(|e| panic!("{} {c:?}: {e}", p.name));
            }
        }
    }
}

// The helpers: `t(x)` writes `x` and returns it; `yes` and `no` write their argument.
programs! {
    // ------------------------------------------------- loop, break, continue

    loop_with_controlled_exit: r#"
fn countdown(n) {
    loop {
        n -= 1
        if n < 0 { return 40 }
    }
}

fn big(): int {
    let i = 0
    loop {
        i += 1000000000
        if i > 3000000000 { return i }
    }
}

fn main() {
    let i = 0
    loop { i += 1 if i == 7 { break } }
    print(i)
    loop { break }
    loop { i += 2 break }
    print(i, countdown(5), big())
}
"# => "7\n9 40 4000000000\n";

    break_leaves_the_innermost_loop: r#"
fn main() {
    let i = 0
    while true { i += 1 if i == 4 { break } }
    print(i)
    i = 0
    let n = 0
    while i < 10 {
        i += 1
        if i % 3 == 0 { break }
        n += 1
    }
    print(i, n)
    for a in 0..3 {
        for b in 0..10 {
            if b > a { break }
            print(a, b)
        }
    }
}
"# => "4\n3 2\n0 0\n1 0\n1 1\n2 0\n2 1\n2 2\n";

    continue_goes_to_the_next_iteration: r#"
fn main() {
    let i = 0
    let s = 0
    // `while`: evaluates the condition again
    while i < 10 { i += 1 if i % 2 == 0 { continue } s += i }
    print(i, s)
    // `loop`: back to the start of the body
    i = 0
    s = 0
    loop { i += 1 if i > 10 { break } if i % 2 == 1 { continue } s += i }
    print(i, s)
    // `for`: the counter still advances
    s = 0
    for k in 0..10 { if k % 3 != 0 { continue } s += k }
    print(s)
    // lists and maps too
    for k, x in [5, 6, 7] { if k == 1 { continue } print(k, x) }
    const m = {a: 1, b: 2, c: 3}
    for k, x in m { if x == 2 { continue } print(k, x) }
    // `continue` as the last statement of the body
    i = 0
    while i < 3 { i += 1 continue }
    print(i)
}
"# => "10 25\n11 30\n18\n0 5\n2 7\na 1\nc 3\n3\n";

    nested_loops_have_independent_targets: r#"
fn main() {
    let o = 0
    let inner = 0
    let after = 0
    loop {
        o += 1
        if o > 3 { break }
        loop { inner += 1 break }
        if o == 2 { continue }
        after += 1
    }
    print(o, inner, after)

    let a = 0
    let count = 0
    while a < 4 {
        a += 1
        let b = 0
        loop {
            b += 1
            if b > 3 { break }
            for c in 1..4 {
                if c == 2 { continue }
                if a == 3 { break }
                count += 1
            }
            if b == 2 { continue }
            count += 100
        }
    }
    print(count)
}
"# => "4 3 2\n818\n";

    early_returns_inside_loops: r#"
fn find(limit, target) {
    let i = 0
    loop {
        if i == limit { return -1 }
        for j in 0..limit {
            if i * j == target { return i * 100 + j }
        }
        i += 1
    }
}

fn nested() { loop { loop { return 9 } } }

fn walk(l: list<String>, wanted: str): int {
    for i, s in l {
        const copy = s + "!"
        if copy == wanted { return i }
    }
    return -1
}

fn leave(n) {
    for i in 0..5 {
        if i == n { print("leaving at", i) return }
    }
    print("did not leave")
}

fn main() {
    print(find(10, 42), find(3, 99), nested())
    print(walk(["a", "b", "c"], "b!"), walk([], "b!"))
    leave(2)
    leave(9)
    while true { if find(4, 4) > 0 { return } }
    print("never")
}
"# => "607 -1 9\n1 -1\nleaving at 2\ndid not leave\n";

    code_after_a_jump_is_accepted_and_never_runs: r#"
fn f(): int { return 1 print("never") return 2 }

fn main() {
    loop { break const dead = 1 print(dead) }
    let i = 0
    while i < 5 { i += 1 continue i = 100 }
    print(i, f())
    for k in 0..2 { if k == 0 { continue print("never") } else { print(k) break } print("never") }
    return
    print("never")
}
"# => "5 1\n1\n";

    ranges_are_evaluated_once: r#"
fn t(x) { print("t", x) return x }

fn main() {
    let n = 3
    for i in t(1)..t(n) { n = 100 print(i, n) }
    for i in 3..3 { print("never", i) }
    for i in 3..-3 { print("never", i) }
    for i in -2..0 { print(i) }
    // the counter reaches the largest integer without going over it
    for i in 9223372036854775805..9223372036854775807 { print(i) }
    for i in t(250)..255 { const b: int = i if b > 252 { print(u8(b)) } }
}
"# => "t 1\nt 3\n1 100\n2 100\n-2\n-1\n9223372036854775805\n9223372036854775806\nt 250\n253\n254\n";

    each_iteration_has_its_own_variables: r#"
fn add_one(r: &mut int) { *r += 1 }

fn main() {
    const limit = 5
    let total = 0
    let i = 0
    loop {
        const step = i * 2
        let value = step + 1
        total += value
        i += 1
        if i == limit { break }
    }
    print(total)
    let x = 1
    let n = 0
    loop { const x = 10 n += x if n >= 30 { break } }
    print(x, n)
    // a variable whose address is used is also new in each iteration
    for k in 0..3 {
        let cell = k * 10
        add_one(&mut cell)
        if k == 1 { continue }
        add_one(&mut cell)
        print(cell)
    }
    // an inner variable starts from the value of the one it hides
    if true { let x = x + 1 x *= 10 print(x) }
    print(x)
}
"# => "25\n1 30\n2\n22\n20\n1\n";

    functions_whose_end_is_unreachable: r#"
fn a(): int { loop { return 4 } }
fn b(x: bool): int { if x { return 1 } else { loop { return 2 } } }
fn c(): bool { loop { return true } }
fn d(): String { loop { return "s" } }
fn e(n: int): int { loop { loop { n += 1 if n > 5 { break } } if n > 8 { return n } } }
fn forever(): int { loop { } }

fn main() { print(a(), b(true), b(false), c(), d(), e(0)) }
"# => "4 1 2 true s 9\n";

    conditions_join_in_every_shape: r#"
fn shape(a, b) {
    let r = 0
    if a { r = 1 } else if b { r = 2 } else { r = 3 }
    if a && b { r += 10 }
    if a || b { r += 100 } else { }
    if !(a || b) { } else { r += 1000 }
    r += a ? (b ? 1 : 2) : (b ? 3 : 4) * 10000
    while a != b { r += 100000 a = b }
    return r
}

fn main() { print(shape(false, false), shape(false, true), shape(true, false), shape(true, true)) }
"# => "40003 131102 101103 1112\n";

    // ------------------------------------------------------ evaluation order

    compound_assignment_evaluates_once_and_in_order: r#"
let total = 1

fn t(x) { print("t", x) return x }

struct P {
    x: int = 1
    l: list<int> = [1, 2]
    fn add(n) { self.x += n return self.x }
}

fn change_total(x) { total = 50 return x }

fn main() {
    let x = 1
    x += t(5)
    x -= t(2)
    x *= t(3)
    print(x)
    // the old value is read before the call changes it
    total += change_total(2)
    print(total)
    const p = new P()
    let q = new P()
    q.x += t(6)
    q.x = t(1) + q.add(2) + q.x
    print(q.x, p.x)
    // the index is evaluated once
    q.l[t(1)] += t(7)
    let m = {a: 1, b: 2}
    m["b"] *= t(8)
    print(q.l, m)
    let r = &mut x
    *r -= t(9)
    print(x)
}
"# => "t 5\nt 2\nt 3\n12\n3\nt 6\nt 1\n19 1\nt 1\nt 7\nt 8\n[1, 9] {a: 1, b: 16}\nt 9\n3\n";

    arguments_and_operands_are_evaluated_left_to_right: r#"
fn t(x) { print("t", x) return x }
fn three(a, b, c) { return a * 100 + b * 10 + c }
fn two(a, b) { return a - b }

fn main() {
    print(three(t(1), t(2), t(3)))
    print(three(two(t(9), t(8)), three(t(0), two(t(7), t(6)), t(5)), t(4)))
    print(t(1) + t(2) * t(3) - t(4))
    print(t(5) < t(6), t(7) == t(8), float(t(1)) / float(t(2)))
    print([t(1), t(2)], {a: t(3), [str(t(4))]: t(5)}, `${t(6)} and ${t(7)}`)
    print(2 ** t(1) ** t(2), -t(3))
}
"# => "t 1\nt 2\nt 3\n123\nt 9\nt 8\nt 0\nt 7\nt 6\nt 5\nt 4\n254\nt 1\nt 2\nt 3\nt 4\n3\nt 5\nt 6\nt 7\nt 8\nt 1\nt 2\ntrue false 0.5\nt 1\nt 2\nt 3\nt 4\nt 5\nt 6\nt 7\n[1, 2] {a: 3, 4: 5} 6 and 7\nt 1\nt 2\nt 3\n2 -3\n";

    logic_only_evaluates_what_it_needs: r#"
fn yes(n) { print("yes", n) return true }
fn no(n) { print("no", n) return false }

fn main() {
    const a = no(1) && yes(2)
    const b = yes(3) || no(4)
    const c = yes(5) && no(6) || yes(7)
    const d = no(8) || no(9) && yes(10)
    print(a, b, c, d)
    print(yes(11) ? 1 : (no(12) ? 2 : 3), no(13) ? 1 : 2)
    if no(14) || yes(15) && !no(16) { print("in") }
    while yes(17) && no(18) { }
    const z = 0
    print(z != 0 && 10 / z > 1)
}
"# => "no 1\nyes 3\nyes 5\nno 6\nyes 7\nno 8\nno 9\nfalse true true false\nyes 11\nno 13\n1 2\nno 14\nyes 15\nno 16\nin\nyes 17\nno 18\nfalse\n";

    order_survives_inside_loops: r#"
fn t(x) { print("t", x) return x }
fn mix(a, b, c) { return a * 100 + b * 10 + c }

fn main() {
    let i = 0
    let acc = 0
    loop {
        i += 1
        if i > 4 { break }
        if i == 3 { continue }
        acc += mix(t(i), t(i * 2), t(acc))
    }
    print(acc)
}
"# => "t 1\nt 2\nt 0\nt 2\nt 4\nt 120\nt 4\nt 8\nt 480\n1440\n";

    equal_calls_and_globals_are_not_reused: r#"
let n = 0

fn next() { n += 1 return n }
fn get() { return n }

fn main() {
    // equal calls, with equal arguments, happen every time
    print(next() + next(), next() - next())
    const before = n
    next()
    const after = n
    print(before, after, before == after, get() == get())
    n = 10
    for i in 0..2 { const a = n next() const b = n print(a, b) }
}
"# => "3 -1\n4 5 false true\n10 11\n11 12\n";

    // --------------------------------------------------------------- errors

    division_by_zero_in_a_compound_assignment: r#"
fn main() {
    let x = 5
    const z = 0
    print("before", x)
    x /= z
    print("after", x)
}
"# => "before 5\n" ! "division by zero";

    remainder_by_zero_of_an_unused_result: r#"
fn unused(a, b) { const r = a % b }

fn main() {
    unused(5, 3)
    print("before")
    unused(5, 0)
    print("after")
}
"# => "before\n" ! "division by zero";

    overflow_of_constants_is_still_an_error: r#"
fn main() {
    const max = 9223372036854775807
    print(max)
    const more = max + 1
    print("after")
}
"# => "9223372036854775807\n" ! "integer overflow";

    overflow_stops_at_the_right_iteration: r#"
fn main() {
    let x = 1
    for i in 0..100 {
        x *= 1000000
        print(i, x)
    }
}
"# => "0 1000000\n1 1000000000000\n2 1000000000000000000\n" ! "integer overflow";

    the_first_error_in_evaluation_order_wins: r#"
fn t(x) { print("t", x) return x }

fn main() {
    const zero = 0
    const min = -9223372036854775808
    print(min % -1, min / 1)
    print(t(1) / zero + (min - t(2)), t(3))
}
"# => "0 -9223372036854775808\nt 1\n" ! "division by zero";
}

// ------------------------------------------------------------ shape of the IR

fn function<'a>(m: &'a fogu::ir::Module, name: &str) -> &'a fogu::ir::Func {
    m.funcs.iter().find(|f| f.name.starts_with(&format!("{name}$"))).unwrap()
}

#[test]
fn break_and_continue_of_nested_loops_have_different_targets() {
    // nothing leaves the outer loop, so nothing can reach the end of the function
    let src = "fn f(): int { loop { loop { break } continue } }\nfn main() { }";
    let m = compile(src, &Passes::NONE);
    let f = function(&m, "f");
    assert!(f.blocks.len() >= 3, "{f}");
    assert!(f.blocks.iter().all(|b| matches!(b.term, Some(fogu::ir::Term::Br(_)))), "{f}");
    // with the `break` in the outer loop, there is an end
    let m = compile("fn f(): int { loop { loop { break } break } return 7 }\nfn main() { }", &Passes::NONE);
    let f = function(&m, "f");
    assert_eq!(f.blocks.iter().filter(|b| matches!(b.term, Some(fogu::ir::Term::Ret(_)))).count(), 1, "{f}");
}

#[test]
fn const_and_let_give_the_same_ir() {
    let src = "fn main() { const a = 3 const b = a * 4 for i in 0..b { print(a + i) } }";
    let ir = |src: &str| compile(src, &Passes::NONE).to_string();
    assert_eq!(ir(src), ir(&src.replace("const", "let")));
}

#[test]
fn a_compound_assignment_is_the_operation_and_an_assignment() {
    let ir = |statement: &str, ty: &str| {
        compile(&format!("fn f(x: {ty}, y: {ty}) {{ {statement} print(x) }}\nfn main() {{ }}"), &Passes::NONE).to_string()
    };
    for op in ["+", "-", "*", "/", "%"] {
        for ty in ["int", "i8", "u64", "float"] {
            assert_eq!(ir(&format!("x {op}= y"), ty), ir(&format!("x = x {op} y"), ty), "{op} {ty}");
        }
    }
}

#[test]
fn ssa_leaves_one_phi_per_variable_that_changes_in_the_loop() {
    let src = "fn f(n: int) { let i = 0 let s = 0 const k = n * 2 while i < n { const t = i * k s = s + t i = i + 1 } print(s) }\nfn main() { }";
    let m = compile(src, &Passes::default());
    let f = function(&m, "f");
    let phis = f.blocks.iter().flat_map(|b| &b.insts).filter(|i| matches!(i, fogu::ir::Inst::Phi { .. })).count();
    assert_eq!(phis, 2, "`i` and `s`, but not `n`, `k` or `t`:\n{f}");
    assert!(f.slots.is_empty(), "{f}");
}
