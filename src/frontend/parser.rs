//! Recursive descent parser, with Fogu 0.8's precedences and line rules.

use super::ast::*;
use super::lexer::{Part, Tok, Token};
use crate::diag::{Diagnostic, Span};
use std::collections::{HashMap, HashSet};

type R<T> = Result<T, Diagnostic>;

const KEYWORDS: [&str; 26] =
    ["import", "export", "chan", "struct", "interface", "embed", "new", "self", "extern", "unsafe", "nil", "let", "const", "fn", "if", "else", "while", "for", "in", "break", "continue", "return", "match", "defer", "true", "false"];

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
    depth: usize,
    /// What was decided for the `?` at each position: deciding reads ahead, and nested ones repeat.
    tries: HashMap<usize, bool>,
    /// The `?.` that were a `?` and a `.`.
    split: HashSet<usize>,
    /// For `Program::list_braces`.
    list_braces: HashSet<usize>,
    /// For `Program::inner_names`.
    inner_names: HashSet<String>,
    /// In a block that gives a value, which `return` cannot leave, nor `break` outside a loop of its own.
    value: bool,
    value_loop: bool,
    /// How many functions are around this point.
    functions: usize,
    /// The names that the arms of `match` give to its value. With `None`, a declaration hides the name.
    aliases: Vec<(String, Option<Expr>)>,
    /// In a pattern of `match`, where `|` separates the alternatives.
    pattern: bool,
    /// The constants of the file: an arm of `match` with the name of one is for its value.
    constants: HashSet<String>,
    /// For `Program::arms`.
    arms: HashSet<String>,
}

/// Where to go back to, after reading ahead.
struct Mark {
    pos: usize,
    depth: usize,
    aliases: usize,
    /// `value`, `value_loop` and `pattern`: what fails ahead leaves them as they are.
    inside: (bool, bool, bool),
}

const NO_NAME: &str = "this function has no name, and nothing uses it: fn name(...) { ... }, or const f = fn(...) { ... }";

const MAX_DEPTH: usize = 200;

/// For a statement that begins with a word of another language: how it is written here.
fn foreign_word(word: &str) -> Option<&'static str> {
    Some(match word {
        "class" => "a type with fields and methods is a `struct Name { ... }`",
        "function" | "func" | "def" => "a function is `fn name(...) { ... }`",
        "async" | "await" => "there is no `async` nor `await`: a call waits for its result, and `fg f()` runs it at the same time",
        "throw" | "raise" => "an error is a value that a function returns: `return nil, error(\"...\")`",
        "try" | "catch" => "an error is a value: `const v, err = f()`, or `f()?` to pass it on",
        "switch" => "write `match value { ... }`",
        "var" => "a variable is `let x = ...`, or `const x = ...` if it does not change",
        _ => return None,
    })
}

/// The level of `==` in `Parser::operator`.
const EQUALITY: u8 = 4;

pub fn parse(toks: Vec<Token>) -> R<Program> {
    parse_with(toks, HashSet::new())
}

/// `imported`: the names of the file that are constants of other modules.
pub fn parse_with(toks: Vec<Token>, imported: HashSet<String>) -> R<Program> {
    let mut constants = imported;
    constants.extend(constants_of(&toks));
    let mut p = Parser { constants, ..Parser::new(toks) };
    let mut prog = Program { structs: Vec::new(), interfaces: Vec::new(), externs: Vec::new(), functions: Vec::new(), for_c: Vec::new(), main: Vec::new(), script: None, imports: Vec::new(), exports: Vec::new(), standard: Vec::new(), prelude: None, modules: Vec::new(), list_braces: HashSet::new(), inner_names: HashSet::new(), constants: HashSet::new(), exported_vars: HashSet::new(), arms: HashSet::new() };
    loop {
        p.semicolons();
        if p.peek() == &Tok::Eof {
            prog.list_braces = p.list_braces;
            prog.inner_names = p.inner_names;
            prog.arms = p.arms;
            return Ok(prog);
        }
        if p.is_word("import") {
            prog.imports.push(p.import()?);
        } else if p.is_word("export") {
            p.export(&mut prog)?;
        } else if p.is_word("struct") {
            prog.structs.push(p.struct_decl()?);
        } else if p.is_word("interface") {
            prog.interfaces.push(p.interface_decl()?);
        } else if p.at_shared() {
            prog.structs.push(p.shared_decl()?);
        } else if p.is_word("extern") {
            p.extern_fn(&mut prog)?;
        } else if p.is_word("fn") {
            prog.functions.push(p.function()?);
        } else {
            let s = p.statement()?;
            if !matches!(s.kind, StmtKind::Let { .. } | StmtKind::LetPair { .. }) {
                prog.script.get_or_insert(s.span);
            }
            prog.main.push(s);
        }
    }
}

/// The names of the `const` at the top level, also of those that are declared after their use.
fn constants_of(toks: &[Token]) -> HashSet<String> {
    let mut depth = 0;
    let mut found = HashSet::new();
    for (i, t) in toks.iter().enumerate() {
        match &t.tok {
            Tok::Punct("(" | "[" | "{") => depth += 1,
            Tok::Punct(")" | "]" | "}") => depth -= 1,
            Tok::Ident(word) if word == "const" && depth == 0 => {
                // `const a = ...`, `const value, err = ...`
                let mut at = i + 1;
                while let Some(Tok::Ident(name)) = toks.get(at).map(|t| &t.tok) {
                    found.insert(name.clone());
                    if toks.get(at + 1).map(|t| &t.tok) != Some(&Tok::Punct(",")) {
                        break;
                    }
                    at += 2;
                }
            }
            _ => {}
        }
    }
    found.remove("_");
    found
}

/// Is it written as the types of the standard modules?
/// The body that `list_with_type` makes?
fn typed_list(body: &[Stmt]) -> bool {
    matches!(body.first(), Some(Stmt { kind: StmtKind::Let { name, .. }, .. }) if name == "$list")
}

fn is_type_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_uppercase())
}

