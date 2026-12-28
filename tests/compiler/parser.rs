use super::*;
use fogu::frontend::ast::*;
use fogu::frontend::{lexer, parser};

fn parse(src: &str) -> Result<Program, fogu::diag::Diagnostic> {
    parser::parse(lexer::lex(src)?)
}

fn program(src: &str) -> Program {
    parse(src).unwrap_or_else(|d| panic!("{}", d.render("t.fg", src)))
}

// ------------------------------------------- the tree as text: (operator a b)

fn expr(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Int(n) => n.to_string(),
        ExprKind::Float(x) => format!("{x:?}"),
        ExprKind::Str(s) => format!("{s:?}"),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Var(name) => name.clone(),
        ExprKind::Nil => "nil".into(),
        ExprKind::Duration(ns) => format!("{ns}ns"),
        ExprKind::Template(parts) => list("template", parts),
        ExprKind::Neg(a) => format!("(neg {})", expr(a)),
        ExprKind::Not(a) => format!("(not {})", expr(a)),
        ExprKind::Flip(a) => format!("(~ {})", expr(a)),
        ExprKind::Look(a) => format!("(look {})", expr(a)),
        ExprKind::Block(body) => format!("(value {})", block(body)),
        ExprKind::Binary(op, a, b) => format!("({} {} {})", op.symbol(), expr(a), expr(b)),
        ExprKind::Ternary(c, a, b) => format!("(?: {} {} {})", expr(c), expr(a), expr(b)),
        ExprKind::Call(f, args) => list(&format!("call {f}"), args),
        ExprKind::Ref(mutable, a) => format!("({} {})", if *mutable { "&mut" } else { "&" }, expr(a)),
        ExprKind::Deref(a) => format!("(deref {})", expr(a)),
        ExprKind::Field(a, name) => format!("(. {} {name})", expr(a)),
        ExprKind::MethodCall(a, name, args) => list(&format!("method {} {name}", expr(a)), args),
        ExprKind::New(name, args) => list(&format!("new {name}"), args),
        ExprKind::CallValue(f, args) => list(&format!("value {}", expr(f)), args),
        ExprKind::Lambda(f) => {
            let params: String = f.params.iter().map(|p| format!("{}:{} ", p.name, ty_or(&p.ty))).collect();
            format!("(fn {params}{} {})", ty_or(&f.ret), block(&f.body))
        }
        ExprKind::List(items) => list("list", items),
        ExprKind::Map(entries) => {
            let entries: String = entries.iter().map(|(k, v)| format!(" {}: {}", expr(k), expr(v))).collect();
            format!("(map{entries})")
        }
        ExprKind::Index(a, i) => format!("([] {} {})", expr(a), expr(i)),
        ExprKind::Try(a) => format!("(try {})", expr(a)),
        ExprKind::Recv(a) => format!("(recv {})", expr(a)),
        ExprKind::Fg(a) => format!("(fg {})", expr(a)),
        ExprKind::Work(a) => format!("(work {})", expr(a)),
        ExprKind::Is(a, ty) => format!("(is {} {})", expr(a), ty.0),
        ExprKind::MakeChan(ty, size) => {
            let size = size.as_ref().map_or(String::new(), |s| format!(" {}", expr(s)));
            format!("(chan {}{size})", ty_or(ty))
        }
    }
}

fn list(head: &str, items: &[Expr]) -> String {
    let items: String = items.iter().map(|e| format!(" {}", expr(e))).collect();
    format!("({head}{items})")
}

fn ty_or(ty: &Option<(String, fogu::diag::Span)>) -> String {
    ty.as_ref().map_or("_".into(), |t| t.0.clone())
}

fn block(body: &[Stmt]) -> String {
    format!("{{{}}}", body.iter().map(stmt).collect::<Vec<_>>().join(" "))
}

