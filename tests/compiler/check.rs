//! The static rules: inferred types, conversions, constants, scopes, loops, returns, calls.

use super::*;
use fogu::frontend::{check, modules};

fn accepts(src: &str) {
    if let Err(e) = fogu::frontend::compile(src, "t.fg") {
        panic!("should be accepted: {src}\n{e}");
    }
}

/// The message, and the text it points at.
fn error(src: &str) -> (String, String) {
    let mut sources = modules::Sources::default();
    let checked = modules::load(src, "t.fg", modules::Start::Main, &|name| Err(format!("no package {name}")), &mut sources).and_then(|p| check::check(&p, &fogu::frontend::Seen::default()));
    let Err(d) = checked else { panic!("should be rejected: {src}") };
    (d.message, src[d.span.start..d.span.end].to_string())
}

/// Each case: the statements of `main`, the message and the text it points at.
fn main_rejects(cases: &[(&str, &str, &str)]) {
    for (body, message, at) in cases {
        assert_eq!(error(&format!("fn main() {{ {body} }}")), (message.to_string(), at.to_string()), "{body}");
    }
}

/// Each case: a program, the message and the text it points at.
fn rejects(cases: &[(&str, &str, &str)]) {
    for (src, message, at) in cases {
        assert_eq!(error(src), (message.to_string(), at.to_string()), "{src}");
    }
}

fn main_accepts(cases: &[&str]) {
    for body in cases {
        accepts(&format!("fn main() {{ {body} }}"));
    }
}

/// The types of the variables of `main`, in order.
fn types(src: &str) -> String {
    let mut sources = modules::Sources::default();
    let p = modules::load(src, "t.fg", modules::Start::Main, &|name| Err(format!("no package {name}")), &mut sources).unwrap_or_else(|d| panic!("{}", sources.render(&d)));
    let t = check::check(&p, &fogu::frontend::Seen::default()).unwrap_or_else(|d| panic!("{}", sources.render(&d)));
    t.main.locals.iter().map(|(name, ty)| format!("{name}:{}", ty.name())).collect::<Vec<_>>().join(" ")
}

// -------------------------------------------------------------------- types

#[test]
fn types_are_inferred_from_the_value() {
    let src = "fn half(x) { return x - x / x } fn main() {
        let age = 25 const ratio = 1.5 let ok = age == 25 const s = \"x\" const owned = `n ${age}`
        let w = u8(age) let sum = w + 1 let n: i64 = 100 const big = n * 2 let h = half(ratio) let i = half(age)
        let p = ok ? 1 : 2 let l = [w] let m = {a: 1.0}
    }";
    assert_eq!(
        types(src),
        "age:int ratio:float ok:bool s:str owned:String w:u8 sum:u8 n:int big:int h:float i:int p:int l:list<u8> m:map<str, float>"
    );
}

#[test]
fn literals_take_the_type_they_are_used_with() {
    main_accepts(&[
        "let a: u8 = 255 let b: i8 = -128 let c: u64 = 18446744073709551615 let d: int = -9223372036854775808",
        "let a: u8 = 1 a = 200 a += 55 print(1 + a, a == 255, 254 < a)",
        "let x: float = 1.0 x += 2.5",
        "const l: list<u8> = [1, 2] const m: map<str, i32> = {a: 1} print(l, m)",
    ]);
    accepts("fn f(x: u8): i16 { return -300 } fn main() { print(f(255)) }");
    main_rejects(&[
        ("let a: u8 = 256", "256 does not fit in u8 (0..255)", "256"),
        ("let a: u8 = -1", "-1 does not fit in u8 (0..255)", "-1"),
        ("let a: i8 = 128", "128 does not fit in i8 (-128..127)", "128"),
        ("let a: u8 = 1 a += 256", "256 does not fit in u8 (0..255)", "256"),
        ("let a = 9223372036854775808", "integer literal is too large", "9223372036854775808"),
        ("let a: u8 = 1 print(a == 300)", "300 does not fit in u8 (0..255)", "300"),
    ]);
}

