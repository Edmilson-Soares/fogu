//! Random programs with an oracle: each one is also interpreted here, in Rust, with the rules of the
//! language (checked 64-bit arithmetic, evaluation from left to right, scopes, loops), and both must
//! write the same lines and end in the same way, in every configuration.

use super::*;
use std::fmt::Write;

// ------------------------------------------------------------------ programs

/// Index in `Case::vars`: each declaration is a variable of its own, even when it hides another.
type Var = usize;

/// The global variable that `tap` changes.
const G: Var = 0;

enum Expr {
    Const(i64),
    Var(Var),
    Neg(Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    /// `tap(x)`: counts in `g`, writes `x` and returns it, to show when and how often it is evaluated.
    Tap(Box<Expr>),
    Ternary(Box<Cond>, Box<Expr>, Box<Expr>),
}

enum Cond {
    Cmp(&'static str, Expr, Expr),
    And(Box<Cond>, Box<Cond>),
    Or(Box<Cond>, Box<Cond>),
    Not(Box<Cond>),
}

enum Stmt {
    Declare(Var, Expr),
    Assign(Var, Expr),
    Compound(Var, &'static str, Expr),
    Print(Expr, Expr),
    If(Cond, Vec<Stmt>, Vec<Stmt>),
    For(Var, Expr, Expr, Vec<Stmt>),
    /// `while w < n { w += 1 ... }`
    While(Var, i64, Vec<Stmt>),
    /// `loop { w += 1 if w > n { break } ... }`
    Loop(Var, i64, Vec<Stmt>),
    Break,
    Continue,
    Return(Expr),
}

struct VarInfo {
    name: String,
    assignable: bool,
}

/// A function `case<id>(p)` and the argument it is called with.
struct Case {
    id: usize,
    arg: i64,
    annotated: bool,
    vars: Vec<VarInfo>,
    body: Vec<Stmt>,
}

/// Before each case: `g` starts at 0 and `tap` is as described in `Expr::Tap`.
const HEAD: &str = "let g = 0

fn tap(x: int): int {
    g = g + 1
    print(\"tap\", x)
    return x
}
";

/// The program that calls the cases one after the other.
fn program(cases: &[&Case]) -> String {
    let mut s = HEAD.to_string();
    for c in cases {
        s += "\n";
        s += &c.text();
    }
    s += "\nfn main() {\n";
    for c in cases {
        writeln!(s, "    print(\"case {}:\", case{}({}))", c.id, c.id, c.arg).unwrap();
    }
    s + "}\n"
}

// ----------------------------------------------------------------- generator

const SMALL: [i64; 8] = [0, 1, 2, 3, 7, -1, -5, 100];
const BIG: [i64; 4] = [i64::MAX, i64::MIN, 3037000500, 1 << 40];
const NAMES: [&str; 4] = ["a", "b", "c", "d"];

struct Gen {
    rng: Rng,
    vars: Vec<VarInfo>,
    scopes: Vec<Vec<Var>>,
    fresh: usize,
}

impl Gen {
    fn declare(&mut self, name: &str, assignable: bool) -> Var {
        self.vars.push(VarInfo { name: name.to_string(), assignable });
        let v = self.vars.len() - 1;
        self.scopes.last_mut().unwrap().push(v);
        v
    }

    fn fresh(&mut self, prefix: &str, assignable: bool) -> Var {
        self.fresh += 1;
        self.declare(&format!("{prefix}{}", self.fresh), assignable)
    }

    /// The innermost variable of each name.
    fn visible(&self) -> Vec<Var> {
        let mut out: Vec<Var> = Vec::new();
        for &v in self.scopes.iter().flatten() {
            out.retain(|&o| self.vars[o].name != self.vars[v].name);
            out.push(v);
        }
        out
    }

    fn target(&mut self) -> Var {
        let all: Vec<Var> = self.visible().into_iter().filter(|&v| self.vars[v].assignable).collect();
        self.rng.pick(&all)
    }

    /// Almost always a constant that is not zero.
    fn divisor(&mut self) -> Expr {
        if self.rng.one_in(8) {
            return self.expr(1);
        }
        Expr::Const(self.rng.pick(&[2, 3, 7, -1, -3]))
    }

    fn expr(&mut self, depth: usize) -> Expr {
        if depth == 0 || self.rng.one_in(3) {
            if self.rng.one_in(2) {
                let big = self.rng.one_in(40);
                return Expr::Const(if big { self.rng.pick(&BIG) } else { self.rng.pick(&SMALL) });
            }
            let visible = self.visible();
            return Expr::Var(self.rng.pick(&visible));
        }
        let op = match self.rng.below(14) {
            0..=3 => "+",
            4..=6 => "-",
            7 | 8 => "*",
            9 => "/",
            10 => "%",
            11 => return Expr::Neg(Box::new(self.expr(depth - 1))),
            12 => return Expr::Tap(Box::new(self.expr(depth - 1))),
            _ if self.rng.one_in(2) => {
                let base = self.expr(depth - 1);
                return Expr::Bin("**", Box::new(base), Box::new(Expr::Const(self.rng.below(4) as i64)));
            }
            _ => {
                let c = self.cond(1);
                let (a, b) = (self.expr(depth - 1), self.expr(depth - 1));
                return Expr::Ternary(Box::new(c), Box::new(a), Box::new(b));
            }
        };
        let l = self.expr(depth - 1);
        let r = if op == "/" || op == "%" { self.divisor() } else { self.expr(depth - 1) };
        Expr::Bin(op, Box::new(l), Box::new(r))
    }

    fn cond(&mut self, depth: usize) -> Cond {
        match if depth > 0 { self.rng.below(6) } else { 5 } {
            0 => Cond::And(Box::new(self.cond(depth - 1)), Box::new(self.cond(depth - 1))),
            1 => Cond::Or(Box::new(self.cond(depth - 1)), Box::new(self.cond(depth - 1))),
            2 => Cond::Not(Box::new(self.cond(depth - 1))),
            _ => {
                let op = self.rng.pick(&["<", "<=", "==", "!=", ">", ">="]);
                Cond::Cmp(op, self.expr(1), self.expr(1))
            }
        }
    }

    fn block(&mut self, depth: usize, in_loop: bool) -> Vec<Stmt> {
        let mut out = Vec::new();
        for _ in 0..1 + self.rng.below(4) {
            let s = match self.rng.below(if depth == 0 { 7 } else { 14 }) {
                0 | 1 => Stmt::Assign(self.target(), self.expr(2)),
                2 => {
                    let v = self.target();
                    let op = self.rng.pick(&["+", "-", "*", "/", "%"]);
                    Stmt::Compound(v, op, if op == "/" || op == "%" { self.divisor() } else { self.expr(1) })
                }
                3 => Stmt::Print(self.expr(2), self.expr(1)),
                4 => match self.rng.below(6) {
                    0 if in_loop => Stmt::Break,
                    1 if in_loop => Stmt::Continue,
                    2 => Stmt::Return(self.expr(1)),
                    _ => self.constant(),
                },
                5 => self.constant(),
                6 => {
                    // hides a variable of an outer scope, whose value it can still use
                    let value = self.expr(2);
                    let name = self.rng.pick(&NAMES);
                    let taken = self.scopes.last().unwrap().iter().any(|&v| self.vars[v].name == name);
                    Stmt::Declare(if taken { self.fresh("m", true) } else { self.declare(name, true) }, value)
                }
                7..=10 => {
                    let c = self.cond(2);
                    let then = self.inner(depth, in_loop);
                    let other = if self.rng.one_in(2) { self.inner(depth, in_loop) } else { Vec::new() };
                    Stmt::If(c, then, other)
                }
                11 => {
                    let (from, to) = (self.expr(1), self.expr(1));
                    self.scopes.push(Vec::new());
                    let v = self.fresh("i", false);
                    let body = self.inner(depth, true);
                    self.scopes.pop();
                    let within = |e, n| Expr::Bin("%", Box::new(e), Box::new(Expr::Const(n)));
                    Stmt::For(v, within(from, 3), within(to, 6), body)
                }
                k => {
                    let w = self.fresh("w", false);
                    let n = self.rng.below(5) as i64;
                    let body = self.inner(depth, true);
                    if k == 12 { Stmt::While(w, n, body) } else { Stmt::Loop(w, n, body) }
                }
            };
            out.push(s);
        }
        out
    }

    fn constant(&mut self) -> Stmt {
        let value = self.expr(2);
        Stmt::Declare(self.fresh("k", false), value)
    }

    fn inner(&mut self, depth: usize, in_loop: bool) -> Vec<Stmt> {
        self.scopes.push(Vec::new());
        let b = self.block(depth - 1, in_loop);
        self.scopes.pop();
        b
    }
}

impl Case {
    fn new(id: usize, seed: u64) -> Case {
        let mut g = Gen { rng: Rng::new(seed), vars: Vec::new(), scopes: vec![Vec::new()], fresh: 0 };
        let arg = g.rng.pick(&[5, -3, 0, 1000]);
        let annotated = g.rng.one_in(2);
        for name in ["g", "a", "b", "c", "d"] {
            g.declare(name, true);
        }
        g.declare("top", false);
        let body = g.block(3, false);
        Case { id, arg, annotated, vars: g.vars, body }
    }

    fn text(&self) -> String {
        let signature = if self.annotated { "(p: int): int" } else { "(p)" };
        let mut s = format!("fn case{}{signature} {{\n    g = 0\n    let a = p\n    let b = 1\n    let c = -2\n    let d = 3\n    const top = 4 * 5 + 1\n", self.id);
        self.show_block(&self.body, 1, &mut s);
        s + "    print(\"end\", g, a, b, c, d)\n    return a\n}\n"
    }

    fn show_block(&self, b: &[Stmt], level: usize, out: &mut String) {
        let pad = "    ".repeat(level);
        let name = |v: &Var| &self.vars[*v].name;
        let e = |e: &Expr| self.show(e, 0);
        for s in b {
            match s {
                Stmt::Declare(v, x) => {
                    let word = if self.vars[*v].assignable { "let" } else { "const" };
                    writeln!(out, "{pad}{word} {} = {}", name(v), e(x))
                }
                Stmt::Assign(v, x) => writeln!(out, "{pad}{} = {}", name(v), e(x)),
                Stmt::Compound(v, op, x) => writeln!(out, "{pad}{} {op}= {}", name(v), e(x)),
                Stmt::Print(a, b) => writeln!(out, "{pad}print(\"v\", {}, {})", e(a), e(b)),
                Stmt::Break => writeln!(out, "{pad}break"),
                Stmt::Continue => writeln!(out, "{pad}continue"),
                Stmt::Return(x) => writeln!(out, "{pad}return {}", e(x)),
                Stmt::If(c, then, other) => {
                    writeln!(out, "{pad}if {} {{", self.show_cond(c, 0)).unwrap();
                    self.show_block(then, level + 1, out);
                    if !other.is_empty() {
                        writeln!(out, "{pad}}} else {{").unwrap();
                        self.show_block(other, level + 1, out);
                    }
                    writeln!(out, "{pad}}}")
                }
                Stmt::For(v, from, to, body) => {
                    writeln!(out, "{pad}for {} in {}..{} {{", name(v), e(from), e(to)).unwrap();
                    self.show_block(body, level + 1, out);
                    writeln!(out, "{pad}}}")
                }
                Stmt::While(w, n, body) => {
                    let w = name(w);
                    writeln!(out, "{pad}let {w} = 0\n{pad}while {w} < {n} {{\n{pad}    {w} += 1").unwrap();
                    self.show_block(body, level + 1, out);
                    writeln!(out, "{pad}}}")
                }
                Stmt::Loop(w, n, body) => {
                    let w = name(w);
                    writeln!(out, "{pad}let {w} = 0\n{pad}loop {{\n{pad}    {w} += 1\n{pad}    if {w} > {n} {{ break }}").unwrap();
                    self.show_block(body, level + 1, out);
                    writeln!(out, "{pad}}}")
                }
            }
            .unwrap();
        }
    }

    /// With parentheses only where the precedences require them, so that they are tested too.
    fn show(&self, e: &Expr, min: u8) -> String {
        let (prec, text) = match e {
            Expr::Const(n) => (if *n < 0 { 9 } else { 10 }, n.to_string()),
            Expr::Var(v) => (10, self.vars[*v].name.clone()),
            Expr::Neg(x) => (9, format!("-{}", self.show(x, 9))),
            Expr::Tap(x) => (10, format!("tap({})", self.show(x, 0))),
            Expr::Ternary(c, a, b) => {
                (10, format!("({} ? {} : {})", self.show_cond(c, 0), self.show(a, 0), self.show(b, 0)))
            }
            Expr::Bin(op, l, r) => {
                // `**` associates to the right, and a sign binds tighter than it
                let (prec, left, right) = match *op {
                    "**" => (8, 9, 8),
                    "+" | "-" => (6, 6, 7),
                    _ => (7, 7, 8),
                };
                (prec, format!("{} {op} {}", self.show(l, left), self.show(r, right)))
            }
        };
        if prec >= min { text } else { format!("({text})") }
    }

    fn show_cond(&self, c: &Cond, min: u8) -> String {
        let (prec, text) = match c {
            Cond::Cmp(op, l, r) => (4, format!("{} {op} {}", self.show(l, 6), self.show(r, 6))),
            Cond::And(a, b) => (3, format!("{} && {}", self.show_cond(a, 3), self.show_cond(b, 4))),
            Cond::Or(a, b) => (2, format!("{} || {}", self.show_cond(a, 2), self.show_cond(b, 3))),
            Cond::Not(c) => (9, format!("!({})", self.show_cond(c, 0))),
        };
        if prec >= min { text } else { format!("({text})") }
    }
}

// -------------------------------------------------------------------- oracle

const OVERFLOW: &str = "integer overflow";

/// Why a sequence of statements did not reach its end.
enum Stop {
    Break,
    Continue,
    Return(i64),
    Error(&'static str),
}

struct Run {
    values: Vec<i64>,
    lines: Vec<String>,
    steps: usize,
}

fn checked(v: Option<i64>) -> Result<i64, Stop> {
    v.ok_or(Stop::Error(OVERFLOW))
}

fn arithmetic(op: &str, l: i64, r: i64) -> Result<i64, Stop> {
    match op {
        "+" => checked(l.checked_add(r)),
        "-" => checked(l.checked_sub(r)),
        "*" => checked(l.checked_mul(r)),
        "**" => checked(l.checked_pow(r as u32)), // the generator only uses exponents from 0 to 3
        _ if r == 0 => Err(Stop::Error("division by zero")),
        "/" => checked(l.checked_div(r)),
        // the smallest integer % -1 is 0
        _ => Ok(l.checked_rem(r).unwrap_or(0)),
    }
}

impl Run {
    fn expr(&mut self, e: &Expr) -> Result<i64, Stop> {
        match e {
            Expr::Const(n) => Ok(*n),
            Expr::Var(v) => Ok(self.values[*v]),
            Expr::Neg(x) => checked(self.expr(x)?.checked_neg()),
            Expr::Bin(op, l, r) => {
                let l = self.expr(l)?;
                let r = self.expr(r)?;
                arithmetic(op, l, r)
            }
            Expr::Tap(x) => {
                let x = self.expr(x)?;
                self.values[G] = checked(self.values[G].checked_add(1))?;
                self.lines.push(format!("tap {x}"));
                Ok(x)
            }
            Expr::Ternary(c, a, b) => {
                let c = self.cond(c)?;
                self.expr(if c { a } else { b })
            }
        }
    }

    fn cond(&mut self, c: &Cond) -> Result<bool, Stop> {
        Ok(match c {
            Cond::And(a, b) => self.cond(a)? && self.cond(b)?,
            Cond::Or(a, b) => self.cond(a)? || self.cond(b)?,
            Cond::Not(c) => !self.cond(c)?,
            Cond::Cmp(op, l, r) => {
                let l = self.expr(l)?;
                let r = self.expr(r)?;
                match *op {
                    "<" => l < r,
                    "<=" => l <= r,
                    "==" => l == r,
                    "!=" => l != r,
                    ">" => l > r,
                    _ => l >= r,
                }
            }
        })
    }

    fn block(&mut self, b: &[Stmt]) -> Result<(), Stop> {
        for s in b {
            self.steps += 1;
            assert!(self.steps < 100_000, "the generator made a program that is too slow");
            match s {
                Stmt::Declare(v, e) | Stmt::Assign(v, e) => self.values[*v] = self.expr(e)?,
                Stmt::Compound(v, op, e) => {
                    // the variable is read before evaluating the right side
                    let l = self.values[*v];
                    let r = self.expr(e)?;
                    self.values[*v] = arithmetic(op, l, r)?;
                }
                Stmt::Print(a, b) => {
                    let a = self.expr(a)?;
                    let b = self.expr(b)?;
                    self.lines.push(format!("v {a} {b}"));
                }
                Stmt::If(c, then, other) => {
                    let c = self.cond(c)?;
                    self.block(if c { then } else { other })?;
                }
                Stmt::For(v, from, to, body) => {
                    let from = self.expr(from)?;
                    let to = self.expr(to)?;
                    for i in from..to {
                        self.values[*v] = i;
                        if !self.iteration(body)? {
                            break;
                        }
                    }
                }
                Stmt::While(w, n, body) | Stmt::Loop(w, n, body) => {
                    self.values[*w] = 0;
                    loop {
                        if self.values[*w] == *n {
                            // `loop` counts once more before leaving
                            self.values[*w] += i64::from(matches!(s, Stmt::Loop(..)));
                            break;
                        }
                        self.values[*w] += 1;
                        if !self.iteration(body)? {
                            break;
                        }
                    }
                }
                Stmt::Break => return Err(Stop::Break),
                Stmt::Continue => return Err(Stop::Continue),
                Stmt::Return(e) => return Err(Stop::Return(self.expr(e)?)),
            }
        }
        Ok(())
    }

    /// One iteration; `false` if it left the loop.
    fn iteration(&mut self, body: &[Stmt]) -> Result<bool, Stop> {
        match self.block(body) {
            Err(Stop::Break) => Ok(false),
            Ok(()) | Err(Stop::Continue) => Ok(true),
            Err(stop) => Err(stop),
        }
    }
}

/// What the case must write, and the error that ends it, if there is one.
struct Expected {
    out: String,
    err: Option<&'static str>,
    returned_early: bool,
}

fn interpret(c: &Case) -> Expected {
    let mut run = Run { values: vec![0; c.vars.len()], lines: Vec::new(), steps: 0 };
    run.values[..6].copy_from_slice(&[0, c.arg, 1, -2, 3, 21]);
    let (mut err, mut returned_early) = (None, false);
    match run.block(&c.body) {
        Ok(()) => {
            let v: Vec<String> = run.values[..5].iter().map(i64::to_string).collect();
            run.lines.push(format!("end {}", v.join(" ")));
            run.lines.push(format!("case {}: {}", c.id, run.values[1]));
        }
        Err(Stop::Return(v)) => {
            returned_early = true;
            run.lines.push(format!("case {}: {v}", c.id));
        }
        Err(Stop::Error(e)) => err = Some(e),
        Err(_) => unreachable!("`break` and `continue` are only generated inside loops"),
    }
    Expected { out: run.lines.iter().map(|l| format!("{l}\n")).collect(), err, returned_early }
}

// --------------------------------------------------------------------- tests

fn cases(n: usize, seed: u64) -> Vec<(Case, Expected)> {
    (0..n)
        .map(|i| {
            let c = Case::new(i, seed.wrapping_mul(i as u64 + 3));
            let e = interpret(&c);
            (c, e)
        })
        .collect()
}

/// The cases that end well, many per program; each one that ends in an error, in its own.
fn programs(cases: &[(Case, Expected)]) -> Vec<(String, String, Option<&'static str>)> {
    let (good, bad): (Vec<_>, Vec<_>) = cases.iter().partition(|(_, e)| e.err.is_none());
    let mut out = Vec::new();
    for chunk in good.chunks(50) {
        let all: Vec<&Case> = chunk.iter().map(|(c, _)| c).collect();
        out.push((program(&all), chunk.iter().map(|(_, e)| e.out.as_str()).collect(), None));
    }
    out.extend(bad.iter().map(|(c, e)| (program(&[c]), e.out.clone(), e.err)));
    out
}

/// The source of the case where the output starts to differ, instead of the whole program.
fn culprit(cases: &[(Case, Expected)], o: &Output, out: &str) -> String {
    let got = stdout(o);
    let same = got.lines().zip(out.lines()).take_while(|(a, b)| a == b).count();
    let id = out.lines().skip(same).find_map(|l| l.strip_prefix("case ")?.split(':').next()?.parse::<usize>().ok());
    match id.and_then(|id| cases.iter().find(|(c, _)| c.id == id)) {
        Some((c, _)) => program(&[c]),
        None => "(after the last complete case)".to_string(),
    }
}

/// Which configurations run a program: all of them if it has many cases, two if it has only one.
fn configs(program: usize, err: Option<&str>) -> Vec<&'static Config> {
    match err {
        None => CONFIGS.iter().collect(),
        Some(_) => vec![&CONFIGS[program % 11], &CONFIGS[(program + 4) % 11]],
    }
}

#[test]
fn random_programs_match_the_oracle_in_the_jit() {
    let dir = Scratch::new("gen_jit");
    let cases = cases(200, 0xA24BAED4963EE407);
    for (i, (src, out, err)) in programs(&cases).iter().enumerate() {
        let f = dir.write(&format!("g{i}.fg"), src);
        for c in configs(i, *err) {
            let o = fogu("jit", c.flags, &f);
            assert_result(&o, out, *err, || match err {
                None => format!("{:?}\n{}", c.flags, culprit(&cases, &o, out)),
                Some(_) => format!("{:?}\n{src}", c.flags),
            });
        }
    }
}

#[test]
fn random_programs_match_the_oracle_in_native_code() {
    let cases = cases(200, 0x2545F4914F6CDD1D);
    let mut native = Native::new("gen");
    let mut runs = Vec::new();
    for (i, (src, out, err)) in programs(&cases).into_iter().enumerate() {
        for c in configs(i, err) {
            runs.push((native.add(&src, c), c, src.clone(), out.clone(), err));
        }
    }
    let exe = native.link();
    for (n, c, src, out, err) in runs {
        let o = exe.run(n);
        assert_result(&o, &out, err, || match err {
            None => format!("{:?}\n{}", c.flags, culprit(&cases, &o, &out)),
            Some(_) => format!("{:?}\n{src}", c.flags),
        });
    }
}

#[test]
fn writes_to_generated_constants_are_always_rejected() {
    let mut rejected = 0;
    for (i, (case, _)) in cases(60, 0xD1B54A32D192ED03).iter().enumerate() {
        let src = program(&[case]);
        let lines: Vec<&str> = src.lines().collect();
        for (n, line) in lines.iter().enumerate() {
            // a write right after each `const` and at the start of each `for`
            let text = line.trim_start();
            let Some(rest) = text.strip_prefix("const ").or_else(|| text.strip_prefix("for ")) else { continue };
            let name = rest.split(' ').next().unwrap();
            let op = ["=", "+=", "-=", "*=", "/=", "%="][(i + n) % 6];
            let with = |declaration: &str| {
                let write = format!("{name} {op} 2");
                [&lines[..n], &[declaration, write.as_str()], &lines[n + 1..]].concat().join("\n")
            };
            let bad = with(line);
            let Err(e) = fogu::frontend::compile(&bad, "t.fg") else { panic!("accepted `{name} {op} 2`:\n{bad}") };
            assert!(e.contains(&format!("error: cannot assign to the constant '{name}'")), "{e}");
            assert!(e.contains(&format!("--> t.fg:{}:", n + 2)), "{e}");
            rejected += 1;
            // with `let` instead of `const`, the same program is accepted
            if text.starts_with("const ") {
                let good = with(&line.replacen("const ", "let ", 1));
                fogu::frontend::compile(&good, "t.fg").unwrap_or_else(|e| panic!("{e}\n{good}"));
            }
        }
    }
    assert!(rejected >= 150, "{rejected}");
}

#[test]
fn the_generator_exercises_the_whole_language_of_the_oracle() {
    let cases = cases(200, 0xA24BAED4963EE407);
    let texts: Vec<String> = cases.iter().map(|(c, _)| c.text()).collect();
    for piece in [
        "    loop {", "    while ", "    for ", "    break\n", "    continue\n", " ? ", "tap(", " && ", " || ", "!(", " ** ", " / ", " % ",
        "+= ", "-= ", "*= ", "/= ", "%= ", "} else {", "const k", "\n        let a = ", "(p: int): int", "(p) {", "= -", "g = ",
    ] {
        let n = texts.iter().filter(|t| t.contains(piece)).count();
        assert!(n >= 10, "only {n} of 200 programs contain {piece:?}");
    }
    let count = |p: fn(&Expected) -> bool| cases.iter().filter(|(_, e)| p(e)).count();
    assert!(count(|e| e.returned_early) >= 10, "{}", count(|e| e.returned_early));
    assert!(count(|e| e.err == Some(OVERFLOW)) >= 5, "{}", count(|e| e.err == Some(OVERFLOW)));
    assert!(count(|e| e.err == Some("division by zero")) >= 3, "{}", count(|e| e.err == Some("division by zero")));
    let different: std::collections::HashSet<&str> = cases.iter().map(|(_, e)| e.out.as_str()).collect();
    assert!(different.len() >= 190, "the results are not diverse: {}", different.len());
}

// --------------------------------------------------------------- sized types

/// Smallest and largest value of each integer type.
const TYPES: [(&str, i128, i128); 8] = [
    ("i8", i8::MIN as i128, i8::MAX as i128),
    ("i16", i16::MIN as i128, i16::MAX as i128),
    ("i32", i32::MIN as i128, i32::MAX as i128),
    ("int", i64::MIN as i128, i64::MAX as i128),
    ("u8", 0, u8::MAX as i128),
    ("u16", 0, u16::MAX as i128),
    ("u32", 0, u32::MAX as i128),
    ("u64", 0, u64::MAX as i128),
];

/// Every pair of interesting values of every type, with every operator, compared with Rust's `i128`.
#[test]
fn arithmetic_and_conversions_of_sized_types_match_rust() {
    let mut functions = String::new();
    let (mut calls, mut out) = (String::new(), String::new());
    let mut failing: Vec<(String, &str)> = Vec::new();
    for (t, min, max) in TYPES {
        for (name, op) in [("add", "+"), ("sub", "-"), ("mul", "*"), ("div", "/"), ("rem", "%")] {
            writeln!(functions, "fn {name}_{t}(x: {t}, y: {t}): {t} {{ return x {op} y }}").unwrap();
        }
        writeln!(functions, "fn cmp_{t}(x: {t}, y: {t}) {{ print(x < y, x <= y, x == y, x != y, x > y, x >= y) }}").unwrap();
        for (u, ..) in TYPES {
            writeln!(functions, "fn {t}_to_{u}(x: {t}): {u} {{ return {u}(x) }}").unwrap();
        }
        let mut values = vec![min, 1, 7, max / 2 + 1, max];
        if min < 0 {
            values.extend([0, -1]);
        }
        let mut errors: Vec<(&str, &str)> = Vec::new();
        for &x in &values {
            for &y in &values {
                writeln!(calls, "    cmp_{t}({x}, {y})").unwrap();
                writeln!(out, "{} {} {} {} {} {}", x < y, x <= y, x == y, x != y, x > y, x >= y).unwrap();
                for (name, r) in [
                    ("add", Some(x + y)),
                    ("sub", Some(x - y)),
                    ("mul", x.checked_mul(y)), // the product of two `u64` may not fit in `i128`
                    ("div", x.checked_div(y)),
                    ("rem", x.checked_rem(y)),
                ] {
                    let err = match r {
                        Some(r) if min <= r && r <= max => {
                            writeln!(calls, "    print(\"{t} {name}\", {name}_{t}({x}, {y}))").unwrap();
                            writeln!(out, "{t} {name} {r}").unwrap();
                            continue;
                        }
                        None if y == 0 => "division by zero",
                        _ => OVERFLOW,
                    };
                    // one program per type, operator and error
                    if !errors.contains(&(name, err)) {
                        errors.push((name, err));
                        failing.push((format!("fn f(x: {t}, y: {t}): {t} {{ return {name}_{t}(x, y) }}\nfn main() {{\n    print(\"before\")\n    print(f({x}, {y}))\n}}\n"), err));
                    }
                }
            }
            for (u, low, high) in TYPES {
                // keeps the low bits
                let size = high - low + 1;
                let r = (x - low).rem_euclid(size) + low;
                writeln!(calls, "    print(\"{t} to {u}\", {t}_to_{u}({x}))").unwrap();
                writeln!(out, "{t} to {u} {r}").unwrap();
            }
        }
    }
    assert!(failing.len() >= 30, "{}", failing.len());
    let src = format!("{functions}\nfn main() {{\n{calls}}}\n");
    let dir = Scratch::new("sized");
    let f = dir.write("sized.fg", &src);
    for c in &CONFIGS {
        assert_result(&fogu("jit", c.flags, &f), &out, None, || format!("{:?}", c.flags));
    }
    // the errors, in one configuration each, and all of it in native code
    let mut native = Native::new("sized");
    let all = [native.add(&src, &CONFIGS[0]), native.add(&src, &CONFIGS[8])];
    let mut runs = Vec::new();
    for (i, (main, err)) in failing.iter().enumerate() {
        let src = format!("{functions}\n{main}");
        let c = &CONFIGS[i % CONFIGS.len()];
        let f = dir.write("error.fg", &src);
        assert_result(&fogu("jit", c.flags, &f), "before\n", Some(err), || format!("{:?}\n{main}", c.flags));
        runs.push((native.add(&src, c), main, err));
    }
    let exe = native.link();
    for n in all {
        assert_result(&exe.run(n), &out, None, String::new);
    }
    for (n, main, err) in runs {
        assert_result(&exe.run(n), "before\n", Some(err), || main.clone());
    }
}