fn stmt(s: &Stmt) -> String {
    let assign = |op: &Option<BinOp>| format!("{}=", op.map_or("", BinOp::symbol));
    let binding = |mutable: &bool| if *mutable { "let" } else { "const" };
    match &s.kind {
        StmtKind::Let { name, mutable, ty, init } => format!("({} {name} {} {})", binding(mutable), ty_or(ty), expr(init)),
        StmtKind::LetPair { value, error, mutable, init } => format!("({} {value},{error} {})", binding(mutable), expr(init)),
        StmtKind::Assign { name, op, value } => format!("({} {name} {})", assign(op), expr(value)),
        StmtKind::AssignThrough { target, op, value } => format!("({} (deref {}) {})", assign(op), expr(target), expr(value)),
        StmtKind::AssignField { object, field, op, value } => format!("({} (. {} {field}) {})", assign(op), expr(object), expr(value)),
        StmtKind::AssignIndex { object, index, op, value } => {
            format!("({} ([] {} {}) {})", assign(op), expr(object), expr(index), expr(value))
        }
        StmtKind::Expr(e) => expr(e),
        StmtKind::If { cond, then, els } if els.is_empty() => format!("(if {} {})", expr(cond), block(then)),
        StmtKind::If { cond, then, els } => format!("(if {} {} {})", expr(cond), block(then), block(els)),
        StmtKind::While { cond, body } => format!("(while {} {})", expr(cond), block(body)),
        StmtKind::Loop { body } => format!("(loop {})", block(body)),
        StmtKind::For { var, start, end, body } => format!("(for {var} {}..{} {})", expr(start), expr(end), block(body)),
        StmtKind::ForIn { index, var, list, body } => {
            let index = index.as_ref().map_or(String::new(), |i| format!("{i},"));
            format!("(for {index}{var} {} {})", expr(list), block(body))
        }
        StmtKind::Block(body) => block(body),
        StmtKind::Defer { body, .. } => format!("(defer {})", block(body)),
        StmtKind::Give(e) => format!("(give {})", expr(e)),
        StmtKind::Fn(f) => format!("({} {})", function(f), block(&f.body)),
        StmtKind::Unsafe(body) => format!("(unsafe {})", block(body)),
        StmtKind::Break => "break".into(),
        StmtKind::Continue => "continue".into(),
        StmtKind::Return(None) => "(return)".into(),
        StmtKind::Return(Some(e)) => format!("(return {})", expr(e)),
        StmtKind::ReturnPair(a, b) => format!("(return {} {})", expr(a), expr(b)),
        StmtKind::Spawn(e) => format!("(fg {})", expr(e)),
        StmtKind::Send { channel, value } => format!("(send {} {})", expr(channel), expr(value)),
        StmtKind::Select { cases, default } => {
            let mut out = String::from("(select");
            for c in cases {
                let op = match &c.op {
                    SelectOp::Receive { var, error, channel } => {
                        let error = error.as_ref().map_or(String::new(), |e| format!(",{e}"));
                        format!("{}{error}<-{}", var.as_deref().unwrap_or(""), expr(channel))
                    },
                    SelectOp::Send { channel, value } => format!("{}<-{}", expr(channel), expr(value)),
                    SelectOp::Timeout(d) => format!("timeout {}", expr(d)),
                };
                out += &format!(" [{op} {}]", block(&c.body));
            }
            if let Some(body) = default {
                out += &format!(" [default {}]", block(body));
            }
            out + ")"
        }
    }
}

fn params(list: &[Param]) -> String {
    list.iter().map(|p| format!("{}:{}", p.name, ty_or(&p.ty))).collect::<Vec<_>>().join(",")
}

fn function(f: &Function) -> String {
    format!("{}({}):{}", f.name, params(&f.params), ty_or(&f.ret))
}

/// The statements of the body of a function.
fn body(text: &str) -> String {
    let p = program(&format!("fn f() {{\n{text}\n}}"));
    p.functions[0].body.iter().map(stmt).collect::<Vec<_>>().join(" ")
}