#[test]
fn an_annotation_is_checked_and_does_not_convert() {
    main_rejects(&[
        ("const a = 1 let x: u8 = a", "type mismatch: expected u8, got int", "a"),
        ("const a = 1 let x: i32 = a == 1", "type mismatch: expected i32, got bool", "a == 1"),
        ("let x: bool = 1", "type mismatch: expected bool, got int", "1"),
        ("let x: str = 1", "type mismatch: expected str, got int", "1"),
        ("const x: int = u8(1)", "type mismatch: expected int, got u8", "u8(1)"),
        ("let x: int = 1.5", "type mismatch: expected int, got float", "1.5"),
        ("let x: thing = 1", "unknown or unsupported type 'thing' (int, i8..i64, u8..u64, float, float32, char, bool, str, String, &T, &mut T, *T, *mut T)", "thing"),
    ]);
}

#[test]
fn there_are_no_implicit_conversions() {
    for (text, op, at) in [
        ("let c = a + b", "+", "a + b"),
        ("let c = a == b", "==", "a == b"),
        ("let c = b < a", "<", "b < a"),
        ("let c = a * x", "*", "a * x"),
        ("a += b", "+", "a += b"),
        ("b -= a", "-", "b -= a"),
    ] {
        let (message, found) = error(&format!("fn main() {{ let a = 1 let b: u8 = 2 let x = 1.5 {text} }}"));
        let start = format!("operator '{op}' not applicable between '");
        assert!(message.starts_with(&start) && found == at, "{text}: {message} at `{found}`");
    }
    main_rejects(&[
        ("let a = 1 let b: u8 = 2 a = b", "type mismatch: expected int, got u8", "b"),
        ("let a = 1 let b: u8 = 2 b = a", "type mismatch: expected u8, got int", "a"),
    ]);
    rejects(&[
        ("fn f(x: u8) { } fn main() { const a = 1 f(a) }", "type mismatch: expected u8, got int", "a"),
        ("fn f(): u8 { const a = 1 return a } fn main() { }", "type mismatch: expected u8, got int", "a"),
    ]);
    // the error says how to convert
    let e = fogu::frontend::compile("fn main() { let a = 1 let b: u8 = 2 print(a + b) }", "t.fg").unwrap_err();
    assert!(e.contains("= note: there are no implicit number conversions: convert one side"), "{e}");
}

#[test]
fn operators_need_operands_they_apply_to() {
    main_accepts(&[
        "let a = true == false let b = !a print(a && b || a, a != b)",
        "print(\"a\" == \"b\", \"a\" + \"b\", 'a' < 'b', 1.5 ** 2.0, 7 % 2)",
    ]);
    main_rejects(&[
        ("let a = true + true", "operator '+' not applicable between 'bool' and 'bool'", "true + true"),
        ("let a = true + 1", "operator '+' not applicable between 'bool' and 'int'", "true + 1"),
        ("let a = \"a\" - \"b\"", "operator '-' not applicable between 'str' and 'str'", "\"a\" - \"b\""),
        ("let b = true b *= true", "operator '*' not applicable between 'bool' and 'bool'", "b *= true"),
        ("let a = -true", "operator '-' not applicable to 'bool'", "-true"),
        ("let a = !1", "type mismatch: expected bool, got int", "1"),
        ("let a = 1 && true", "type mismatch: expected bool, got int", "1"),
        ("let a = true || 0", "type mismatch: expected bool, got int", "0"),
        ("if 1 { }", "type mismatch: expected bool, got int", "1"),
        ("while 0 { }", "type mismatch: expected bool, got int", "0"),
        ("let a = 1 ? 2 : 3", "type mismatch: expected bool, got int", "1"),
        ("let a = true ? 1 : \"b\"", "both branches of '?:' must have the same type", "true ? 1 : \"b\""),
        ("for i in 0.5..2.5 { }", "a range needs integers, got float", "0.5"),
    ]);
}

#[test]
fn conversions() {
    assert_eq!(
        types("fn main() { const a = 1 const b = u8(a) const c = int(b) const d = float(c) const e = int(d) const f = str(a) const g = i32(i32(b)) const h = int(true) }"),
        "a:int b:u8 c:int d:float e:int f:String g:i32 h:int"
    );
    main_rejects(&[
        ("let x = int()", "'int' takes exactly one argument", "int()"),
        ("let x = u8(1, 2)", "'u8' takes exactly one argument", "u8(1, 2)"),
        ("let x = int([1])", "'int' does not take list<int>", "int([1])"),
    ]);
}

