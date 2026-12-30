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
    /// `~a`.
    Flip(Box<Expr>),
    /// What an arm of `match` gives a name to: a copy of a number, a look at what has an owner.
    Look(Box<Expr>),
    /// Statements that give a value; the last one is `Give`.
    Block(Vec<Stmt>),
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
    /// `fg f()` as a value: the handle of the task.
    Fg(Box<Expr>),
    /// The same for a call of a `sync.Worker`; only the checker writes it.
    Work(Box<Expr>),
    /// `<-ch`, or `<-t` of a task.
    Recv(Box<Expr>),
    /// `chan<T>(n)` or `chan(n)`.
    MakeChan(Option<(String, Span)>, Option<Box<Expr>>),
    Duration(u64),
    /// `table["f"](x)`: the function comes from an expression.
    CallValue(Box<Expr>, Vec<Expr>),
    /// `fn(x: int): int { ... }`, a function as a value.
    Lambda(Box<Function>),
    /// `x is T`: the member of a union, or `nil`, that the value is.
    Is(Box<Expr>, (String, Span)),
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
    /// `defer f(x)` or `defer { ... }`: for when the function ends.
    Defer { body: Vec<Stmt>, call: bool },
    /// The value of an `ExprKind::Block`.
    Give(Expr),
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
    /// `fn name() { ... }` inside a function.
    Fn(Box<Function>),
    Return(Option<Expr>),
    /// `return value, error`.
    ReturnPair(Expr, Expr),
    /// `const v, err = f()`.
    LetPair { value: String, error: String, mutable: bool, init: Expr },
    /// `fg f()`: launches a task.
    Spawn(Expr),
    /// `ch <- v`.
    Send { channel: Expr, value: Expr },
    Select { cases: Vec<SelectCase>, default: Option<Vec<Stmt>> },
}

#[derive(Debug, Clone)]
pub enum SelectOp {
    /// `case v = <-ch:` or `case <-ch:`; `case v, err = <-t:` for a task that can fail.
    Receive { var: Option<String>, error: Option<String>, channel: Expr },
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

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: Option<(String, Span)>,
    /// The interface in its type, which the checker moves here: it takes any type that satisfies it.
    pub needs: Option<(String, Span)>,
    /// What it has when a call does not give it.
    pub default: Option<Expr>,
    /// `...xs: int`: a list with the arguments from here on.
    pub rest: bool,
    pub span: Span,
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
    /// A `shared struct`, which is a channel with a name and methods, and whether it is written `Name<T>`.
    pub shared: Option<bool>,
    pub span: Span,
}

/// `extern fn`: a C function.
#[derive(Debug, Clone)]
pub struct Extern {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<(String, Span)>,
    /// `extern blocking fn`: it runs in another thread, and the other tasks go on.
    pub blocking: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub structs: Vec<Struct>,
    /// Their methods have no body.
    pub interfaces: Vec<Struct>,
    pub externs: Vec<Extern>,
    pub functions: Vec<Function>,
    /// `extern fn` with a body: the function, and the name by which C calls it.
    pub for_c: Vec<(String, String, Span)>,
    /// Top-level `let` and `const`; in the linked program, followed by the body of `main`.
    pub main: Vec<Stmt>,
    /// The first statement at the top level that is not a declaration: the file is itself the program.
    pub script: Option<Span>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    /// The text that belongs to the standard modules, in the linked program.
    pub standard: Vec<Span>,
    /// The number of the module `fogu:prelude`, if the program may need it.
    pub prelude: Option<usize>,
    /// The file of each module: `x$m2` is from the third one.
    pub modules: Vec<String>,
    /// Where the `{` of each `[]int{1, 2}` starts, for `fogu fmt`.
    pub list_braces: std::collections::HashSet<usize>,
    /// Names used in the functions without a name: a top-level variable with one of them is a global.
    pub inner_names: std::collections::HashSet<String>,
    /// The `const` of the imported modules: text in them is copied by who reads it, and never moved.
    pub constants: std::collections::HashSet<String>,
    /// The exported top-level variables of every module (by their names in the linked program): who
    /// reads them is outside the module.
    pub exported_vars: std::collections::HashSet<String>,
    /// The names that arms of `match` give to any value: if one is an imported constant, the file is read again.
    pub arms: std::collections::HashSet<String>,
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

impl Expr {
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
}