/// Each source and its tree.
fn trees(cases: &[(&str, &str)]) {
    for (src, tree) in cases {
        assert_eq!(body(src), *tree, "{src}");
    }
}

// ------------------------------------------------------------------ grammar

#[test]
fn precedence_and_associativity() {
    trees(&[
        ("x = a | b ^ c & d << 1 + 2", "(= x (+ (^ (| a b) (<< (& c d) 1)) 2))"),
        ("x = ~a & b", "(= x (& (~ a) b))"),
        ("defer f(a)", "(defer {(call f a)})"),
        ("x = 1 + 2 * 3 - 4 / 5 % 6", "(= x (- (+ 1 (* 2 3)) (% (/ 4 5) 6)))"),
        ("x = a - b - c", "(= x (- (- a b) c))"),
        ("x = (a + b) * c", "(= x (* (+ a b) c))"),
        ("x = a - (b - c)", "(= x (- a (- b c)))"),
        ("x = a ?? b || c && d == e < f + g * h", "(= x (?? a (|| b (&& c (== d (< e (+ f (* g h))))))))"),
        ("x = a * b + c < d == e && f || g ?? h", "(= x (?? (|| (&& (== (< (+ (* a b) c) d) e) f) g) h))"),
        ("x = a && b || c && d", "(= x (|| (&& a b) (&& c d)))"),
        ("x = a == b != c", "(= x (!= (== a b) c))"),
        ("x = a <= b > c >= d", "(= x (>= (> (<= a b) c) d))"),
        // `**` groups to the right; a sign binds tighter
        ("x = a ** b ** c * d", "(= x (* (** a (** b c)) d))"),
        ("x = -a ** -b", "(= x (** (neg a) (neg b)))"),
        ("x = -a * !b", "(= x (* (neg a) (not b)))"),
        ("x = !!a == - -b", "(= x (== (not (not a)) (neg (neg b))))"),
        ("x = -a.b[0].c()", "(= x (neg (method ([] (. a b) 0) c)))"),
        ("x = a ? b : c ? d : e", "(= x (?: a b (?: c d e)))"),
        ("x = a ? b ? 1 : 2 : 3", "(= x (?: a (?: b 1 2) 3))"),
        ("x = a || b ? c + 1 : d ?? e", "(= x (?: (|| a b) (+ c 1) (?? d e)))"),
    ]);
}

#[test]
fn values() {
    trees(&[
        ("x = [1, [], [a, b,]]", "(= x (list 1 (list) (list a b)))"),
        ("x = {a: 1, \"b c\": 2, [k + 1]: {},}", "(= x (map \"a\": 1 \"b c\": 2 (+ k 1): (map)))"),
        ("x = `a${b + 1}c` + `${`${d}`}`", "(= x (+ (template \"a\" (+ b 1) \"c\") (template (template d))))"),
        ("x = new P y = new P(1, 2) z = new m.P()", "(= x (new P)) (= y (new P 1 2)) (= z (new m.P))"),
        ("x = f(1, g(), \"a\",) y = p.m(2).n", "(= x (call f 1 (call g) \"a\")) (= y (. (method p m 2) n))"),
        ("x = nil y = true z = 10ms w = 1.5", "(= x nil) (= y true) (= z 10000000ns) (= w 1.5)"),
        ("x = &a y = &mut a.b z = *p + **q", "(= x (& a)) (= y (&mut (. a b))) (= z (+ (deref p) (deref (deref q))))"),
        // conversions are calls
        ("x = u8(a) + int(b)", "(= x (+ (call u8 a) (call int b)))"),
    ]);
}