// ---------------------------------------------------------------- variables

#[test]
fn constants_reject_every_write() {
    for op in ["=", "+=", "-=", "*=", "/=", "%="] {
        let (message, at) = error(&format!("fn main() {{ const limit = 100\nlimit {op} 2 }}"));
        assert_eq!((message.as_str(), at), ("cannot assign to the constant 'limit'", format!("limit {op} 2")));
    }
    for body in [
        "const k = 1 while true { k = 2 }",
        "const k = 1 if true { k += 2 }",
        "const k = 1 if false { } else if true { k -= 1 } else { }",
        "const k = 1 if true { { while false { k *= 3 } } }",
        "const k = 1 loop { k = 5 }",
        "const k: u8 = 1 k = 2",
        "const k, e = f() if e == nil { k = 2 }",
    ] {
        let src = format!("fn f(): (int, error) {{ return 1, nil }} fn main() {{ {body} }}");
        assert_eq!(error(&src).0, "cannot assign to the constant 'k'", "{body}");
    }
    rejects(&[
        ("const k = 1 fn main() { k = 2 }", "cannot assign to the constant 'k'", "k = 2"),
        ("const k = 1 fn f() { k += 2 } fn main() { }", "cannot assign to the constant 'k'", "k += 2"),
    ]);
    accepts("let g = 1 const limit = 3 fn f(n) { n += limit g = n return n } fn main() { print(f(limit), g) }");
}

#[test]
fn an_inner_variable_hides_the_outer_one() {
    assert_eq!(types("fn main() { const a = 1 if true { const a = 1.5 { let a = true } } }"), "a:int a:float a:bool");
    main_accepts(&[
        "let v = 10 if true { const v = 20 print(v) } v = 30",
        "const v = 1 if true { let v = 2 v = 3 print(v) } print(v)",
        "let x = 1 if true { let x = x + 1 print(x) }",
        "const i = 1 for i in 0..3 { print(i) } print(i)",
        "if true { let a = 1 } else { let a = 1.5 } let a = \"c\"",
    ]);
    main_rejects(&[
        ("let v = 1 if true { const v = 2 v = 5 }", "cannot assign to the constant 'v'", "v = 5"),
        ("const v = 1 if true { let v = 2 v = 3 } v = 4", "cannot assign to the constant 'v'", "v = 4"),
        ("let a = 1 let a = 2", "'a' is already declared in this scope", "let a = 2"),
        ("let a = 1 const a = true", "'a' is already declared in this scope", "const a = true"),
    ]);
}

#[test]
fn a_variable_exists_from_its_declaration_to_the_end_of_the_block() {
    main_rejects(&[
        ("print(y)", "undefined variable 'y'", "y"),
        ("y += 1", "undefined variable 'y'", "y += 1"),
        ("print(x) let x = 1", "undefined variable 'x'", "x"),
        ("let x = x + 1", "undefined variable 'x'", "x"),
        ("if true { let t = 1 } print(t)", "undefined variable 't'", "t"),
        ("while false { let t = 1 } print(t)", "undefined variable 't'", "t"),
        ("for i in 0..2 { } print(i)", "undefined variable 'i'", "i"),
        ("{ let t = 1 } t = 2", "undefined variable 't'", "t = 2"),
    ]);
}

// ---------------------------------------------------------- loops and return

#[test]
fn break_and_continue_need_a_loop() {
    for word in ["break", "continue"] {
        for body in [
            word.to_string(),
            format!("if true {{ {word} }}"),
            format!("while false {{ }} {word}"),
            format!("loop {{ break }} {{ {word} }}"),
        ] {
            let (message, at) = error(&format!("fn main() {{ {body} }}"));
            assert_eq!((message.as_str(), at.as_str()), ("'break' and 'continue' are only valid inside a loop", word), "{body}");
        }
        // the loop of the caller does not count
        let (message, _) = error(&format!("fn f() {{ {word} }} fn main() {{ while true {{ f() }} }}"));
        assert_eq!(message, "'break' and 'continue' are only valid inside a loop");
        accepts(&format!("fn main() {{ while true {{ if true {{ {word} }} }} loop {{ {word} }} for i in 0..1 {{ loop {{ break }} {word} }} }}"));
    }
}