impl Parser {
    fn new(toks: Vec<Token>) -> Parser {
        Parser {
            toks,
            pos: 0,
            depth: 0,
            tries: HashMap::new(),
            split: HashSet::new(),
            list_braces: HashSet::new(),
            inner_names: HashSet::new(),
            value: false,
            value_loop: false,
            functions: 0,
            aliases: Vec::new(),
            pattern: false,
            constants: HashSet::new(),
            arms: HashSet::new(),
        }
    }
    fn mark(&self) -> Mark {
        Mark { pos: self.pos, depth: self.depth, aliases: self.aliases.len(), inside: (self.value, self.value_loop, self.pattern) }
    }
    fn back(&mut self, to: Mark) {
        (self.pos, self.depth) = (to.pos, to.depth);
        (self.value, self.value_loop, self.pattern) = to.inside;
        self.aliases.truncate(to.aliases);
    }
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }
    fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].tok
    }
    fn span(&self) -> Span {
        self.toks[self.pos].span
    }
    fn nl(&self) -> bool {
        self.toks[self.pos].nl
    }
    fn prev_span(&self) -> Span {
        self.toks[self.pos.saturating_sub(1)].span
    }
    fn bump(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }
    fn is(&self, p: &str) -> bool {
        matches!(self.peek(), Tok::Punct(x) if *x == p)
    }
    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), Tok::Ident(x) if x == w)
    }
    fn eat(&mut self, p: &str) -> bool {
        let r = self.is(p);
        if r {
            self.bump();
        }
        r
    }
    fn eat_word(&mut self, w: &str) -> bool {
        let r = self.is_word(w);
        if r {
            self.bump();
        }
        r
    }
    fn error<T>(&self, msg: impl Into<String>) -> R<T> {
        let e = Diagnostic::new(msg, self.span());
        Err(match self.advice() {
            Some(note) => e.with_note(note),
            None => e,
        })
    }
    /// What to write, where the program has something of another language that cannot be read here.
    fn advice(&self) -> Option<&'static str> {
        let before = |p: &str| self.pos > 0 && matches!(self.toks[self.pos - 1].tok, Tok::Punct(x) if x == p);
        let touches = || self.pos > 0 && self.toks[self.pos - 1].span.end == self.span().start;
        match self.peek() {
            Tok::Punct("=") if (before("==") || before("!=")) && touches() => Some("`==` and `!=` compare the values: there is no `===`"),
            Tok::Punct("=") => Some("an assignment has no value of its own: write one for each variable, and `==` to compare"),
            Tok::Punct("+") if before("+") && touches() => Some("write `x += 1`"),
            Tok::Punct("..") => Some("a range is not a value: it goes in `for i in 0..n`"),
            Tok::Punct("...") => Some("`...` is only for the last parameter of a function"),
            Tok::Punct("{") if self.pos > 0 && matches!(&self.toks[self.pos - 1].tok, Tok::Ident(w) if w == "const" || w == "let") => {
                Some("give each variable its value: `const a = v.a`")
            }
            Tok::Ident(w) if w == "import" && matches!(self.peek_at(1), Tok::Punct("(")) => {
                Some("a module is imported at the top of the file: `import { name } from \"./file\"`")
            }
            _ => None,
        }
    }
    fn expect(&mut self, p: &str) -> R<()> {
        if self.eat(p) {
            Ok(())
        } else {
            self.error(format!("expected `{p}`"))
        }
    }
    fn semicolons(&mut self) {
        while self.eat(";") {}
    }
    fn ident(&mut self) -> R<(String, Span)> {
        let span = self.span();
        match self.peek().clone() {
            Tok::Ident(s) if KEYWORDS.contains(&s.as_str()) => self.error(format!("`{s}` is a reserved word")),
            Tok::Ident(s) => {
                self.bump();
                Ok((s, span))
            }
            _ => self.error("expected a name"),
        }
    }
    /// After a `.`, also a reserved word is an ordinary name: `o.type`.
    fn member(&mut self) -> R<(String, Span)> {
        match self.peek().clone() {
            Tok::Ident(s) => {
                let span = self.span();
                self.bump();
                Ok((s, span))
            }
            _ => self.ident(),
        }
    }
    fn module_path(&mut self) -> R<String> {
        match self.peek().clone() {
            Tok::Str(s) => {
                self.bump();
                Ok(s)
            }
            _ => self.error("expected the module path, in quotes"),
        }
    }

    fn from_path(&mut self) -> R<String> {
        if !self.eat_word("from") {
            return self.error("expected `from`");
        }
        self.module_path()
    }

    /// `{ a, b as c }`: (name, other name, position). `default` is a name here.
    fn name_list(&mut self) -> R<Vec<(String, String, Span)>> {
        self.expect("{")?;
        let mut out = Vec::new();
        while !self.is("}") {
            let span = self.span();
            let name = if self.eat_word("default") { "default".to_string() } else { self.ident()?.0 };
            let alias = if self.eat_word("as") {
                if self.eat_word("default") { "default".to_string() } else { self.ident()?.0 }
            } else {
                name.clone()
            };
            out.push((name, alias, span));
            if !self.eat(",") {
                break;
            }
        }
        self.expect("}")?;
        Ok(out)
    }

    fn import(&mut self) -> R<Import> {
        let start = self.span();
        self.bump();
        let (mut default, mut namespace, mut names) = (None, None, Vec::new());
        if matches!(self.peek(), Tok::Ident(_)) {
            default = Some(self.ident()?);
        }
        if default.is_none() || self.eat(",") {
            if self.eat("*") {
                if !self.eat_word("as") {
                    return self.error("expected `as`: import * as name from \"...\"");
                }
                namespace = Some(self.ident()?);
            } else if self.is("{") {
                names = self.name_list()?;
                if let Some(n) = names.iter().find(|n| n.1 == "default") {
                    return Err(Diagnostic::new("give the default export a name: { default as name }", n.2));
                }
            } else {
                return self.error("expected a name, `{` or `*` after `import`");
            }
        }
        let path = self.from_path()?;
        let span = start.to(self.prev_span());
        self.eat(";");
        Ok(Import { path, span, default, namespace, names })
    }

    fn export(&mut self, prog: &mut Program) -> R<()> {
        let start = self.span();
        self.bump();
        let local = |name: &str, exported: &str| Export::Local { name: name.to_string(), exported: exported.to_string(), span: start };
        if self.eat("*") {
            let path = self.from_path()?;
            prog.exports.push(Export::From { path, names: None, span: start.to(self.prev_span()) });
        } else if self.is("{") {
            let names = self.name_list()?;
            if self.is_word("from") {
                let path = self.from_path()?;
                let names = names.into_iter().map(|(n, e, _)| (n, e)).collect();
                prog.exports.push(Export::From { path, names: Some(names), span: start.to(self.prev_span()) });
            } else {
                prog.exports.extend(names.iter().map(|(n, e, _)| local(n, e)));
            }
        } else {
            let default = self.eat_word("default");
            let name = if self.is_word("struct") {
                prog.structs.push(self.struct_decl()?);
                prog.structs.last().unwrap().name.clone()
            } else if self.is_word("interface") {
                prog.interfaces.push(self.interface_decl()?);
                prog.interfaces.last().unwrap().name.clone()
            } else if self.at_shared() {
                prog.structs.push(self.shared_decl()?);
                prog.structs.last().unwrap().name.clone()
            } else if self.is_word("extern") {
                self.extern_fn(prog)?
            } else if self.is_word("fn") {
                prog.functions.push(self.function()?);
                prog.functions.last().unwrap().name.clone()
            } else if self.is_word("let") || self.is_word("const") {
                let s = self.statement()?;
                match &s.kind {
                    StmtKind::Let { name, .. } if !default => {
                        prog.exports.push(local(name, name));
                        prog.main.push(s);
                        return Ok(());
                    }
                    StmtKind::LetPair { value, error, .. } if !default => {
                        for n in [value, error].into_iter().filter(|n| *n != "_") {
                            prog.exports.push(local(n, n));
                        }
                        prog.main.push(s);
                        return Ok(());
                    }
                    _ => return Err(Diagnostic::new("'export default' takes a function, a struct or a name", start)),
                }
            } else if default {
                self.ident()?.0
            } else {
                return self.error("expected `fn`, `struct`, `let`, `const`, `extern` or `{` after `export`");
            };
            prog.exports.push(local(&name, if default { "default" } else { &name }));
        }
        self.eat(";");
        Ok(())
    }

    /// A type: `A|B` (or `A||B`, as in Fogu 0.8) joins the members of a union.
    fn type_name(&mut self) -> R<(String, Span)> {
        self.union_type(true, true)
    }

    /// `||` is also a union where it cannot be the operator; the `?` of a member is not read after `is`.
    fn union_type(&mut self, double: bool, optional: bool) -> R<(String, Span)> {
        let (mut name, mut span) = self.member_type(optional)?;
        let mut more = 0;
        while self.is("|") || (double && self.is("||")) {
            self.bump();
            self.enter()?;
            more += 1;
            let (member, at) = self.member_type(optional)?;
            name = format!("{name}|{member}");
            span = span.to(at);
        }
        self.depth -= more;
        Ok((name, span))
    }

    fn member_type(&mut self, optional: bool) -> R<(String, Span)> {
        if self.is_word("nil") {
            let span = self.bump().span;
            return Ok(("nil".to_string(), span));
        }
        let (mut name, mut span) = self.base_type(optional)?;
        if optional && self.eat("?") {
            name.push('?');
            span = span.to(self.prev_span());
        }
        if self.is("[") && !self.nl() && matches!(self.peek_at(1), Tok::Punct("]")) {
            return self.error(format!("the brackets go before the type: []{name}, the same as list<{name}>"));
        }
        Ok((name, span))
    }
    fn base_type(&mut self, optional: bool) -> R<(String, Span)> {
        let start = self.span();
        // prefixes `&`, `&mut`, `*`, `*mut`
        for (punct, times) in [("&", 1), ("*", 1), ("**", 2)] {
            if self.eat(punct) {
                let mutable = self.eat_word("mut");
                self.enter()?;
                // `&int|str` is `(&int)|str`: write `&(int|str)` for a reference to a union
                let (inner, _) = self.member_type(true)?;
                self.depth -= 1;
                let c = &punct[..1];
                let m = if mutable { "mut " } else { "" };
                let text = if times == 2 { format!("**{m}{inner}") } else { format!("{c}{m}{inner}") };
                return Ok((text, start.to(self.prev_span())));
            }
        }
        // `[]T`, which is `list<T>`, and `[N]T`, which is `[T; N]`
        if self.eat("[") {
            if let (Tok::Int(n), Tok::Punct("]")) = (self.peek().clone(), self.peek_at(1)) {
                self.bump();
                self.bump();
                self.enter()?;
                let (inner, _) = self.member_type(optional)?;
                self.depth -= 1;
                return Ok((format!("[{inner};{n}]"), start.to(self.prev_span())));
            }
            let list = self.eat("]");
            self.enter()?;
            // `[]int|str` is a list or a text, and `[](int|str)` a list of either
            let (inner, _) = if list { self.member_type(optional)? } else { self.type_name()? };
            self.depth -= 1;
            if list {
                return Ok((format!("list<{inner}>"), start.to(self.prev_span())));
            }
            self.expect(";")?;
            let Tok::Int(n) = self.peek().clone() else { return self.error("expected the array length") };
            self.bump();
            self.expect("]")?;
            return Ok((format!("[{inner};{n}]"), start.to(self.prev_span())));
        }
        // `(fn(int): int)?`: without the parentheses, what may be nil is the result
        if self.eat("(") {
            self.enter()?;
            let (inner, _) = self.type_name()?;
            self.expect(")")?;
            self.depth -= 1;
            return Ok((format!("({inner})"), start.to(self.prev_span())));
        }
        // `fn(int, &T): (String, error)`
        if self.is_word("fn") {
            self.bump();
            self.expect("(")?;
            self.enter()?;
            let mut params = Vec::new();
            while !self.is(")") {
                params.push(self.type_name()?.0);
                if !self.eat(",") {
                    break;
                }
            }
            self.expect(")")?;
            let ret = match self.eat(":") {
                // the text of the type says that the union is the result
                true => match self.return_type()?.0 {
                    r if outer_bar(&r) => format!(":({r})"),
                    r => format!(":{r}"),
                },
                false => String::new(),
            };
            self.depth -= 1;
            return Ok((format!("fn({}){ret}", params.join(",")), start.to(self.prev_span())));
        }
        if self.eat_word("chan") {
            if !self.eat("<") {
                return self.error("a channel needs its element type: chan<int>");
            }
            self.enter()?;
            let (inner, _) = self.type_name()?;
            self.depth -= 1;
            self.close_angle()?;
            return Ok((format!("chan<{inner}>"), start.to(self.prev_span())));
        }
        let t = self.ident()?;
        if t.0 == "list" && self.eat("<") {
            self.enter()?;
            let (inner, _) = self.type_name()?;
            self.depth -= 1;
            self.close_angle()?;
            return Ok((format!("list<{inner}>"), start.to(self.prev_span())));
        }
        if t.0 == "map" && self.eat("<") {
            self.enter()?;
            let (key, _) = self.type_name()?;
            self.expect(",")?;
            let (value, _) = self.type_name()?;
            self.depth -= 1;
            self.close_angle()?;
            return Ok((format!("map<{key},{value}>"), start.to(self.prev_span())));
        }
        // the handle of a task: `task<int>`, `task<(User, error)>`; `task` alone has no result
        if t.0 == "task" && self.eat("<") {
            self.enter()?;
            let (result, _) = self.return_type()?;
            self.depth -= 1;
            self.close_angle()?;
            return Ok((format!("task<{result}>"), start.to(self.prev_span())));
        }
        let mut t = t;
        while self.eat(".") {
            let (name, span) = self.ident()?;
            t = (format!("{}.{name}", t.0), t.1.to(span));
        }
        if t.0.rsplit('.').next().is_some_and(is_type_name) && self.eat("<") {
            self.enter()?;
            let (inner, _) = self.type_name()?;
            self.depth -= 1;
            self.close_angle()?;
            t = (format!("{}<{inner}>", t.0), start.to(self.prev_span()));
        }
        if self.is("<") {
            return self.error("generic types are not supported yet");
        }
        Ok(t)
    }

    /// A type, or `(T, error)`.
    fn return_type(&mut self) -> R<(String, Span)> {
        let start = self.span();
        let before = self.mark();
        if !self.eat("(") {
            return self.type_name();
        }
        let (value, _) = self.type_name()?;
        // `([]int)?`
        if self.is(")") && matches!(self.peek_at(1), Tok::Punct("?")) {
            self.back(before);
            return self.type_name();
        }
        self.expect(",")?;
        let (error, at) = self.type_name()?;
        if error != "error" {
            return Err(Diagnostic::new("the second result of a function is always 'error'", at));
        }
        self.expect(")")?;
        Ok((format!("({value},error)"), start.to(self.prev_span())))
    }

    /// After a call, `?` propagates the error, unless it opens a `?:`.
    fn is_try(&mut self) -> bool {
        // the parser may read the same place twice
        if self.is("?.") || self.split.contains(&self.pos) {
            return true;
        }
        if !self.is("?") {
            return false;
        }
        if let Some(&known) = self.tries.get(&self.pos) {
            return known;
        }
        let before = self.mark();
        self.bump();
        let ternary = self.expr().is_ok() && self.is(":");
        self.back(before);
        self.tries.insert(self.pos, !ternary);
        !ternary
    }

    /// `>`, or half of a `>>` that closes two types.
    fn close_angle(&mut self) -> R<()> {
        if self.is(">>") {
            self.toks[self.pos].tok = Tok::Punct(">");
            return Ok(());
        }
        self.expect(">")
    }

    /// `select { case ...: ... default: ... }`, after the word `select`.
    fn select(&mut self) -> R<StmtKind> {
        self.expect("{")?;
        self.enter()?;
        let (mut cases, mut default) = (Vec::new(), None);
        loop {
            self.semicolons();
            if self.eat("}") {
                break;
            }
            let start = self.span();
            if self.eat_word("default") {
                if default.is_some() {
                    return self.error("a select has a single default");
                }
                self.expect(":")?;
                default = Some(self.case_body()?);
                continue;
            }
            if !self.eat_word("case") {
                return self.error("expected `case`, `default` or `}`");
            }
            let op = self.select_op()?;
            self.expect(":")?;
            let body = self.case_body()?;
            cases.push(SelectCase { op, body, span: start });
        }
        self.depth -= 1;
        Ok(StmtKind::Select { cases, default })
    }

    fn select_op(&mut self) -> R<SelectOp> {
        let mut error = None;
        let var = match (self.peek(), self.peek_at(1)) {
            (Tok::Ident(_), Tok::Punct("=" | ",")) => {
                let (name, _) = self.ident()?;
                if self.eat(",") {
                    error = Some(self.ident()?.0);
                }
                self.expect("=")?;
                if !self.is("<-") {
                    return self.error("expected `<-`");
                }
                Some(name)
            }
            _ => None,
        };
        if self.eat("<-") {
            if var.is_none() && self.is_word("timeout") && matches!(self.peek_at(1), Tok::Punct("(")) {
                self.bump();
                let mut args = self.arguments()?;
                if args.len() != 1 {
                    return self.error("'timeout' takes one duration");
                }
                return Ok(SelectOp::Timeout(args.remove(0)));
            }
            return Ok(SelectOp::Receive { var, error, channel: self.unary()? });
        }
        let channel = self.unary()?;
        self.expect("<-")?;
        Ok(SelectOp::Send { channel, value: self.expr()? })
    }

    fn case_body(&mut self) -> R<Vec<Stmt>> {
        let mut out = Vec::new();
        loop {
            self.semicolons();
            if self.is("}") || self.is_word("case") || self.is_word("default") {
                return Ok(out);
            }
            if self.peek() == &Tok::Eof {
                return self.error("expected `}`");
            }
            out.push(self.statement()?);
        }
    }

    fn at_shared(&self) -> bool {
        self.is_word("shared") && matches!(self.peek_at(1), Tok::Ident(x) if x == "struct")
    }

    /// `shared struct Name { ... }` and `shared struct Name<T> { ... }`, only of the standard modules.
    fn shared_decl(&mut self) -> R<Struct> {
        let start = self.span();
        self.bump();
        self.bump();
        let (name, _) = self.ident()?;
        let generic = self.eat("<");
        if generic {
            self.ident()?;
            self.expect(">")?;
        }
        let mut s = self.struct_body(name, start)?;
        s.shared = Some(generic);
        Ok(s)
    }

    fn struct_decl(&mut self) -> R<Struct> {
        let start = self.span();
        self.bump();
        let (name, _) = self.ident()?;
        if self.is("<") {
            return self.error("generic structs are not supported yet");
        }
        self.struct_body(name, start)
    }

    fn struct_body(&mut self, name: String, start: Span) -> R<Struct> {
        self.expect("{")?;
        let mut s = Struct { name, fields: Vec::new(), embeds: Vec::new(), ctor: None, methods: Vec::new(), shared: None, span: start };
        loop {
            self.semicolons();
            if self.eat("}") {
                return Ok(s);
            }
            if let Some(other) = self.embed()? {
                s.embeds.push(other);
                continue;
            }
            if self.is_word("fn") {
                s.methods.push(self.function()?);
            } else if self.is_word("new") {
                s.ctor = Some(self.function_after_keyword("new".to_string(), self.span())?);
            } else if matches!(self.peek_at(1), Tok::Punct("(")) {
                let (m, span) = self.ident()?;
                self.pos -= 1;
                s.methods.push(self.function_after_keyword(m, span)?);
            } else {
                let (field, span) = self.ident()?;
                let ty = if self.eat(":") { Some(self.type_name()?) } else { None };
                let default = if self.eat("=") { Some(self.expr()?) } else { None };
                s.fields.push(FieldDecl { name: field, ty, needs: None, default, span });
            }
        }
    }

    /// `embed Other`, in a struct or an interface.
    fn embed(&mut self) -> R<Option<(String, Span)>> {
        if !self.is_word("embed") {
            return Ok(None);
        }
        self.bump();
        let (mut name, mut span) = self.ident()?;
        while self.eat(".") {
            let (part, at) = self.ident()?;
            (name, span) = (format!("{name}.{part}"), span.to(at));
        }
        Ok(Some((name, span)))
    }

    /// `interface Name { method(x: int): str, field: int }`
    fn interface_decl(&mut self) -> R<Struct> {
        let start = self.span();
        self.bump();
        let (name, _) = self.ident()?;
        if self.is("<") {
            return self.error("generic interfaces are not supported yet");
        }
        self.expect("{")?;
        let mut s = Struct { name, fields: Vec::new(), embeds: Vec::new(), ctor: None, methods: Vec::new(), shared: None, span: start };
        loop {
            while self.eat(";") || self.eat(",") {}
            if self.eat("}") {
                return Ok(s);
            }
            if let Some(other) = self.embed()? {
                s.embeds.push(other);
                continue;
            }
            self.eat_word("fn");
            let (name, span) = self.ident()?;
            if self.is("(") {
                let hidden = self.aliases.len();
                let params = self.parameters()?;
                self.aliases.truncate(hidden);
                let ret = if self.eat(":") { Some(self.return_type()?) } else { None };
                if self.is("{") {
                    return self.error("a method of an interface has no body: each struct has its own");
                }
                s.methods.push(Function { name, params, ret, needs: None, body: Vec::new(), short: false, span });
            } else {
                self.expect(":")?;
                let ty = Some(self.type_name()?);
                if self.is("=") {
                    return self.error("a field of an interface has no value: each struct has its own");
                }
                s.fields.push(FieldDecl { name, ty, needs: None, default: None, span });
            }
        }
    }

    /// A function of C or, with a body, one of the program that C can call. Gives its name.
    fn extern_fn(&mut self, prog: &mut Program) -> R<String> {
        let start = self.span();
        self.bump();
        let blocking = self.eat_word("blocking");
        if !self.eat_word("fn") {
            return self.error("expected `fn` after `extern`");
        }
        let (name, _) = self.ident()?;
        self.expect("(")?;
        let mut params = Vec::new();
        while !self.is(")") {
            let (name, span) = self.ident()?;
            self.expect(":")?;
            params.push(Param { name, ty: Some(self.type_name()?), needs: None, default: None, rest: false, span });
            if !self.eat(",") {
                break;
            }
        }
        self.expect(")")?;
        let ret = if self.eat(":") { Some(self.type_name()?) } else { None };
        let span = start.to(self.prev_span());
        if self.is("{") {
            if blocking {
                return Err(Diagnostic::new("'blocking' is for a function of C: this one has a body, and C calls it", span));
            }
            let body = self.apart(Self::block)?;
            prog.for_c.push((name.clone(), name.clone(), span));
            prog.functions.push(Function { name: name.clone(), params, ret, needs: None, body, short: false, span });
            return Ok(name);
        }
        self.eat(";");
        prog.externs.push(Extern { name: name.clone(), params, ret, blocking, span });
        Ok(name)
    }

    fn function(&mut self) -> R<Function> {
        let start = self.span();
        self.bump();
        let (name, _) = self.ident()?;
        self.pos -= 1;
        self.function_after_keyword(name, start)
    }

    /// From the name on (which is consumed here): parameters, return type and body.
    fn function_after_keyword(&mut self, name: String, start: Span) -> R<Function> {
        self.bump();
        let hidden = self.aliases.len();
        let params = self.parameters()?;
        let ret = if self.eat(":") { Some(self.return_type()?) } else { None };
        let span = start.to(self.prev_span());
        let body = self.apart(Self::block)?;
        self.aliases.truncate(hidden);
        Ok(Function { name, params, ret, needs: None, body, short: false, span })
    }

    /// Is this `(` the start of `(a, b) => ...`?
    fn at_short_function(&self, from: usize) -> bool {
        self.after_parentheses(from).is_some_and(|i| matches!(self.peek_at(i), Tok::Punct("=>")))
    }

    /// What comes after the `)` of the `(` that is `from` tokens ahead.
    fn after_parentheses(&self, from: usize) -> Option<usize> {
        let mut depth = 0;
        for i in from.. {
            match self.peek_at(i) {
                Tok::Punct("(") => depth += 1,
                Tok::Punct(")") => depth -= 1,
                Tok::Eof => return None,
                _ => {}
            }
            if depth == 0 {
                return Some(i + 1);
            }
        }
        None
    }

    /// `(fn(x) { ... })(` or `((x) => ...)(`, `i` tokens ahead: what `fg` may launch. `fg((x) => x)` is a call.
    fn at_function_in_parentheses(&self, i: usize) -> bool {
        matches!(self.peek_at(i), Tok::Punct("("))
            && match self.peek_at(i + 1) {
                Tok::Ident(s) => s == "fn" && matches!(self.peek_at(i + 2), Tok::Punct("(")),
                Tok::Punct("(") => self.at_short_function(i + 1),
                _ => false,
            }
            && self.after_parentheses(i).is_some_and(|end| matches!(self.peek_at(end), Tok::Punct("(")) && !self.toks[self.pos + end].nl)
    }

    /// The body of a function: what is around it does not say what may leave it.
    fn apart<T>(&mut self, body: impl Fn(&mut Self) -> R<T>) -> R<T> {
        let around = (std::mem::take(&mut self.value), std::mem::take(&mut self.value_loop), std::mem::take(&mut self.pattern));
        self.functions += 1;
        let r = body(self);
        self.functions -= 1;
        (self.value, self.value_loop, self.pattern) = around;
        r
    }

    /// `(x) => value` or `(x) => { ... }`.
    fn short_function(&mut self) -> R<Function> {
        let start = self.span();
        let hidden = self.aliases.len();
        let params = self.parameters()?;
        self.expect("=>")?;
        let span = start.to(self.prev_span());
        let short = !self.is("{");
        let body = if short {
            let value = self.apart(Self::expr)?;
            let span = value.span;
            vec![Stmt { kind: StmtKind::Return(Some(value)), span }]
        } else {
            self.apart(Self::block)?
        };
        self.aliases.truncate(hidden);
        Ok(Function { name: "fn".into(), params, ret: None, needs: None, body, short, span })
    }

    fn parameters(&mut self) -> R<Vec<Param>> {
        self.expect("(")?;
        let mut params = Vec::new();
        while !self.is(")") {
            let rest = self.eat("...");
            let (name, span) = self.ident()?;
            // also in a function of the top level, where `hide` does nothing
            if !self.aliases.is_empty() || self.constants.contains(&name) {
                self.aliases.push((name.clone(), None));
            }
            let mut ty = if self.eat(":") { Some(self.type_name()?) } else { None };
            if rest {
                let Some((element, at)) = ty else {
                    return Err(Diagnostic::new(format!("what is the type of each one? write it: ...{name}: int"), span));
                };
                ty = Some((format!("list<{element}>"), at));
            }
            let default = if !rest && self.eat("=") { Some(self.expr()?) } else { None };
            if let (None, Some(before)) = (&default, params.iter().find(|p: &&Param| p.default.is_some())) {
                if !rest {
                    return Err(Diagnostic::new(format!("'{name}' needs a value too: '{}', before it, has one", before.name), span));
                }
            }
            params.push(Param { name, ty, needs: None, default, rest, span });
            if rest && !self.is(")") {
                return Err(Diagnostic::new("'...' is only for the last parameter, which has no value of its own", span));
            }
            if !self.eat(",") {
                break;
            }
        }
        self.expect(")")?;
        Ok(params)
    }

    fn block(&mut self) -> R<Vec<Stmt>> {
        self.expect("{")?;
        self.enter()?;
        let hidden = self.aliases.len();
        let mut out = Vec::new();
        loop {
            self.semicolons();
            if self.eat("}") {
                break;
            }
            if self.peek() == &Tok::Eof {
                return self.error("expected `}`");
            }
            out.push(self.statement()?);
        }
        self.aliases.truncate(hidden);
        self.depth -= 1;
        Ok(out)
    }

    /// From here on, in this block, the name is not the one of a `match`.
    fn hide(&mut self, name: &str) {
        // at the top level it is the constant itself
        if !self.aliases.is_empty() || (self.constants.contains(name) && (self.depth > 0 || self.functions > 0)) {
            self.aliases.push((name.to_string(), None));
        }
    }

    /// A branch of `if c { a } else { b }`, whose last line is its value.
    fn value_block(&mut self) -> R<Expr> {
        let start = self.span();
        self.expect("{")?;
        self.enter()?;
        let hidden = self.aliases.len();
        let around = (std::mem::replace(&mut self.value, true), std::mem::replace(&mut self.value_loop, true));
        let mut body = Vec::new();
        let last = loop {
            self.semicolons();
            if self.is("}") || self.peek() == &Tok::Eof {
                return self.error("expected a value: the last line of this block is what it gives");
            }
            if let Some(e) = self.last_value()? {
                break e;
            }
            body.push(self.statement()?);
        };
        (self.value, self.value_loop) = around;
        self.aliases.truncate(hidden);
        self.depth -= 1;
        if body.is_empty() {
            return Ok(last);
        }
        let span = last.span;
        body.push(Stmt { kind: StmtKind::Give(last), span });
        Ok(Expr { kind: ExprKind::Block(body), span: start.to(self.prev_span()) })
    }

    /// The expression here, if the block ends after it.
    fn last_value(&mut self) -> R<Option<Expr>> {
        if self.tries.get(&self.pos) == Some(&false) {
            return Ok(None);
        }
        let (start, at) = (self.mark(), self.pos);
        if let Ok(e) = self.expr() {
            self.semicolons();
            if self.eat("}") {
                return Ok(Some(e));
            }
        }
        self.back(start);
        self.tries.insert(at, false);
        Ok(None)
    }

    /// `match value { pattern => result ... }`: the result of each arm with its condition, which the last
    /// one does not have. With it, what gives the value a name, if it needs one.
    fn match_arms<T>(&mut self, arm: impl Fn(&mut Self) -> R<T>, with: impl Fn(Stmt, T) -> T) -> R<(Option<Stmt>, Vec<(Option<Expr>, T)>)> {
        let start = self.span();
        self.bump();
        let mut value = self.expr()?;
        let span = value.span;
        let mut bound = None;
        if !value.is_simple() {
            let name = format!("match@{}", start.start);
            let init = std::mem::replace(&mut value, Expr { kind: ExprKind::Var(name.clone()), span });
            bound = Some(Stmt { kind: StmtKind::Let { name, mutable: false, ty: None, init }, span });
        }
        self.expect("{")?;
        self.enter()?;
        let mut arms: Vec<(Option<Expr>, T)> = Vec::new();
        let (mut yes, mut no, mut rest) = (false, false, false);
        while !self.eat("}") {
            let hidden = self.aliases.len();
            let named = self.pos;
            let condition = self.pattern(&value)?;
            // what the arm does may change the value: the name is for the one that it had
            let name = match self.aliases.get(hidden) {
                Some((name, Some(_))) if bound.is_none() => Some(name.clone()),
                _ => None,
            };
            if let Some(name) = &name {
                self.hide(name);
            }
            if !self.eat("=>") {
                self.expect("->")?;
            }
            let mut result = arm(self)?;
            if let Some(name) = name {
                let span = self.toks[named].span;
                let init = Expr { kind: ExprKind::Look(Box::new(value.clone())), span };
                result = with(Stmt { kind: StmtKind::Let { name, mutable: false, ty: None, init }, span }, result);
            }
            self.aliases.truncate(hidden);
            if !self.eat(",") {
                self.eat(";");
            }
            let is = |b: bool| matches!(&condition, Some(Expr { kind: ExprKind::Binary(BinOp::Eq, _, p), .. }) if matches!(p.kind, ExprKind::Bool(v) if v == b));
            (yes, no) = (yes || is(true), no || is(false));
            let last = condition.is_none() || (yes && no);
            // what is after an arm for any value never runs
            if !rest {
                arms.push((condition.filter(|_| !last), result));
            }
            rest |= last;
        }
        self.depth -= 1;
        if !rest {
            return Err(Diagnostic::new("this 'match' does not say what to do with any other value", start).with_note("add an arm: _ => ..."));
        }
        Ok((bound, arms))
    }

    /// When `value` is what an arm wants; `None` if always.
    fn pattern(&mut self, value: &Expr) -> R<Option<Expr>> {
        if let (Tok::Ident(name), next) = (self.peek().clone(), self.peek_at(1).clone()) {
            let binds = matches!(next, Tok::Punct("=>" | "->")) || next == Tok::Ident("if".into());
            // a local with the name of a constant hides it
            let constant = self.constants.contains(&name) && !self.aliases.iter().any(|a| a.0 == name);
            if binds && constant && next == Tok::Ident("if".into()) {
                return Err(Diagnostic::new(format!("'{name}' is a constant: an arm with its name is for its value, and takes no condition"), self.span())
                    .with_note("for any value with a condition, use a name that is not a constant: x if x > 1 => ..."));
            }
            if binds && !constant && !KEYWORDS.contains(&name.as_str()) {
                self.arms.insert(name.clone());
                self.bump();
                if name != "_" {
                    self.aliases.push((name, Some(value.clone())));
                }
                return if self.eat_word("if") { self.expr().map(Some) } else { Ok(None) };
            }
        }
        let mut found: Option<Expr> = None;
        let mut any = false;
        loop {
            if self.eat_word("_") {
                any = true;
            } else {
                let around = std::mem::replace(&mut self.pattern, true);
                let wanted = self.binary(EQUALITY - 1)?;
                self.pattern = around;
                let span = wanted.span;
                let same = Expr { kind: ExprKind::Binary(BinOp::Eq, Box::new(value.clone()), Box::new(wanted)), span };
                found = Some(match found {
                    Some(f) => Expr { span: f.span.to(span), kind: ExprKind::Binary(BinOp::Or, Box::new(f), Box::new(same)) },
                    None => same,
                });
            }
            if !self.eat("|") {
                return Ok(found.filter(|_| !any));
            }
        }
    }

    /// What an arm gives: `{ key: value }` is a map, and any other `{` begins statements that end in the value.
    fn arm_value(&mut self) -> R<Expr> {
        let map = match (self.peek_at(1), self.peek_at(2)) {
            (Tok::Punct("}" | "["), _) => true,
            (Tok::Ident(_) | Tok::Str(_), Tok::Punct(":")) => true,
            _ => false,
        };
        if self.is("{") && !map { self.value_block() } else { self.expr() }
    }

    /// `match` as a value.
    fn match_value(&mut self) -> R<Expr> {
        let start = self.span();
        let (bound, arms) = self.match_arms(Self::arm_value, |named, value| {
            let span = value.span;
            Expr { kind: ExprKind::Block(vec![named, Stmt { kind: StmtKind::Give(value), span }]), span }
        })?;
        let span = start.to(self.prev_span());
        let mut arms = arms.into_iter().rev();
        let last = arms.next().expect("the arm for the other values").1;
        let value = arms.fold(last, |rest, (condition, result)| {
            let condition = condition.expect("only the last arm has none");
            Expr { kind: ExprKind::Ternary(Box::new(condition), Box::new(result), Box::new(rest)), span }
        });
        Ok(match bound {
            Some(s) => Expr { kind: ExprKind::Block(vec![s, Stmt { kind: StmtKind::Give(value), span }]), span },
            None => value,
        })
    }

    fn match_stmt(&mut self) -> R<StmtKind> {
        let start = self.span();
        let arm = |p: &mut Self| {
            if p.is("{") {
                p.block()
            } else if p.eat_word("nil") {
                Ok(Vec::new())
            } else {
                Ok(vec![p.statement()?])
            }
        };
        let (bound, arms) = self.match_arms(arm, |named, body| std::iter::once(named).chain(body).collect())?;
        let span = start.to(self.prev_span());
        let body = arms.into_iter().rev().fold(Vec::new(), |els, (condition, then)| match condition {
            Some(cond) => vec![Stmt { kind: StmtKind::If { cond, then, els }, span }],
            None => then,
        });
        Ok(StmtKind::Block(bound.into_iter().chain(body).collect()))
    }

    /// `if c { a } else { b }` as a value.
    fn if_value(&mut self) -> R<Expr> {
        let start = self.span();
        self.bump();
        self.enter()?;
        let cond = self.expr()?;
        let then = self.value_block()?;
        if !self.eat_word("else") {
            return self.error("expected `else`: this 'if' is a value");
        }
        let els = if self.is_word("if") { self.if_value()? } else { self.value_block()? };
        self.depth -= 1;
        Ok(Expr { kind: ExprKind::Ternary(Box::new(cond), Box::new(then), Box::new(els)), span: start.to(self.prev_span()) })
    }

    /// The value that a `match` around this point gives this name to.
    fn alias(&self, name: &str) -> Option<&Expr> {
        self.aliases.iter().rev().find(|a| a.0 == name)?.1.as_ref()
    }

    fn loop_body(&mut self) -> R<Vec<Stmt>> {
        let around = std::mem::take(&mut self.value_loop);
        let body = self.block();
        self.value_loop = around;
        body
    }

    fn defer(&mut self) -> R<StmtKind> {
        if self.functions == 0 {
            return self.error("'defer' outside a function: it is for when the function ends");
        }
        self.bump();
        if self.is("{") {
            let around = (std::mem::replace(&mut self.value, true), std::mem::replace(&mut self.value_loop, true));
            let body = self.block()?;
            (self.value, self.value_loop) = around;
            return Ok(StmtKind::Defer { body, call: false });
        }
        let call = self.expr()?;
        let span = call.span;
        if !matches!(call.kind, ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::CallValue(..)) {
            return Err(Diagnostic::new("'defer' takes a call or a block: defer f.close(), defer { ... }", span));
        }
        Ok(StmtKind::Defer { body: vec![Stmt { kind: StmtKind::Expr(call), span }], call: true })
    }

    fn enter(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.error("program is nested too deeply");
        }
        Ok(())
    }

    fn statement(&mut self) -> R<Stmt> {
        let start = self.span();
        let kind = if self.is("{") {
            StmtKind::Block(self.block()?)
        } else if self.is_word("fg") && (matches!(self.peek_at(1), Tok::Ident(_)) || self.at_function_in_parentheses(1)) && !self.toks[self.pos + 1].nl {
            self.bump();
            StmtKind::Spawn(self.expr()?)
        } else if self.is_word("be") && matches!(self.peek_at(1), Tok::Ident(_)) {
            return self.error("a task is launched with `fg f()`");
        } else if self.is_word("select") && matches!(self.peek_at(1), Tok::Punct("{")) {
            self.bump();
            self.select()?
        } else if self.eat_word("unsafe") {
            StmtKind::Unsafe(self.block()?)
        } else if self.is_word("let") || self.is_word("const") {
            let mutable = self.is_word("let");
            self.bump();
            let (name, _) = self.ident()?;
            if self.eat(",") {
                let (error, _) = self.ident()?;
                if self.is(",") {
                    return self.error("only a value and its error have two names: take the elements of a list one by one, l[0], l[1]");
                }
                self.expect("=")?;
                let init = self.expr()?;
                self.hide(&name);
                self.hide(&error);
                StmtKind::LetPair { value: name, error, mutable, init }
            } else {
                let ty = if self.eat(":") { Some(self.type_name()?) } else { None };
                self.expect("=")?;
                let init = self.expr()?;
                self.hide(&name);
                // `let a = []int{1}` is `let a: []int = [1]`
                match init {
                    Expr { kind: ExprKind::Block(body), .. } if ty.is_none() && typed_list(&body) => {
                        let Some(StmtKind::Let { ty, init, .. }) = body.into_iter().next().map(|s| s.kind) else { unreachable!() };
                        StmtKind::Let { name, mutable, ty, init }
                    }
                    init => StmtKind::Let { name, mutable, ty, init },
                }
            }
        } else if self.is_word("if") {
            return self.if_stmt();
        } else if self.eat_word("while") {
            let cond = self.expr()?;
            let body = self.loop_body()?;
            // the checker knows that it only ends with `break`
            if matches!(cond.kind, ExprKind::Bool(true)) { StmtKind::Loop { body } } else { StmtKind::While { cond, body } }
        } else if self.is_word("loop") && matches!(self.peek_at(1), Tok::Punct("{")) {
            self.bump();
            StmtKind::Loop { body: self.loop_body()? }
        } else if self.eat_word("for") {
            let (mut var, _) = self.ident()?;
            let mut index = None;
            if self.eat(",") {
                index = Some(std::mem::replace(&mut var, self.ident()?.0));
            }
            if !self.eat_word("in") {
                return self.error("expected `in`");
            }
            let from = self.expr()?;
            let hidden = self.aliases.len();
            let kind = if self.eat("..") {
                if index.is_some() {
                    return self.error("a range has a single loop variable");
                }
                let to = self.expr()?;
                self.hide(&var);
                StmtKind::For { var, start: from, end: to, body: self.loop_body()? }
            } else {
                index.iter().chain([&var]).for_each(|n| self.hide(n));
                StmtKind::ForIn { index, var, list: from, body: self.loop_body()? }
            };
            self.aliases.truncate(hidden);
            kind
        } else if self.value_loop && (self.is_word("break") || self.is_word("continue")) || self.value && self.is_word("return") {
            return self.error("nothing leaves this block before its end");
        } else if self.is_word("match") {
            self.match_stmt()?
        } else if self.is_word("defer") {
            self.defer()?
        } else if self.eat_word("break") {
            StmtKind::Break
        } else if self.eat_word("continue") {
            StmtKind::Continue
        } else if self.is_word("return") && self.functions == 0 {
            return Err(Diagnostic::new("'return' outside a function", start).with_note("'process.exit(0)' of 'fogu:process' ends a program"));
        } else if self.eat_word("return") {
            let none = self.nl() || self.is(";") || self.is("}") || self.peek() == &Tok::Eof;
            let value = if none { None } else { Some(self.expr()?) };
            match value {
                Some(first) if self.eat(",") => {
                    let error = self.expr()?;
                    if self.is(",") {
                        return self.error("a function returns at most a value and an error");
                    }
                    StmtKind::ReturnPair(first, error)
                }
                value => StmtKind::Return(value),
            }
        } else if self.is_word("import") || self.is_word("export") {
            return self.error("imports and exports go at the top level of a file");
        } else if self.is_word("fn") && !matches!(self.peek_at(1), Tok::Punct("(")) {
            let f = self.function()?;
            super::check::names_of(&f, &HashSet::new(), &mut self.inner_names);
            StmtKind::Fn(Box::new(f))
        } else {
            let at = self.pos;
            let renamed = matches!(self.peek(), Tok::Ident(n) if self.alias(n).is_some());
            let e = self.expr()?;
            if self.is("<-") && !self.nl() {
                self.bump();
                let value = self.expr()?;
                let span = start.to(self.prev_span());
                self.eat(";");
                return Ok(Stmt { kind: StmtKind::Send { channel: e, value }, span });
            }
            let op = match self.peek() {
                Tok::Punct("=") => Some(None),
                Tok::Punct("+=") => Some(Some(BinOp::Add)),
                Tok::Punct("-=") => Some(Some(BinOp::Sub)),
                Tok::Punct("*=") => Some(Some(BinOp::Mul)),
                Tok::Punct("/=") => Some(Some(BinOp::Div)),
                Tok::Punct("%=") => Some(Some(BinOp::Rem)),
                Tok::Punct("&=") => Some(Some(BinOp::BitAnd)),
                Tok::Punct("|=") => Some(Some(BinOp::BitOr)),
                Tok::Punct("^=") => Some(Some(BinOp::BitXor)),
                Tok::Punct("<<=") => Some(Some(BinOp::Shl)),
                Tok::Punct(">>=") => Some(Some(BinOp::Shr)),
                _ => None,
            };
            match op {
                Some(op) => match e.kind {
                    ExprKind::Var(_) if renamed => {
                        return Err(Diagnostic::new("this is the name of the value of 'match': it cannot be assigned to", start));
                    }
                    ExprKind::Var(name) => {
                        self.bump();
                        StmtKind::Assign { name, op, value: self.expr()? }
                    }
                    ExprKind::Deref(target) => {
                        self.bump();
                        StmtKind::AssignThrough { target: *target, op, value: self.expr()? }
                    }
                    ExprKind::Field(object, field) => {
                        self.bump();
                        StmtKind::AssignField { object: *object, field, op, value: self.expr()? }
                    }
                    ExprKind::Index(object, index) => {
                        self.bump();
                        StmtKind::AssignIndex { object: *object, index: *index, op, value: self.expr()? }
                    }
                    _ => return Err(Diagnostic::new("only a variable, a field, an element or '*p' can be assigned to", e.span)),
                },
                None => {
                    use ExprKind::*;
                    if matches!(e.kind, Lambda(_)) && self.toks[at].tok == Tok::Ident("fn".into()) {
                        return Err(Diagnostic::new(NO_NAME, self.toks[at].span));
                    }
                    if !matches!(e.kind, Call(..) | CallValue(..) | MethodCall(..) | New(..) | Recv(_) | Try(_) | Ternary(..)) {
                        let note = match &e.kind {
                            Var(name) => foreign_word(name),
                            Binary(BinOp::Sub, ..) if self.toks[at + 1..self.pos].windows(2).any(|w| {
                                w.iter().all(|t| t.tok == Tok::Punct("-")) && w[0].span.end == w[1].span.start
                            }) => Some("write `x -= 1`"),
                            _ => None,
                        };
                        return Err(Diagnostic::new("this expression does nothing: its value is not used", e.span)
                            .with_note(note.unwrap_or("an operator at the start of a line does not continue the line above")));
                    }
                    StmtKind::Expr(e)
                }
            }
        };
        let span = start.to(self.prev_span());
        self.eat(";");
        Ok(Stmt { kind, span })
    }

    fn if_stmt(&mut self) -> R<Stmt> {
        let start = self.span();
        self.bump();
        let cond = self.expr()?;
        let then = self.block()?;
        let els = if self.eat_word("else") {
            if self.is_word("if") {
                self.enter()?;
                let s = self.if_stmt()?;
                self.depth -= 1;
                vec![s]
            } else {
                self.block()?
            }
        } else {
            Vec::new()
        };
        Ok(Stmt { kind: StmtKind::If { cond, then, els }, span: start.to(self.prev_span()) })
    }

    pub fn expr(&mut self) -> R<Expr> {
        self.enter()?;
        let c = self.binary(0)?;
        if matches!(c.kind, ExprKind::Recv(_)) && self.is_try() {
            return self.error("`?` here belongs to what is received: write (<-t)? to propagate the error of a task");
        }
        let r = if self.eat("?") {
            let a = self.expr()?;
            self.expect(":")?;
            let b = self.expr()?;
            let span = c.span.to(b.span);
            Expr { kind: ExprKind::Ternary(Box::new(c), Box::new(a), Box::new(b)), span }
        } else {
            c
        };
        self.depth -= 1;
        Ok(r)
    }

    fn operator(&self) -> Option<(BinOp, u8)> {
        let Tok::Punct(p) = self.peek() else { return None };
        use BinOp::*;
        Some(match *p {
            "??" => (Coalesce, 1),
            "||" => (Or, 2),
            "&&" => (And, 3),
            "==" => (Eq, EQUALITY),
            "!=" => (Ne, EQUALITY),
            "<" => (Lt, 5),
            "<=" => (Le, 5),
            ">" => (Gt, 5),
            ">=" => (Ge, 5),
            "+" => (Add, 6),
            // a `-` at the start of a line begins another statement
            "-" if !self.nl() => (Sub, 6),
            "|" if !self.pattern => (BitOr, 6),
            "^" => (BitXor, 6),
            "*" if !self.nl() => (Mul, 7),
            "/" => (Div, 7),
            "%" => (Rem, 7),
            "<<" => (Shl, 7),
            ">>" => (Shr, 7),
            "&" if !self.nl() => (BitAnd, 7),
            _ => return None,
        })
    }

    fn binary(&mut self, min: u8) -> R<Expr> {
        let mut lhs = self.power()?;
        let mut count = 0;
        loop {
            // `x is int`, with the precedence of `==`; `is` is a word only here
            if self.is_word("is") && !self.nl() && min < 4 {
                self.bump();
                self.enter()?;
                let t = self.union_type(false, false)?;
                self.depth -= 1;
                let span = lhs.span.to(t.1);
                lhs = Expr { kind: ExprKind::Is(Box::new(lhs), t), span };
                continue;
            }
            let Some((op, prec)) = self.operator() else { break };
            if prec <= min {
                break;
            }
            count += 1;
            if count > 1000 {
                return self.error("expression is too long");
            }
            self.bump();
            let rhs = self.binary(prec)?;
            let span = lhs.span.to(rhs.span);
            lhs = Expr { kind: ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)), span };
        }
        Ok(lhs)
    }

    fn power(&mut self) -> R<Expr> {
        let base = self.unary()?;
        if self.is("**") && !self.nl() {
            self.bump();
            self.enter()?;
            let exp = self.power()?;
            self.depth -= 1;
            let span = base.span.to(exp.span);
            return Ok(Expr { kind: ExprKind::Binary(BinOp::Pow, Box::new(base), Box::new(exp)), span });
        }
        Ok(base)
    }

    fn unary(&mut self) -> R<Expr> {
        let start = self.span();
        if self.eat("<-") {
            self.enter()?;
            let e = self.unary()?;
            self.depth -= 1;
            let span = start.to(e.span);
            return Ok(Expr { kind: ExprKind::Recv(Box::new(e)), span });
        }
        if self.is("&") || self.is("*") || self.is("**") {
            let Tok::Punct(p) = self.bump().tok else { unreachable!() };
            let mutable = p == "&" && self.eat_word("mut");
            self.enter()?;
            let e = self.unary()?;
            self.depth -= 1;
            let span = start.to(e.span);
            let wrap = |kind| Expr { kind, span };
            return Ok(match p {
                "&" => wrap(ExprKind::Ref(mutable, Box::new(e))),
                "*" => wrap(ExprKind::Deref(Box::new(e))),
                _ => wrap(ExprKind::Deref(Box::new(wrap(ExprKind::Deref(Box::new(e)))))),
            });
        }
        if self.is("!") || self.is("-") || self.is("~") {
            let Tok::Punct(p) = self.bump().tok else { unreachable!() };
            self.enter()?;
            let e = self.unary()?;
            self.depth -= 1;
            let span = start.to(e.span);
            let kind = match p {
                "!" => ExprKind::Not,
                "-" => ExprKind::Neg,
                _ => ExprKind::Flip,
            };
            return Ok(Expr { kind: kind(Box::new(e)), span });
        }
        self.primary()
    }

    fn primary(&mut self) -> R<Expr> {
        let around = std::mem::take(&mut self.pattern);
        let r = self.postfix();
        self.pattern = around;
        r
    }

    fn postfix(&mut self) -> R<Expr> {
        let span = self.span();
        let function = self.is_word("fn");
        let kind = match self.peek().clone() {
            Tok::Int(v) => {
                self.bump();
                ExprKind::Int(v)
            }
            Tok::Float(v) => {
                self.bump();
                ExprKind::Float(v)
            }
            Tok::Duration(v) => {
                self.bump();
                ExprKind::Duration(v)
            }
            Tok::Ident(s) if s == "chan" => {
                self.bump();
                let element = if self.eat("<") {
                    let t = self.type_name()?;
                    self.close_angle()?;
                    Some(t)
                } else {
                    None
                };
                if !self.is("(") {
                    return self.error("expected `(`: chan(n) creates a channel");
                }
                // `chan(buffer: 2)`
                if matches!(self.peek_at(1), Tok::Ident(w) if w == "buffer") && self.peek_at(2) == &Tok::Punct(":") {
                    self.toks.drain(self.pos + 1..self.pos + 3);
                }
                let mut args = self.arguments()?;
                if args.len() > 1 {
                    return self.error("'chan' takes at most the buffer size");
                }
                ExprKind::MakeChan(element, args.pop().map(Box::new))
            }
            Tok::Str(s) => {
                self.bump();
                ExprKind::Str(s)
            }
            Tok::Template(parts) => {
                self.bump();
                let mut out = Vec::new();
                for part in parts {
                    out.push(match part {
                        Part::Lit(s) => Expr { kind: ExprKind::Str(s), span },
                        Part::Code(toks) => {
                            let mut p = Parser { depth: self.depth, functions: self.functions, aliases: self.aliases.clone(), constants: self.constants.clone(), ..Parser::new(toks) };
                            let e = p.expr()?;
                            if p.peek() != &Tok::Eof {
                                return p.error("`${...}` takes exactly one expression");
                            }
                            self.inner_names.extend(p.inner_names);
                            self.arms.extend(p.arms);
                            e
                        }
                    });
                }
                ExprKind::Template(out)
            }
            Tok::Ident(s) if s == "match" => self.match_value()?.kind,
            Tok::Ident(s) if s == "if" => self.if_value()?.kind,
            Tok::Ident(s) if s == "this" => return self.error("in a struct, use `self` instead of `this`"),
            Tok::Ident(s) if s == "self" => {
                self.bump();
                ExprKind::Var(s)
            }
            Tok::Ident(s) if s == "new" => {
                self.bump();
                let (mut name, _) = self.ident()?;
                while self.eat(".") {
                    name = format!("{name}.{}", self.ident()?.0);
                }
                let args = if self.is("(") && !self.nl() { self.arguments()? } else { Vec::new() };
                ExprKind::New(name, args)
            }
            Tok::Ident(s) if s == "fn" && matches!(self.peek_at(1), Tok::Punct("(")) => {
                let f = self.function_after_keyword("fn".into(), self.span())?;
                super::check::names_of(&f, &HashSet::new(), &mut self.inner_names);
                ExprKind::Lambda(Box::new(f))
            }
            // a variable may have this name, and another statement may follow it: `x = fg y = 1`
            Tok::Ident(s) if s == "fg" && (matches!((self.peek_at(1), self.peek_at(2)), (Tok::Ident(_), Tok::Punct("(" | "."))) || self.at_function_in_parentheses(1)) && !self.toks[self.pos + 1].nl => {
                self.bump();
                self.enter()?;
                let call = self.primary()?;
                self.depth -= 1;
                ExprKind::Fg(Box::new(call))
            }
            Tok::Ident(s) if s == "nil" => {
                self.bump();
                ExprKind::Nil
            }
            Tok::Ident(s) if s == "true" || s == "false" => {
                self.bump();
                ExprKind::Bool(s == "true")
            }
            Tok::Ident(_) => {
                let (mut name, _) = self.ident()?;
                self.type_argument(&mut name);
                if let Some(value) = self.alias(&name).cloned() {
                    value.kind
                } else if self.is("(") && !self.nl() {
                    ExprKind::Call(name, self.arguments()?)
                } else {
                    ExprKind::Var(name)
                }
            }
            Tok::Punct("(") if self.at_short_function(0) => {
                let f = self.short_function()?;
                super::check::names_of(&f, &HashSet::new(), &mut self.inner_names);
                ExprKind::Lambda(Box::new(f))
            }
            Tok::Punct("(") => {
                self.bump();
                let e = self.expr()?;
                self.expect(")")?;
                e.kind
            }
            Tok::Punct("[") => {
                if let Some(list) = self.list_with_type()? {
                    list.kind
                } else {
                    self.bump();
                    self.enter()?;
                    let mut items = Vec::new();
                    while !self.is("]") {
                        items.push(self.expr()?);
                        if !self.eat(",") {
                            break;
                        }
                    }
                    self.expect("]")?;
                    self.depth -= 1;
                    ExprKind::List(items)
                }
            }
            Tok::Punct("{") => {
                self.bump();
                self.enter()?;
                let mut entries = Vec::new();
                while !self.is("}") {
                    let at = self.span();
                    // `name:` and `"text":` are text keys; `[expr]:` is computed
                    let key = if self.eat("[") {
                        let k = self.expr()?;
                        self.expect("]")?;
                        k
                    } else {
                        match self.bump().tok {
                            Tok::Ident(s) | Tok::Str(s) => Expr { kind: ExprKind::Str(s), span: at },
                            _ => return Err(Diagnostic::new("expected a key: name, \"text\" or [expr]", at)),
                        }
                    };
                    self.expect(":")?;
                    entries.push((key, self.expr()?));
                    if !self.eat(",") {
                        break;
                    }
                }
                self.expect("}")?;
                self.depth -= 1;
                ExprKind::Map(entries)
            }
            _ => return self.error("expected an expression"),
        };
        let mut r = Expr { kind, span: span.to(self.prev_span()) };
        let mut chain = 0;
        loop {
            let call = matches!(r.kind, ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::CallValue(..));
            // `(<-t)?`: a receive only gets here inside parentheses
            if (call || matches!(r.kind, ExprKind::Recv(_))) && !self.nl() && self.is_try() {
                if self.is("?.") || self.split.contains(&self.pos) {
                    self.toks[self.pos].tok = Tok::Punct(".");
                    self.split.insert(self.pos);
                } else {
                    self.bump();
                }
                r = Expr { kind: ExprKind::Try(Box::new(r)), span: span.to(self.prev_span()) };
                continue;
            }
            if !call && self.is("?.") {
                self.toks[self.pos].tok = Tok::Punct(".");
                self.split.insert(self.pos);
                r = Expr { kind: ExprKind::Try(Box::new(r)), span: span.to(self.prev_span()) };
                continue;
            }
            let group = matches!(self.toks[self.pos - 1].tok, Tok::Punct(")"));
            if self.is("(") && !self.nl() && (call || group || function && matches!(r.kind, ExprKind::Lambda(_)) || matches!(r.kind, ExprKind::Index(..))) {
                chain += 1;
                if chain > MAX_DEPTH {
                    return self.error("expression is too long");
                }
                let args = self.arguments()?;
                r = Expr { kind: ExprKind::CallValue(Box::new(r), args), span: span.to(self.prev_span()) };
                continue;
            }
            if !(self.is(".") || (self.is("[") && !self.nl())) {
                break;
            }
            chain += 1;
            if chain > MAX_DEPTH {
                return self.error("expression is too long");
            }
            if self.eat("[") {
                // `a[1..3]`, `a[1..]` and `a[..3]` are `a.slice(1, 3)`, `a.slice(1)` and `a.slice(0, 3)`: a copy
                let at = self.span();
                let index = if self.is("..") { Expr { kind: ExprKind::Int(0), span: at } } else { self.expr()? };
                if self.eat("..") {
                    let mut part = vec![index];
                    if !self.is("]") {
                        part.push(self.expr()?);
                    }
                    self.expect("]")?;
                    r = Expr { kind: ExprKind::MethodCall(Box::new(r), "slice".into(), part), span: span.to(self.prev_span()) };
                    continue;
                }
                self.expect("]")?;
                r = Expr { kind: ExprKind::Index(Box::new(r), Box::new(index)), span: span.to(self.prev_span()) };
                continue;
            }
            self.bump();
            let (mut name, _) = self.member()?;
            self.type_argument(&mut name);
            let kind = if self.is("(") && !self.nl() {
                ExprKind::MethodCall(Box::new(r), name, self.arguments()?)
            } else {
                ExprKind::Field(Box::new(r), name)
            };
            r = Expr { kind, span: span.to(self.prev_span()) };
        }
        Ok(r)
    }

    /// `sync.Atomic<int>(0)`: the type goes with the name. Otherwise the `<` is a comparison.
    fn type_argument(&mut self, name: &mut String) {
        if !is_type_name(name) || !self.is("<") {
            return;
        }
        let (pos, depth) = (self.pos, self.depth);
        self.bump();
        if let (Ok((inner, _)), true, Tok::Punct("(")) = (self.type_name(), self.is(">"), self.peek_at(1)) {
            self.bump();
            *name = format!("{name}<{inner}>");
            return;
        }
        (self.pos, self.depth) = (pos, depth);
    }

    /// `[]int{1, 2}` and `[2]int{1, 2}`: the type and the values, all on the line of the brackets until the `{`.
    /// `None` if it is an ordinary list, which another statement may follow: `let a = [1] print(a)`.
    fn list_with_type(&mut self) -> R<Option<Expr>> {
        let start = self.span();
        let after = match (self.peek_at(1), self.peek_at(2)) {
            (Tok::Punct("]"), _) => 2,
            (Tok::Int(_), Tok::Punct("]")) => 3,
            _ => return Ok(None),
        };
        let typed = match self.peek_at(after) {
            Tok::Ident(s) => s == "chan" || !KEYWORDS.contains(&s.as_str()) && !["loop", "select", "fg"].contains(&s.as_str()),
            Tok::Punct("[") => true,
            _ => false,
        };
        if !typed || self.toks[self.pos + after].nl {
            return Ok(None);
        }
        let before = self.mark();
        let ty = match self.type_name() {
            Ok(ty) if self.is("{") && !self.nl() => ty,
            _ => {
                self.back(before);
                return Ok(None);
            }
        };
        self.list_braces.insert(self.span().start);
        self.bump();
        self.enter()?;
        let mut items = Vec::new();
        while !self.is("}") {
            items.push(self.expr()?);
            if !self.eat(",") {
                break;
            }
        }
        self.expect("}")?;
        self.depth -= 1;
        let span = start.to(self.prev_span());
        let name = "$list".to_string();
        let init = Expr { kind: ExprKind::List(items), span };
        let body = vec![
            Stmt { kind: StmtKind::Let { name: name.clone(), mutable: false, ty: Some(ty), init }, span },
            Stmt { kind: StmtKind::Give(Expr { kind: ExprKind::Var(name), span }), span },
        ];
        Ok(Some(Expr { kind: ExprKind::Block(body), span }))
    }

    fn arguments(&mut self) -> R<Vec<Expr>> {
        self.expect("(")?;
        let mut args = Vec::new();
        while !self.is(")") {
            args.push(self.expr()?);
            if !self.eat(",") {
                break;
            }
        }
        self.expect(")")?;
        Ok(args)
    }
}

/// Is there a `|` outside every `<>`, `()` and `[]` of the text of a type?
fn outer_bar(t: &str) -> bool {
    let mut depth = 0;
    t.chars().any(|c| {
        depth += i32::from("<([".contains(c)) - i32::from(">)]".contains(c));
        c == '|' && depth == 0
    })
}