#[test]
fn functions_as_values() {
    trees(&[
        ("x = fn(a: int, b): int { return a }", "(= x (fn a:int b:_ int {(return a)}))"),
        ("x = fn() { } y = 1", "(= x (fn _ {})) (= y 1)"),
        ("let f: (fn(int, str): bool)? = nil let g: list<fn()> = []", "(let f (fn(int,str):bool)? nil) (let g list<fn()> (list))"),
        ("f(fn(a) { g(a) }, 1)", "(call f (fn a:_ _ {(call g a)}) 1)"),
        ("x = f(1)(2)(3) y = l[0](1)", "(= x (value (value (call f 1) 2) 3)) (= y (value ([] l 0) 1))"),
        ("x = f(1)(2)? + 1", "(= x (+ (try (value (call f 1) 2)) 1))"),
        // what is in parentheses can be called and has members; on another line it is another statement
        ("x = (fn(a) { })(1) y = (a + b).c() z = (a)[0]", "(= x (value (fn a:_ _ {}) 1)) (= y (method (+ a b) c)) (= z ([] a 0))"),
        ("x = (a)\n(b).c()", "(= x a) (method b c)"),
    ]);
}

#[test]
fn a_question_mark_after_a_call_is_a_condition_or_passes_the_error_on() {
    trees(&[
        ("x = f()?", "(= x (try (call f)))"),
        ("x = f()? + 1", "(= x (+ (try (call f)) 1))"),
        ("x = f() ? a : b", "(= x (?: (call f) a b))"),
        ("x = f()? ? a : b", "(= x (?: (try (call f)) a b))"),
        ("x = f()?.g()?.h", "(= x (. (try (method (try (call f)) g)) h))"),
        ("x = g(f()?, h()?)", "(= x (call g (try (call f)) (try (call h))))"),
        ("x = f() ?? 1", "(= x (?? (call f) 1))"),
        ("f()?\ng()", "(try (call f)) (call g)"),
    ]);
}

#[test]
fn declarations_and_assignments() {
    trees(&[
        ("let a = 1 const b: u8 = 2 let c: list<map<str, int?>>? = d", "(let a _ 1) (const b u8 2) (let c list<map<str,int?>>? d)"),
        ("const v, err = f() let _, e = g()", "(const v,err (call f)) (let _,e (call g))"),
        ("x = 1 x += 2 x -= 3 x *= 4 x /= 5 x %= 6", "(= x 1) (+= x 2) (-= x 3) (*= x 4) (/= x 5) (%= x 6)"),
        ("a.b = 1 a.b.c += 2 a[0] = 3 a[i].b[j] *= 4", "(= (. a b) 1) (+= (. (. a b) c) 2) (= ([] a 0) 3) (*= ([] (. ([] a i) b) j) 4)"),
        ("*p = 1; *p += 2; **q = 3", "(= (deref p) 1) (+= (deref p) 2) (= (deref (deref q)) 3)"),
        ("let a: &mut int = r let b: *mut int = q let c: [int; 3] = d", "(let a &mut int r) (let b *mut int q) (let c [int;3] d)"),
    ]);
}

#[test]
fn control_flow() {
    trees(&[
        ("if a { x() } else if b { y() } else { z() }", "(if a {(call x)} {(if b {(call y)} {(call z)})})"),
        ("while i < 10 { i += 1 continue }", "(while (< i 10) {(+= i 1) continue})"),
        ("loop { if a { break } }", "(loop {(if a {break})})"),
        ("for i in 0..n + 1 { } for _ in a { } for k, v in m { }", "(for i 0..(+ n 1) {}) (for _ a {}) (for k,v m {})"),
        ("{ let a = 1 { } } unsafe { f() }", "{(let a _ 1) {}} (unsafe {(call f)})"),
        ("return 1, nil", "(return 1 nil)"),
        ("return", "(return)"),
        ("; ; x();; y();", "(call x) (call y)"),
    ]);
}