#[test]
fn every_path_returns_a_value() {
    for f in [
        // a `loop` without a `break` of its own does not end
        "fn f(a: bool): int { loop { } }",
        "fn f(a: bool): int { loop { return 1 } }",
        "fn f(a: bool): int { loop { loop { break } } }",
        "fn f(a: bool): int { loop { while a { break } } }",
        "fn f(a: bool): int { loop { for i in 0..2 { break } } }",
        "fn f(a: bool): int { if a { return 1 } else { loop { } } }",
        "fn f(a: bool): int { if a { return 1 } else if !a { return 2 } else { return 3 } }",
        "fn f(a: bool): int { { return 1 } }",
        "fn f(a: bool): int { return 1 let x = 1 }",
        "fn f(a: bool): int { loop { } let x = 1 }",
        "fn f(a: bool): str { loop { } }",
        "fn f(a: bool): int { while true { } }",
        "fn f(a: bool): int { while true { if a { return 1 } } }",
    ] {
        accepts(&format!("{f} fn main() {{ print(f(true)) }}"));
    }
    for f in [
        "fn f(a: bool): int { }",
        "fn f(a: bool): int { if a { return 1 } }",
        "fn f(a: bool): int { if a { return 1 } else if !a { return 2 } }",
        "fn f(a: bool): int { loop { break } }",
        "fn f(a: bool): int { loop { if a { break } } }",
        "fn f(a: bool): int { loop { if a { return 1 } else if a { { break } } } }",
        // a `while` and a `for` may not run
        "fn f(a: bool): int { while a { return 1 } }",
        "fn f(a: bool): int { while true { if a { break } } }",
        "fn f(a: bool): int { for i in 0..3 { return 1 } }",
        "fn f(a: bool) { if a { return 1 } }",
    ] {
        assert_eq!(error(&format!("{f} fn main() {{ f(true) }}")).0, "'f' does not return a value on every path", "{f}");
    }
}

#[test]
fn returned_values_have_the_type_of_the_function() {
    rejects(&[
        ("fn f(): int { return true } fn main() { }", "type mismatch: expected int, got bool", "true"),
        ("fn f(): int { return } fn main() { }", "expected a return value of type int", "return"),
        ("fn f(a) { if a { return 1 } return 1.5 } fn main() { f(true) }", "'f' returns both int and float", "return 1.5"),
        ("fn f(a) { if a { return 1 } return } fn main() { f(true) }", "'f' returns both int and nothing", "return"),
        ("fn f(n) { return f(n) } fn main() { f(1) }", "cannot infer the return type of 'f': annotate it", "fn f(n)"),
        ("fn main() { return 1 }", "'main' returns no value", "1"),
        ("fn u() { } fn main() { let x = u() }", "this call returns no value", "u()"),
        ("fn u() { } fn main() { print(1 + u()) }", "this call returns no value", "u()"),
    ]);
    accepts("fn f(n) { if n == 0 { return 1 } return n * f(n - 1) } fn u() { return } fn main() { u() print(f(5)) return }");
}

// ---------------------------------------------------------- functions, calls

#[test]
fn functions_and_calls() {
    rejects(&[
        ("fn f() { } fn f() { } fn main() { }", "'f' is already declared", "fn f()"),
        ("fn f(a, a) { } fn main() { }", "duplicate parameter 'a'", "a"),
        ("fn f(a) { let a = 1 } fn main() { f(1) }", "'a' is already declared in this scope", "let a = 1"),
        ("fn f(a) { } fn main() { f() }", "'f' takes 1 argument(s), got 0", "f()"),
        ("fn f(a) { } fn main() { f(1, 2) }", "'f' takes 1 argument(s), got 2", "f(1, 2)"),
        ("fn main() { g() }", "undefined function 'g'", "g()"),
        ("fn main() { const f = 1 f() }", "undefined function 'f'", "f()"),
        ("fn f() { return 1 } fn main() { print(f) }", "cannot print a fn(): int: call it", "f"),
        ("fn main() { const f = fn(x) { return x } }", "what is the type of 'x'? write it: fn(x: int)", "x"),
        ("fn main() { let n = 1 const f = fn() { n = 2 } f() }", "cannot assign to 'n': the function keeps a copy of it", "n = 2"),
        ("fn g(f: fn(int)) { f(1) } fn main() { g(fn(s: str) { }) }", "type mismatch: expected fn(int), got fn(str)", "fn(s: str) { }"),
        ("fn main() { len(\"a\", \"b\") }", "'len' takes exactly one argument", "len(\"a\", \"b\")"),
        ("fn main() { const x = print(1) }", "'print' returns no value", "print(1)"),
    ]);
    accepts(
        "fn even(n: int): bool { if n == 0 { return true } return odd(n - 1) }\n\
         fn odd(n: int): bool { if n == 0 { return false } return even(n - 1) }\nfn main() { print(even(10)) }",
    );
    // without annotations, each type of argument gives another function
    accepts("fn twice(x) { return x + x } fn main() { print(twice(1), twice(1.5), twice(u8(3))) }");
}

