//! AST of the language.

use crate::diag::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    /// `a ?? b`.
    Coalesce,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        use BinOp::*;
        match self {
            Add => "+",
            Sub => "-",
            Mul => "*",
            Div => "/",
            Rem => "%",
            Pow => "**",
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            And => "&&",
            Or => "||",
            BitAnd => "&",
            BitOr => "|",
            BitXor => "^",
            Shl => "<<",
            Shr => ">>",
            Coalesce => "??",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Int(u64),
    Float(f64),
    Str(String),
    Bool(bool),
    Var(String),
    /// Pieces of a template string: text or expression.
    Template(Vec<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    /// What an arm of `match` gives a name to: a copy of a number, a look at what has an owner.
    Look(Box<Expr>),
    /// `~a`.
    Flip(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    /// `&x` and `&mut x`.
    Ref(bool, Box<Expr>),
    /// `*p`.
    Deref(Box<Expr>),
    Nil,
    Field(Box<Expr>, String),
    MethodCall(Box<Expr>, String, Vec<Expr>),
    /// `new Name(args)`.
    New(String, Vec<Expr>),
    /// `[a, b]`.
    List(Vec<Expr>),
    /// `{key: value}`.
    Map(Vec<(Expr, Expr)>),
    Index(Box<Expr>, Box<Expr>),
    /// `f()?`: propagates the error.
    Try(Box<Expr>),
    /// `<-ch`.
    Recv(Box<Expr>),
    /// `chan<T>(n)` or `chan(n)`.
    MakeChan(Option<(String, Span)>, Option<Box<Expr>>),
    Duration(u64),
    /// `table["f"](x)`: the function comes from an expression.
    CallValue(Box<Expr>, Vec<Expr>),
    /// `fn(x: int): int { ... }`, a function as a value.
    Lambda(Box<Function>),
    /// `a?.b.c()`: the object, the name that it has in the rest, and the rest.
    Chain(Box<Expr>, String, Box<Expr>),
    /// Statements that give a value; the last one is `Give`.
    Block(Vec<Stmt>),
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    Let { name: String, mutable: bool, ty: Option<(String, Span)>, init: Expr },
    /// `op` is `None` for `=`, and the operator for `+=`, `-=`, ...
    Assign { name: String, op: Option<BinOp>, value: Expr },
    Expr(Expr),
    If { cond: Expr, then: Vec<Stmt>, els: Vec<Stmt> },
    While { cond: Expr, body: Vec<Stmt> },
    Loop { body: Vec<Stmt> },
    /// `for v in start..end`; `v` may be `_`.
    For { var: String, start: Expr, end: Expr, body: Vec<Stmt> },
    Block(Vec<Stmt>),
    /// `fn name(...) { ... }` inside another function: it sees the variables around it.
    Fn(Box<Function>),
    Unsafe(Vec<Stmt>),
    /// `*p = v`; `target` is the pointer.
    AssignThrough { target: Expr, op: Option<BinOp>, value: Expr },
    /// `obj.field = v`.
    AssignField { object: Expr, field: String, op: Option<BinOp>, value: Expr },
    /// `obj[i] = v`.
    AssignIndex { object: Expr, index: Expr, op: Option<BinOp>, value: Expr },
    /// `for x in list` and `for i, x in list`.
    ForIn { index: Option<String>, var: String, list: Expr, body: Vec<Stmt> },
    Break,
    Continue,
    Return(Option<Expr>),
    /// `return value, error`.
    ReturnPair(Expr, Expr),
    /// `const v, err = f()`.
    LetPair { value: String, error: String, mutable: bool, init: Expr },
    /// `fg f()`: launches a task.
    Spawn(Expr),
    /// `ch <- v`.
    Send { channel: Expr, value: Expr },
    /// `defer f(x)` or `defer { ... }`: for when the function ends.
    Defer { body: Vec<Stmt>, call: bool },
    /// The value of an `ExprKind::Block`.
    Give(Expr),
    Select { cases: Vec<SelectCase>, default: Option<Vec<Stmt>> },
}

#[derive(Debug, Clone)]
pub enum SelectOp {
    /// `case v = <-ch:` or `case <-ch:`.
    Receive { var: Option<String>, channel: Expr },
    /// `case ch <- v:`.
    Send { channel: Expr, value: Expr },
    /// `case <-timeout(d):`.
    Timeout(Expr),
}

#[derive(Debug, Clone)]
pub struct SelectCase {
    pub op: SelectOp,
    pub body: Vec<Stmt>,
    pub span: Span,
}

impl Expr {
    /// The expressions directly inside this one; not those of `body`.
    pub fn children(&self) -> Vec<&Expr> {
        use ExprKind::*;
        match &self.kind {
            Int(_) | Float(_) | Str(_) | Bool(_) | Var(_) | Nil | Duration(_) | Lambda(_) | Block(_) => Vec::new(),
            Template(v) | Call(_, v) | New(_, v) | List(v) => v.iter().collect(),
            Neg(a) | Not(a) | Flip(a) | Look(a) | Ref(_, a) | Deref(a) | Field(a, _) | Try(a) | Recv(a) => vec![a],
            Binary(_, a, b) | Index(a, b) | Chain(a, _, b) => vec![a, b],
            Ternary(a, b, c) => vec![a, b, c],
            MethodCall(a, _, v) | CallValue(a, v) => std::iter::once(&**a).chain(v).collect(),
            Map(v) => v.iter().flat_map(|(k, a)| [k, a]).collect(),
            MakeChan(_, n) => n.iter().map(|n| &**n).collect(),
        }
    }

    /// Reading it again gives the same, and costs little.
    pub fn is_simple(&self) -> bool {
        use ExprKind::*;
        match &self.kind {
            Int(_) | Float(_) | Str(_) | Bool(_) | Var(_) | Nil => true,
            Field(o, _) => o.is_simple(),
            Index(o, i) => o.is_simple() && i.is_simple(),
            _ => false,
        }
    }

    /// The statements inside it.
    pub fn body(&self) -> &[Stmt] {
        match &self.kind {
            ExprKind::Lambda(f) => &f.body,
            ExprKind::Block(body) => body,
            _ => &[],
        }
    }
}

impl Stmt {
    /// The expressions directly in this statement, and the blocks inside it; not the body of a function.
    pub fn parts(&self) -> (Vec<&Expr>, Vec<&[Stmt]>) {
        use StmtKind::*;
        match &self.kind {
            Break | Continue | Return(None) | Fn(_) => (Vec::new(), Vec::new()),
            Let { init: e, .. } | LetPair { init: e, .. } | Assign { value: e, .. } | Expr(e) | Return(Some(e)) | Spawn(e) | Give(e) => (vec![e], Vec::new()),
            If { cond, then, els } => (vec![cond], vec![then, els]),
            While { cond, body } => (vec![cond], vec![body]),
            Loop { body } | Block(body) | Unsafe(body) | Defer { body, .. } => (Vec::new(), vec![body]),
            For { start, end, body, .. } => (vec![start, end], vec![body]),
            ForIn { list, body, .. } => (vec![list], vec![body]),
            AssignThrough { target: a, value: b, .. } | AssignField { object: a, value: b, .. } | ReturnPair(a, b) | Send { channel: a, value: b } => {
                (vec![a, b], Vec::new())
            }
            AssignIndex { object, index, value, .. } => (vec![object, index, value], Vec::new()),
            Select { cases, default } => {
                let exprs = cases.iter().flat_map(|c| match &c.op {
                    SelectOp::Receive { channel, .. } => vec![channel],
                    SelectOp::Send { channel, value } => vec![channel, value],
                    SelectOp::Timeout(d) => vec![d],
                });
                (exprs.collect(), cases.iter().map(|c| &c.body[..]).chain(default.as_deref()).collect())
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: Option<(String, Span)>,
    /// The interface in its type, which the checker moves here: it takes any type that satisfies it.
    pub needs: Option<(String, Span)>,
    /// `p = e`: its value when the call does not give one.
    pub default: Option<Expr>,
    /// `...p`: a list of the arguments from here on.
    pub rest: bool,
    pub span: Span,
}

impl Param {
    pub fn new(name: String, ty: Option<(String, Span)>, span: Span) -> Param {
        Param { name, ty, needs: None, default: None, rest: false, span }
    }
}

#[derive(Debug, Clone)]
pub struct Function {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<(String, Span)>,
    /// The same as in a parameter, for what it returns.
    pub needs: Option<(String, Span)>,
    pub body: Vec<Stmt>,
    /// `(x) => value`: the body is only the `return` of the value.
    pub short: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FieldDecl {
    pub name: String,
    pub ty: Option<(String, Span)>,
    pub needs: Option<(String, Span)>,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Struct {
    pub name: String,
    pub fields: Vec<FieldDecl>,
    /// `embed Other`: it has its fields and methods.
    pub embeds: Vec<(String, Span)>,
    /// The `new` method.
    pub ctor: Option<Function>,
    pub methods: Vec<Function>,
    pub span: Span,
}

/// `extern fn`: a C function.
#[derive(Debug, Clone)]
pub struct Extern {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<(String, Span)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub structs: Vec<Struct>,
    /// Their methods have no body.
    pub interfaces: Vec<Struct>,
    pub externs: Vec<Extern>,
    pub functions: Vec<Function>,
    /// What runs at the top level; in the linked program, followed by the body of `main` if it starts there.
    pub main: Vec<Stmt>,
    /// Its top level has more than declarations: it runs in order, and `main` is a function like the others.
    pub script: bool,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    /// The text that belongs to the standard modules, in the linked program.
    pub standard: Vec<Span>,
    /// The number of the module `fogu:prelude`, if the program may need it.
    pub prelude: Option<usize>,
    /// The file of each module: `x$m2` is from the third one.
    pub modules: Vec<String>,
    /// Names used in the functions without a name: a top-level variable with one of them is a global.
    pub inner_names: std::collections::HashSet<String>,
    /// The `const` of the imported modules: text in them is copied by who reads it, and never moved.
    pub constants: std::collections::HashSet<String>,
}

/// `import d from "p"`, `import * as n from "p"`, `import { a, b as c } from "p"`.
#[derive(Debug, Clone)]
pub struct Import {
    pub path: String,
    pub span: Span,
    pub default: Option<(String, Span)>,
    pub namespace: Option<(String, Span)>,
    /// (name in the module, local name, position)
    pub names: Vec<(String, String, Span)>,
}

#[derive(Debug, Clone)]
pub enum Export {
    /// `export fn f`, `export { a as b }`, `export default f`.
    Local { name: String, exported: String, span: Span },
    /// `export { a as b } from "p"`; with `names` as `None`, `export * from "p"`.
    From { path: String, names: Option<Vec<(String, String)>>, span: Span },
}