#[test]
fn tasks_and_channels() {
    trees(&[
        ("fg f(1) fg p.run()", "(fg (call f 1)) (fg (method p run))"),
        ("let a: []int = b let c: [][]str = d let e: map<str, []int> = f let g: []int? = h", "(let a list<int> b) (let c list<list<str>> d) (let e map<str,list<int>> f) (let g list<int?> h)"),
        ("let c = chan<int>(3) let d: chan<list<int>> = chan()", "(let c _ (chan int 3)) (let d chan<list<int>> (chan _))"),
        ("c <- a + 1 x = <-c y = -<-c", "(send c (+ a 1)) (= x (recv c)) (= y (neg (recv c)))"),
        (
            "select { case v = <-c: print(v) f() case <-d: case e <- 1: break case <-timeout(1s): default: g() }",
            "(select [v<-c {(call print v) (call f)}] [<-d {}] [e<-1 {break}] [timeout 1000000000ns {}] [default {(call g)}])",
        ),
        ("const t = fg f(1) const u: task<(int, error)> = fg m.g() <-fg h()", "(const t _ (fg (call f 1))) (const u task<(int,error)> (fg (method m g))) (recv (fg (call h)))"),
        ("const f = fn(a: task, b: task<task<int>>) {} const x = (<-t)? + 1", "(const f _ (fn a:task b:task<task<int>> _ {})) (const x _ (+ (try (recv t)) 1))"),
        ("fg fn(a: int) {}(1) fg (() => {})() const t = fg (() => 1)()", "(fg (value (fn a:int _ {}) 1)) (fg (value (fn _ {}))) (const t _ (fg (value (fn _ {(return 1)}))))"),
        ("fn() {}(); (() => {})() fg(1) fg((x) => x)", "(value (fn _ {})) (value (fn _ {})) (call fg 1) (call fg (fn x:_ _ {(return x)}))"),
        ("select { case v, err = <-t: f() }", "(select [v,err<-t {(call f)}])"),
        // these words only have a meaning where they can be what they name
        ("let task = 1 let fg = 2 task = fg fg = task", "(let task _ 1) (let fg _ 2) (= task fg) (= fg task)"),
        ("let fg = 1 fg += loop let select = fg", "(let fg _ 1) (+= fg loop) (let select _ fg)"),
        ("loop = 2 print(timeout, default, case, as, from)", "(= loop 2) (call print timeout default case as from)"),
    ]);
}

#[test]
fn top_level_declarations() {
    let p = program(
        "import d, { a, b as c } from \"./m\"\nimport * as n from \"./n\";\nconst k = 1 let g: int = 2\n\
         extern fn puts(s: *u8): i32 extern fn abort();\n\
         struct P {\n x: int = 1; y: list<int>\n z\n new(a, b: int) { }\n fn m(): int { return 1 }\n n() { }\n}\n\
         fn f(a, b: &mut int,): (int, error) { } fn g() { }\n\
         export { f as h, P } export { q } from \"./q\" export * from \"./r\" export default f export fn i() { } export const j = 3",
    );
    let imports: Vec<String> = p
        .imports
        .iter()
        .map(|i| {
            let names: Vec<String> = i.names.iter().map(|(a, b, _)| format!("{a}>{b}")).collect();
            format!("{} {} {} {}", i.path, ty_or(&i.default), ty_or(&i.namespace), names.join(","))
        })
        .collect();
    assert_eq!(imports, ["./m d _ a>a,b>c", "./n _ n "]);
    assert_eq!(p.main.iter().map(stmt).collect::<Vec<_>>(), ["(const k _ 1)", "(let g int 2)", "(const j _ 3)"]);
    let externs: Vec<String> = p.externs.iter().map(|e| format!("{}({}):{}", e.name, params(&e.params), ty_or(&e.ret))).collect();
    assert_eq!(externs, ["puts(s:*u8):i32", "abort():_"]);
    assert_eq!(p.functions.iter().map(function).collect::<Vec<_>>(), ["f(a:_,b:&mut int):(int,error)", "g():_", "i():_"]);
    let [s] = &p.structs[..] else { panic!() };
    let fields: Vec<String> = s.fields.iter().map(|f| format!("{}:{}", f.name, ty_or(&f.ty))).collect();
    assert_eq!((s.name.as_str(), fields), ("P", vec!["x:int".to_string(), "y:list<int>".into(), "z:_".into()]));
    assert_eq!(expr(s.fields[0].default.as_ref().unwrap()), "1");
    assert_eq!(function(s.ctor.as_ref().unwrap()), "new(a:_,b:int):_");
    assert_eq!(s.methods.iter().map(function).collect::<Vec<_>>(), ["m():int", "n():_"]);
    let exports: Vec<String> = p
        .exports
        .iter()
        .map(|e| match e {
            Export::Local { name, exported, .. } => format!("{name}>{exported}"),
            Export::From { path, names: None, .. } => format!("* {path}"),
            Export::From { path, names: Some(names), .. } => format!("{names:?} {path}"),
        })
        .collect();
    assert_eq!(exports, ["f>h", "P>P", "[(\"q\", \"q\")] ./q", "* ./r", "f>default", "i>i", "j>j"]);
}