#[test]
fn the_program_starts_in_main() {
    rejects(&[
        ("", "this program has no 'main' function", ""),
        ("fn f() { }", "this program has no 'main' function", ""),
        ("fn main() { } fn main() { }", "'main' is already declared", "fn main()"),
        ("fn main(a) { }", "'main' takes no parameters", "a"),
        ("fn f() { main() } fn main() { f() }", "'main' cannot be called: the program starts there", "main()"),
    ]);
    // the top-level variables exist before `main` starts
    accepts("fn main() { print(f()) } fn f() { return n } const n = 2");
}

#[test]
fn c_functions() {
    accepts("extern fn abs(x: i32): i32\nfn main() { unsafe { print(abs(-3)) } }");
    rejects(&[
        ("extern fn abs(x: i32): i32\nfn main() { print(abs(-3)) }", "'abs' is a C function: call it inside 'unsafe { }'", "abs(-3)"),
        ("extern fn abs(x: i32): i32\nfn main() { unsafe { abs() } }", "'abs' takes 1 argument(s), got 0", "abs()"),
        ("extern fn f()\nextern fn f()\nfn main() { }", "'f' is already declared or reserved", "extern fn f()"),
        ("extern fn print(x: i32)\nfn main() { }", "'print' is already declared or reserved", "extern fn print(x: i32)"),
    ]);
}

// ------------------------------------------------------------------- errors

#[test]
fn errors_are_shown_with_their_line() {
    let show = |src: &str| fogu::frontend::compile(src, "t.fg").unwrap_err();
    assert_eq!(
        show("fn main() {\n    const ação = 1\n    ação = 2\n}\n"),
        "error: cannot assign to the constant 'ação'\n --> t.fg:3:5\n  |\n3 |     ação = 2\n  |     ^^^^^^^^\n\naborting due to 1 error\n"
    );
    // the columns are characters, and the width of the line number moves the margin
    let src = format!("{}fn main() {{ print(`é ${{ x }}`) }}", "\n".repeat(9));
    assert_eq!(
        show(&src),
        "error: undefined variable 'x'\n  --> t.fg:10:25\n   |\n10 | fn main() { print(`é ${ x }`) }\n   |                         ^\n\naborting due to 1 error\n"
    );
    // an error that goes on to the next line is underlined to the end of the first
    assert!(show("fn main() {\n    let a = 1 +\n        true\n}").contains("2 |     let a = 1 +\n  |             ^^^\n"));
}

#[test]
fn mutable_errors_point_at_their_place() {
    let show = |src: &str| fogu::frontend::compile(src, "t.fg").unwrap_err();
    let has = |src: &str, parts: &[&str]| {
        let e = show(src);
        for p in parts {
            assert!(e.contains(p), "{p:?} not in:\n{e}");
        }
    };
    // a missing value or name is reported at the declaration or the keyword, not at the next line
    has("fn main() {\n    mutable x\n}\n", &["a `mutable` variable needs a value", "t.fg:2:5", "^^^^^^^^^"]);
    has("fn main() {\n    mutable x: int\n    print(1)\n}\n", &["a `mutable` variable needs a value", "t.fg:2:5"]);
    has("fn main() {\n    mutable x = 1\n    mult\n}\n", &["take the name of a `mutable` variable", "t.fg:3:5", "  |     ^^^^\n"]);
    has("fn main() {\n    mutable x = 1\n    unmult\n    x\n}\n", &["take the name of a `mutable` variable", "t.fg:3:5"]);
    // a join that does not agree points at the `mult`/`unmult` that makes the difference
    let src = "fn main() {\n    mutable x = 1\n    if x > 0 {\n        mult x\n    }\n    print(x)\n}\n";
    has(src, &["inconsistent mutability of 'x'", "t.fg:3:5", "note: the `mult x` on line 4 makes the difference"]);
    let src = "fn main() {\n    mutable x = 1\n    mult x\n    if x > 0 {\n        x = 2\n    } else {\n        unmult x\n    }\n}\n";
    has(src, &["t.fg:4:5", "note: the `unmult x` on line 7 makes the difference"]);
    let src = "fn main() {\n    mutable x = 1\n    for i in 0..3 {\n        if i == 1 {\n            continue\n        }\n        mult x\n    }\n}\n";
    has(src, &["at the end of its body", "t.fg:3:5", "note: the `mult x` on line 7 makes the difference"]);
    let src = "fn main() {\n    mutable x = 1\n    for i in 0..3 {\n        mult x\n        continue\n    }\n}\n";
    has(src, &["at this `continue`", "t.fg:5:9", "note: the `mult x` on line 4 makes the difference"]);
    // in an `if` / `else if` / `else` chain, the error is on the first `if`
    let src = "fn main() {\n    mutable x = 1\n    const n = 2\n    if n == 0 {\n        print(0)\n    } else if n == 1 {\n        mult x\n    } else {\n        print(2)\n    }\n}\n";
    has(src, &["inconsistent mutability of 'x'", "t.fg:4:5", "note: the `mult x` on line 7 makes the difference"]);
    let src = "fn main() {\n    mutable x = 1\n    const n = 2\n    if n == 0 {\n        mult x\n    } else if n == 1 {\n        print(1)\n    } else if n == 2 {\n        print(2)\n    }\n}\n";
    has(src, &["t.fg:4:5", "note: the `mult x` on line 5 makes the difference"]);
    // the note goes to the branch that differs from the others, not to a `mult` that agrees with them
    let src = "fn main() {\n    mutable n = 0\n    const a = 3\n    if a == 1 {\n        mult n\n    } else if a == 2 {\n        mult n\n    } else {\n        print(\"none\")\n    }\n    print(n)\n}\n";
    has(src, &["t.fg:4:5", "note: the branch on line 9 leaves 'n' not mutable, unlike the others"]);
    let src = "fn main() {\n    mutable n = 0\n    const a = 3\n    if a == 1 {\n        mult n\n    } else if a == 2 {\n        mult n\n    }\n    print(n)\n}\n";
    has(src, &["t.fg:4:5", "note: the path through the missing (or empty) `else` leaves 'n' not mutable, unlike the others"]);
    // an `if` inside a branch of the chain is not part of it
    let src = "fn main() {\n    mutable x = 1\n    const n = 2\n    if n == 0 {\n        print(0)\n    } else {\n        print(1)\n        if n == 1 {\n            mult x\n        }\n    }\n}\n";
    has(src, &["t.fg:8:9", "note: the `mult x` on line 9 makes the difference"]);
    // raw pointers to a `mutable` are refused where the address is taken
    let src = "fn main() {\n    mutable x = 1\n    const p: *int = &x\n    unsafe { print(*p) }\n}\n";
    has(src, &["cannot take a raw pointer to the mutable 'x'", "t.fg:3:21"]);
    // top-level `mutable`s: only `main` changes their state
    has("mutable t = 0\nfn f() { t += 1 }\nfn main() { f() }\n", &["only `main` can make a top-level variable mutable", "t.fg:2:10"]);
    has("mutable t = 0\nfn f() { mult t }\nfn main() { f() }\n", &["'t' is a top-level variable", "only `main` can make a top-level variable mutable"]);
    has("export mutable t = 0\nfn main() { }\n", &["a `mutable` variable cannot be exported", "t.fg:1:8"]);
}

#[test]
fn the_first_error_is_the_one_reported() {
    let body = "const a = 1\n    a = 2\n    let b: bool = 1\n    break\n";
    let e = fogu::frontend::compile(&format!("fn main() {{\n    {body}}}"), "t.fg").unwrap_err();
    assert_eq!(e.matches("error: ").count(), 1, "{e}");
    assert!(e.contains("cannot assign to the constant 'a'") && e.contains("t.fg:3:5"), "{e}");
}