// --------------------------------------------------------------- line breaks

#[test]
fn several_statements_fit_in_a_line() {
    trees(&[("let a = 1 let b = a x() y = b", "(let a _ 1) (let b _ a) (call x) (= y b)")]);
    assert_eq!(program("fn a() { } fn b() { }").functions.len(), 2);
}

#[test]
fn an_operator_continues_the_line_before_unless_it_can_begin_a_statement() {
    trees(&[
        ("x = a\n + b\n / c\n && d\n ?? e", "(= x (?? (&& (+ a (/ b c)) d) e))"),
        ("x = a\n ? b\n : c", "(= x (?: a b c))"),
        ("x = p\n .f()\n .g", "(= x (. (method p f) g))"),
        // a sign, a pointer, a list, a parenthesis or a receive begin another one
        ("x = a\n*p = 1", "(= x a) (= (deref p) 1)"),
        ("x = a\n**q = 1", "(= x a) (= (deref (deref q)) 1)"),
        ("x()\n<-c", "(call x) (recv c)"),
        // at the end of the line, they all continue
        ("x = a -\n b *\n c", "(= x (- a (* b c)))"),
        ("x = g(\n 1,\n 2,\n)", "(= x (call g 1 2))"),
        ("x =\n a[\n 0\n]", "(= x ([] a 0))"),
        ("x = a /* - */ - b", "(= x (- a b))"),
    ]);
}

/// They begin another statement, but alone they do nothing: probably the line above was meant to continue.
#[test]
fn expressions_that_do_nothing_are_rejected() {
    for text in ["x = a\n-b", "x = a\n[1]", "x = g\n(y)", "x = new P\n(y)", "x = p.f\n(y)", "x = a /*\n*/ - b", "a", "12abc", "a == 1", "a.b", "\"t\""] {
        let e = fogu::frontend::compile(&format!("fn main() {{\n{text}\n}}"), "t.fg").unwrap_err();
        assert!(e.starts_with("error: this expression does nothing"), "{text}: {e}");
    }
}

#[test]
fn return_takes_a_value_only_from_its_line() {
    trees(&[
        ("return\nx()", "(return) (call x)"),
        ("return x\n+ 1", "(return (+ x 1))"),
        ("if a { return } return; x()", "(if a {(return)}) (return) (call x)"),
        ("return 1,\n nil", "(return 1 nil)"),
    ]);
}

#[test]
fn braces_and_else_may_be_on_their_own_line() {
    trees(&[
        ("if a\n{\n x()\n}\n\n// the other case\n/* still */\nelse\n{\n y()\n}", "(if a {(call x)} {(call y)})"),
        ("if a { } else\nif b { x() }", "(if a {} {(if b {(call x)})})"),
        ("while a\n{\n}\nloop\n{\n}", "(while a {}) (loop {})"),
    ]);
    assert_eq!(program("fn f(\n a,\n b\n)\n: int\n{\n}").functions[0].params.len(), 2);
}

// ---------------------------------------------------------------- positions

#[test]
fn positions_cover_the_whole_construction() {
    let src = "fn f() {\n  let é = a.b(1) + [2, 3][0]\n  é = x ? -y : `${z}`\n  if a { } else { }\n}";
    let p = program(src);
    let at = |s: fogu::diag::Span| &src[s.start..s.end];
    let f = &p.functions[0];
    assert_eq!(at(f.span), "fn f()");
    let texts: Vec<&str> = f.body.iter().map(|s| at(s.span)).collect();
    assert_eq!(texts, ["let é = a.b(1) + [2, 3][0]", "é = x ? -y : `${z}`", "if a { } else { }"]);
    let StmtKind::Let { init, .. } = &f.body[0].kind else { panic!() };
    let ExprKind::Binary(_, a, b) = &init.kind else { panic!() };
    assert_eq!((at(init.span), at(a.span), at(b.span)), ("a.b(1) + [2, 3][0]", "a.b(1)", "[2, 3][0]"));
    let StmtKind::Assign { value, .. } = &f.body[1].kind else { panic!() };
    let ExprKind::Ternary(_, a, b) = &value.kind else { panic!() };
    let ExprKind::Template(parts) = &b.kind else { panic!() };
    assert_eq!((at(a.span), at(b.span), at(parts[0].span)), ("-y", "`${z}`", "z"));
}

// ------------------------------------------------------------------- errors

/// Each source is refused with its message, at its text. Shows all the differences, not only the first one.
fn refused(cases: &[(String, &str, &str)]) {
    let wrong = |(src, message, at): &(String, &str, &str)| {
        let got = parse(src).map(|_| ()).map_err(|d| (d.message, src[d.span.start..d.span.end].to_string()));
        (got != Err((message.to_string(), at.to_string()))).then(|| format!("{src}\n    got {got:?}\n    not {:?}", (message, at)))
    };
    let wrong: Vec<String> = cases.iter().filter_map(wrong).collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn errors_in_statements() {
    let cases = [
        ("let = 1", "expected a name", "="),
        ("let x", "expected `=`", "}"),
        ("let x: = 1", "expected a name", "="),
        ("let x = ", "expected an expression", "}"),
        ("let 1 = 2", "expected a name", "1"),
        ("let for = 1", "`for` is a reserved word", "for"),
        ("let true = 1", "`true` is a reserved word", "true"),
        ("let match = 1", "`match` is a reserved word", "match"),
        ("x = return", "`return` is a reserved word", "return"),
        ("x = this.a", "in a struct, use `self` instead of `this`", "this"),
        ("be f()", "a task is launched with `fg f()`", "be"),
        ("import a from \"b\"", "imports and exports go at the top level of a file", "import"),
        ("if a x()", "expected `{`", "x"),
        ("if (a) return", "expected `{`", "return"),
        ("while a x()", "expected `{`", "x"),
        ("else { }", "`else` is a reserved word", "else"),
        ("for i of a { }", "expected `in`", "of"),
        ("for i in 0.. { }", "expected `{`", "}"),
        ("for i, j in 0..3 { }", "a range has a single loop variable", "3"),
        ("x = (1 + 2", "expected `)`", "}"),
        ("x = [1, 2", "expected `]`", "}"),
        ("x = f(1 2)", "expected `)`", "2"),
        ("x = a[0", "expected `]`", "}"),
        ("x = a ? b", "expected `:`", "}"),
        ("x = a.", "expected a name", "}"),
        ("x = * 2 +", "expected an expression", "}"),
        ("x = a ^^ b", "expected an expression", "^"),
        ("x = {1: 2}", "expected a key: name, \"text\" or [expr]", "1"),
        ("x = `${a b}`", "`${...}` takes exactly one expression", "b"),
        ("x = `${}`", "expected an expression", ""),
        ("1 = x", "only a variable, a field, an element or '*p' can be assigned to", "1"),
        ("f() = 1", "only a variable, a field, an element or '*p' can be assigned to", "f()"),
        ("a + b += 1", "only a variable, a field, an element or '*p' can be assigned to", "a + b"),
        ("a = b = c", "expected an expression", "="),
        ("if a = 1 { }", "expected `{`", "="),
        ("f(a = 1)", "expected `)`", "="),
        ("return 1, nil, 2", "a function returns at most a value and an error", ","),
        ("let c = chan", "expected `(`: chan(n) creates a channel", "}"),
        ("let c = chan(1, 2)", "'chan' takes at most the buffer size", "}"),
        ("let c: chan = d", "a channel needs its element type: chan<int>", "="),
        ("select { f() }", "expected `case`, `default` or `}`", "f"),
        ("select { case v = c: }", "expected `<-`", "c"),
        ("select { case c: }", "expected `<-`", ":"),
        ("select { default: default: }", "a select has a single default", ":"),
        ("select { case <-timeout(): }", "'timeout' takes one duration", ":"),
        ("let a: [int; n] = b", "expected the array length", "n"),
        ("let a: int[] = b", "the brackets go before the type: []int, the same as list<int>", "["),
    ];
    refused(&cases.map(|(text, message, at)| (format!("fn f() {{ {text} }}"), message, at)));
}

#[test]
fn errors_at_the_top_level() {
    let cases = [
        ("return", "'return' outside a function", "return"),
        ("if true { return }", "'return' outside a function", "return"),
        ("defer f()", "'defer' outside a function: it is for when the function ends", "defer"),
        ("}", "expected an expression", "}"),
        ("fn (a) { }", "expected a name", "("),
        ("fn f { }", "expected `(`", "{"),
        ("fn f(1) { }", "expected a name", "1"),
        ("fn f(a b) { }", "expected `)`", "b"),
        ("fn f(a: int = 1, b: int) { }", "'b' needs a value too: 'a', before it, has one", "b"),
        ("fn f(...a) { }", "what is the type of each one? write it: ...a: int", "a"),
        ("fn f(...a: int, b: int) { }", "'...' is only for the last parameter, which has no value of its own", "a"),
        ("fn f() -> int { }", "expected `{`", "->"),
        ("fn f(): (int, str) { }", "the second result of a function is always 'error'", "str"),
        ("fn f() { let a = 1", "expected `}`", ""),
        ("fn f()", "expected `{`", ""),
        ("fn if() { }", "`if` is a reserved word", "if"),
        ("extern fn f(a) { }", "expected `:`", ")"),
        ("extern f()", "expected `fn` after `extern`", "f"),
        ("struct S<T> { }", "generic structs are not supported yet", "<"),
        ("interface I<T> { }", "generic interfaces are not supported yet", "<"),
        ("interface I { go() { } }", "a method of an interface has no body: each struct has its own", "{"),
        ("interface I { x: int = 1 }", "a field of an interface has no value: each struct has its own", "="),
        ("struct S { embed 1 }", "expected a name", "1"),
        ("struct S { 1 }", "expected a name", "1"),
        ("import { a }", "expected `from`", ""),
        ("import a from b", "expected the module path, in quotes", "b"),
        ("import * from \"m\"", "expected `as`: import * as name from \"...\"", "from"),
        ("import { default } from \"m\"", "give the default export a name: { default as name }", "default"),
        ("import \"m\"", "expected a name, `{` or `*` after `import`", "\"m\""),
        ("export x", "expected `fn`, `struct`, `let`, `const`, `extern` or `{` after `export`", "x"),
        ("export default const a = 1", "'export default' takes a function, a struct or a name", "export"),
    ];
    refused(&cases.map(|(src, message, at)| (src.to_string(), message, at)));
}
