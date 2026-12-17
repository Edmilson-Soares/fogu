//! Recursive descent parser, with Fogu 0.8's precedences and line rules.

use super::ast::*;
use super::lexer::{Part, Tok, Token};
use crate::diag::{Diagnostic, Span};
use std::collections::{HashMap, HashSet};

type R<T> = Result<T, Diagnostic>;

const KEYWORDS: [&str; 24] =
    ["import", "export", "chan", "struct", "interface", "new", "this", "extern", "unsafe", "nil", "let", "const", "fn", "if", "else", "while", "for", "in", "break", "continue", "return", "match", "true", "false"];

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
    depth: usize,
    /// What was decided for the `?` at each position: deciding reads ahead, and nested ones repeat.
    tries: HashMap<usize, bool>,
    /// Half of the `>>` at this position has closed a type.
    half: bool,
    /// For `Program::inner_names`.
    inner_names: HashSet<String>,
    /// How many functions are around this point: some statements are only for them.
    functions: usize,
    /// In a block that gives a value, which `return` cannot leave, nor `break` outside a loop of its own.
    value: bool,
    value_loop: bool,
    /// The names that the arms of `match` give to its value. With `None`, a declaration hides the name.
    aliases: Vec<(String, Option<Expr>)>,
    /// In a pattern of `match`, where `|` separates the alternatives.
    pattern: bool,
    /// The type parameters of the functions around this point.
    generics: Vec<String>,
}

/// Where to go back to, after reading ahead.
struct Mark {
    pos: usize,
    depth: usize,
    half: bool,
    aliases: usize,
    generics: usize,
    functions: usize,
    /// `value`, `value_loop` and `pattern`: what fails ahead leaves them as they are.
    inside: (bool, bool, bool),
}

const MAX_DEPTH: usize = 200;

pub fn parse(toks: Vec<Token>) -> R<Program> {
    let mut p = Parser::new(toks);
    let mut prog = Program { structs: Vec::new(), interfaces: Vec::new(), externs: Vec::new(), functions: Vec::new(), main: Vec::new(), script: false, imports: Vec::new(), exports: Vec::new(), standard: Vec::new(), prelude: None, modules: Vec::new(), inner_names: HashSet::new(), constants: HashSet::new() };
    loop {
        p.semicolons();
        if p.peek() == &Tok::Eof {
            prog.inner_names = p.inner_names;
            name_functions(&mut prog);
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
        } else if p.is_word("extern") {
            prog.externs.push(p.extern_fn()?);
        } else if p.is_word("fn") {
            prog.functions.push(p.function()?);
        } else {
            let s = p.statement()?;
            prog.script |= !matches!(s.kind, StmtKind::Let { .. } | StmtKind::LetPair { .. });
            prog.main.push(s);
        }
    }
}

/// The variables that are only a name for a function without all its types are functions of the program.
fn name_functions(prog: &mut Program) {
    let mut assigned = HashSet::new();
    let methods = prog.structs.iter().flat_map(|s| s.ctor.iter().chain(&s.methods));
    prog.functions.iter().chain(methods).map(|f| &f.body).chain([&prog.main]).for_each(|b| super::check::assigned(b, &mut assigned));
    for s in std::mem::take(&mut prog.main) {
        match super::check::named_function(&s, &assigned) {
            Some(f) if f.params.iter().any(|p| p.ty.is_none()) => prog.functions.push(f),
            _ => prog.main.push(s),
        }
    }
}

impl Parser {
    fn new(toks: Vec<Token>) -> Parser {
        Parser {
            toks,
            pos: 0,
            depth: 0,
            tries: HashMap::new(),
            half: false,
            inner_names: HashSet::new(),
            functions: 0,
            value: false,
            value_loop: false,
            aliases: Vec::new(),
            pattern: false,
            generics: Vec::new(),
        }
    }
    fn mark(&self) -> Mark {
        Mark { pos: self.pos, depth: self.depth, half: self.half, aliases: self.aliases.len(), generics: self.generics.len(), functions: self.functions, inside: (self.value, self.value_loop, self.pattern) }
    }
    fn back(&mut self, to: Mark) {
        (self.pos, self.depth, self.half) = (to.pos, to.depth, to.half);
        (self.value, self.value_loop, self.pattern) = to.inside;
        self.functions = to.functions;
        self.aliases.truncate(to.aliases);
        self.generics.truncate(to.generics);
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
        Err(Diagnostic::new(msg, self.span()))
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
    /// The name after a `.`, where the reserved words are names too.
    fn field_name(&mut self) -> R<String> {
        let Tok::Ident(s) = self.peek().clone() else { return self.error("expected a name") };
        self.bump();
        Ok(s)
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
            if self.eat_word("as") {
                // the same as importing it, and then exporting the name
                let exported = self.field_name()?;
                let name = format!("{exported}@{}", start.start);
                let path = self.from_path()?;
                prog.exports.push(local(&name, &exported));
                prog.imports.push(Import { path, span: start.to(self.prev_span()), default: None, namespace: Some((name, start)), names: Vec::new() });
            } else {
                let path = self.from_path()?;
                prog.exports.push(Export::From { path, names: None, span: start.to(self.prev_span()) });
            }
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
            } else if self.is_word("extern") {
                prog.externs.push(self.extern_fn()?);
                prog.externs.last().unwrap().name.clone()
            } else if self.is_word("fn") && !matches!(self.peek_at(1), Tok::Punct("(")) {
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
                let e = self.expr()?;
                match e.kind {
                    ExprKind::Var(name) => name,
                    _ => {
                        let name = format!("default@{}", start.start);
                        let span = e.span;
                        prog.main.push(Stmt { kind: StmtKind::Let { name: name.clone(), mutable: false, ty: None, init: e }, span });
                        name
                    }
                }
            } else {
                return self.error("expected `fn`, `struct`, `let`, `const`, `extern` or `{` after `export`");
            };
            prog.exports.push(local(&name, if default { "default" } else { &name }));
        }
        self.eat(";");
        Ok(())
    }

    fn type_name(&mut self) -> R<(String, Span)> {
        let (mut name, mut span) = self.base_type()?;
        if self.eat("?") {
            name.push('?');
            span = span.to(self.prev_span());
        }
        Ok((name, span))
    }
    fn base_type(&mut self) -> R<(String, Span)> {
        let start = self.span();
        // prefixes `&`, `&mut`, `*`, `*mut`
        for (punct, times) in [("&", 1), ("*", 1), ("**", 2)] {
            if self.eat(punct) {
                let mutable = self.eat_word("mut");
                self.enter()?;
                let (inner, _) = self.type_name()?;
                self.depth -= 1;
                let c = &punct[..1];
                let m = if mutable { "mut " } else { "" };
                let text = if times == 2 { format!("**{m}{inner}") } else { format!("{c}{m}{inner}") };
                return Ok((text, start.to(self.prev_span())));
            }
        }
        // `[T; N]`
        if self.eat("[") {
            self.enter()?;
            let (inner, _) = self.type_name()?;
            self.depth -= 1;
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
            let ret = if self.eat(":") { format!(":{}", self.return_type()?.0) } else { String::new() };
            self.depth -= 1;
            return Ok((format!("fn({}){ret}", params.join(",")), start.to(self.prev_span())));
        }
        if self.eat_word("chan") {
            if !self.eat("<") {
                return Ok(("chan".to_string(), start.to(self.prev_span())));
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
        let mut t = t;
        while self.eat(".") {
            let (name, span) = self.ident()?;
            t = (format!("{}.{name}", t.0), t.1.to(span));
        }
        if self.is("<") || self.is("|") {
            return self.error("generic and union types are not supported yet");
        }
        Ok(t)
    }

    /// A type, or `(T, error)`.
    fn return_type(&mut self) -> R<(String, Span)> {
        let start = self.span();
        if !self.eat("(") {
            return self.type_name();
        }
        let (value, _) = self.type_name()?;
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
        if !self.is("?") {
            return false;
        }
        if let Some(&known) = self.tries.get(&self.pos) {
            return known;
        }
        let start = self.mark();
        self.bump();
        let ternary = self.expr().is_ok() && self.is(":");
        self.back(start);
        self.tries.insert(self.pos, !ternary);
        !ternary
    }

    /// `>`, or half of a `>>` that closes two types.
    fn close_angle(&mut self) -> R<()> {
        if self.is(">>") {
            if self.half {
                self.bump();
            }
            self.half = !self.half;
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
        let var = match (self.peek(), self.peek_at(1)) {
            (Tok::Ident(_), Tok::Punct("=")) => {
                let (name, _) = self.ident()?;
                self.bump();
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
            return Ok(SelectOp::Receive { var, channel: self.unary()? });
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

    fn struct_decl(&mut self) -> R<Struct> {
        let start = self.span();
        self.bump();
        let (name, _) = self.ident()?;
        if self.is("<") {
            return self.error("generic structs are not supported yet");
        }
        self.expect("{")?;
        let mut s = Struct { name, fields: Vec::new(), embeds: Vec::new(), ctor: None, methods: Vec::new(), span: start };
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
                let ty = if self.eat(":") { Some(self.type_name()?).filter(|t| !self.is_generic(&t.0)) } else { None };
                let default = if self.eat("=") { Some(self.expr()?) } else { None };
                s.fields.push(FieldDecl { name: field, ty, needs: None, default, span });
            }
        }
    }

    /// `embed Other`, in a struct or an interface.
    fn embed(&mut self) -> R<Option<(String, Span)>> {
        if !self.is_word("embed") || !matches!(self.peek_at(1), Tok::Ident(_)) {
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
        let around = self.generics.len();
        if self.eat("<") {
            self.type_parameters()?;
        }
        self.expect("{")?;
        let mut s = Struct { name, fields: Vec::new(), embeds: Vec::new(), ctor: None, methods: Vec::new(), span: start };
        loop {
            while self.eat(";") || self.eat(",") {}
            if self.eat("}") {
                self.generics.truncate(around);
                return Ok(s);
            }
            if let Some(other) = self.embed()? {
                s.embeds.push(other);
                continue;
            }
            self.eat_word("fn");
            let (name, span) = (self.field_name()?, self.prev_span());
            if self.is("(") {
                let params = self.parameters()?;
                let ret = if self.eat(":") { Some(self.return_type()?) } else { None };
                let ret = ret.filter(|t| !self.is_generic(&t.0));
                s.methods.push(Function { name, params, ret, needs: None, body: Vec::new(), short: false, span });
            } else {
                self.expect(":")?;
                let ty = Some(self.type_name()?).filter(|t| !self.is_generic(&t.0));
                s.fields.push(FieldDecl { name, ty, needs: None, default: None, span });
            }
        }
    }

    fn extern_fn(&mut self) -> R<Extern> {
        let start = self.span();
        self.bump();
        if !self.eat_word("fn") {
            return self.error("expected `fn` after `extern`");
        }
        let (name, _) = self.ident()?;
        self.expect("(")?;
        let mut params = Vec::new();
        while !self.is(")") {
            let (name, span) = self.ident()?;
            self.expect(":")?;
            params.push(Param::new(name, Some(self.type_name()?), span));
            if !self.eat(",") {
                break;
            }
        }
        self.expect(")")?;
        let ret = if self.eat(":") { Some(self.type_name()?) } else { None };
        if self.is("{") {
            return self.error("a C function has no body here");
        }
        self.eat(";");
        Ok(Extern { name, params, ret, span: start.to(self.prev_span()) })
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
        let (around, hidden) = (self.generics.len(), self.aliases.len());
        if self.eat("<") {
            self.type_parameters()?;
        }
        let params = self.parameters()?;
        let ret = if self.eat(":") { Some(self.return_type()?) } else { None };
        let ret = ret.filter(|t| !self.is_generic(&t.0));
        let span = start.to(self.prev_span());
        let body = self.function_body()?;
        self.generics.truncate(around);
        self.aliases.truncate(hidden);
        Ok(Function { name, params, ret, needs: None, body, short: false, span })
    }

    /// `T, U: Shape>`: what has these types takes the one of each call, as if it had none.
    fn type_parameters(&mut self) -> R<()> {
        loop {
            let (name, _) = self.ident()?;
            self.generics.push(name);
            if self.eat(":") {
                self.type_name()?;
            }
            if !self.eat(",") {
                return self.expect(">");
            }
        }
    }

    /// The value shows the type: it has a `T`, or a `chan` that does not say of what.
    fn is_generic(&self, ty: &str) -> bool {
        if ty.match_indices("chan").any(|(i, _)| ty[i + 4..].chars().next().map_or(true, |c| ",>)?".contains(c))) {
            return true;
        }
        ty.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|word| self.generics.iter().any(|g| g == word))
    }

    /// Is this `(` the start of `(a, b) => ...` or of `(a: int): int => ...`?
    fn at_short_function(&self) -> bool {
        if !matches!(self.peek_at(1), Tok::Punct(")" | "...") | Tok::Ident(_)) {
            return false;
        }
        let mut depth = 0;
        let mut i = 0;
        loop {
            match self.peek_at(i) {
                Tok::Punct("(") => depth += 1,
                Tok::Punct(")") => depth -= 1,
                Tok::Eof => return false,
                _ => {}
            }
            i += 1;
            if depth == 0 {
                break;
            }
        }
        if !matches!(self.peek_at(i), Tok::Punct(":")) {
            return matches!(self.peek_at(i), Tok::Punct("=>"));
        }
        loop {
            i += 1;
            match self.peek_at(i) {
                Tok::Punct("=>") => return true,
                Tok::Ident(_) | Tok::Punct("<" | ">" | ">>" | "|" | "?" | "(" | ")" | "," | "&" | "*" | ".") => {}
                _ => return false,
            }
        }
    }

    /// `(x) => value`, `(x) => x.done = true` or `(x) => { ... }`.
    fn short_function(&mut self) -> R<Function> {
        let start = self.span();
        let hidden = self.aliases.len();
        let params = self.parameters()?;
        let ret = if self.eat(":") { Some(self.return_type()?) } else { None };
        let span = start.to(self.prev_span());
        self.expect("=>")?;
        let (body, short) = if self.is("{") {
            (self.function_body()?, false)
        } else {
            let s = self.in_function(|p| p.value_or_statement())?;
            let short = matches!(s.kind, StmtKind::Return(_));
            (vec![s], short)
        };
        self.aliases.truncate(hidden);
        Ok(Function { name: "fn".into(), params, ret, needs: None, body, short, span })
    }

    /// The value of a short function, as a `return`, or what it does.
    fn value_or_statement(&mut self) -> R<Stmt> {
        let start = self.span();
        if self.at_task() {
            return self.task();
        }
        let before = self.mark();
        let e = match self.expr() {
            // its arms may be assignments
            Err(_) if self.toks[before.pos].tok == Tok::Ident("match".into()) => {
                self.back(before);
                return self.statement();
            }
            e => e?,
        };
        let kind = if self.at_assignment() { self.assignment(e)? } else { StmtKind::Return(Some(e)) };
        Ok(Stmt { kind, span: start.to(self.prev_span()) })
    }

    fn parameters(&mut self) -> R<Vec<Param>> {
        self.expect("(")?;
        let mut params = Vec::new();
        while !self.is(")") {
            let rest = self.eat("...");
            let (name, span) = self.ident()?;
            self.hide(&name);
            let ty = if self.eat(":") { Some(self.type_name()?) } else { None };
            let default = if !rest && self.eat("=") { Some(self.expr()?) } else { None };
            let ty = ty.filter(|t| !self.is_generic(&t.0) && !(rest && t.0 == "list"));
            let ty = if rest { ty.map(|(t, at)| if t.starts_with("list<") { (t, at) } else { (format!("list<{t}>"), at) }) } else { ty };
            params.push(Param { name, ty, needs: None, default, rest, span });
            if rest && !self.is(")") {
                return Err(Diagnostic::new("'...' is only for the last parameter, which has no default value", span));
            }
            if !self.eat(",") {
                break;
            }
        }
        self.expect(")")?;
        Ok(params)
    }

    /// The names that a function inside another one uses.
    fn note_names(&mut self, f: &Function) {
        super::check::names_of(f, &HashSet::new(), &mut self.inner_names);
    }

    fn in_function<T>(&mut self, body: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        self.functions += 1;
        let around = (std::mem::take(&mut self.value), std::mem::take(&mut self.value_loop), std::mem::take(&mut self.pattern));
        let body = body(self);
        (self.value, self.value_loop, self.pattern) = around;
        self.functions -= 1;
        body
    }

    fn function_body(&mut self) -> R<Vec<Stmt>> {
        self.in_function(Self::block)
    }

    fn loop_body(&mut self) -> R<Vec<Stmt>> {
        let around = std::mem::take(&mut self.value_loop);
        let body = self.block();
        self.value_loop = around;
        body
    }

    /// From here on, in this block, the name is not the one of a `match`.
    fn hide(&mut self, name: &str) {
        if !self.aliases.is_empty() {
            self.aliases.push((name.to_string(), None));
        }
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
            if binds && !KEYWORDS.contains(&name.as_str()) {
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

    /// `match` as a value.
    fn match_value(&mut self) -> R<Expr> {
        let start = self.span();
        let (bound, arms) = self.match_arms(Self::expr, |named, value| {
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

    fn at_task(&self) -> bool {
        self.is_word("fg") && matches!(self.peek_at(1), Tok::Ident(_) | Tok::Punct("(")) && !self.toks[self.pos + 1].nl
    }

    fn task(&mut self) -> R<Stmt> {
        let start = self.span();
        self.bump();
        let call = self.expr()?;
        Ok(Stmt { kind: StmtKind::Spawn(call), span: start.to(self.prev_span()) })
    }

    fn at_defer(&self) -> bool {
        self.is_word("defer") && matches!(self.peek_at(1), Tok::Ident(_) | Tok::Punct("{")) && !self.toks[self.pos + 1].nl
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

    fn at_assignment(&self) -> bool {
        match self.peek() {
            Tok::Punct("<-") => !self.nl(),
            Tok::Punct(p) => assignment(p).is_some(),
            _ => false,
        }
    }

    /// What follows the target `e`: `= v`, `+= v`, `<- v`.
    fn assignment(&mut self, e: Expr) -> R<StmtKind> {
        let Tok::Punct(p) = self.bump().tok else { unreachable!("there is an operator") };
        let Some(op) = assignment(p) else {
            return Ok(StmtKind::Send { channel: e, value: self.expr()? });
        };
        let value = self.expr()?;
        if self.is("=") {
            return self.error("one assignment in each statement: write 'b = c', and then 'a = b'");
        }
        Ok(match e.kind {
            ExprKind::Var(name) => StmtKind::Assign { name, op, value },
            ExprKind::Deref(target) => StmtKind::AssignThrough { target: *target, op, value },
            ExprKind::Field(object, field) => StmtKind::AssignField { object: *object, field, op, value },
            ExprKind::Index(object, index) => StmtKind::AssignIndex { object: *object, index: *index, op, value },
            _ => return Err(Diagnostic::new("only a variable, a field, an element or '*p' can be assigned to", e.span)),
        })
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
        } else if self.at_task() {
            self.task()?.kind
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
            let list = self.eat("[");
            let mut names = vec![self.ident()?.0];
            while self.eat(",") {
                names.push(self.ident()?.0);
            }
            if list {
                self.expect("]")?;
            }
            let ty = if names.len() == 1 && self.eat(":") { Some(self.type_name()?) } else { None };
            self.expect("=")?;
            let init = self.expr()?;
            names.iter().for_each(|n| self.hide(n));
            match <[String; 1]>::try_from(names) {
                Ok([name]) if !list => StmtKind::Let { name, mutable, ty: ty.filter(|t| !self.is_generic(&t.0)), init },
                Ok([_]) => return Err(Diagnostic::new("one name does not need '[ ]': const a = l[0]", start)),
                Err(names) => match <[String; 2]>::try_from(names) {
                    Ok([value, error]) => StmtKind::LetPair { value, error, mutable, init },
                    Err(_) => return Err(Diagnostic::new("at most two names are supported for now", start)),
                },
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
        } else if self.at_defer() {
            self.defer()?
        } else if self.is_word("match") {
            self.match_stmt()?
        } else if self.is_word("import") || self.is_word("export") {
            return self.error("imports and exports go at the top level of a file");
        } else if self.is_word("fn") && !matches!(self.peek_at(1), Tok::Punct("(")) {
            let f = self.function()?;
            self.note_names(&f);
            StmtKind::Fn(Box::new(f))
        } else {
            let renamed = matches!(self.peek(), Tok::Ident(n) if self.alias(n).is_some());
            let e = self.expr()?;
            if self.at_assignment() {
                if renamed && matches!(e.kind, ExprKind::Var(_)) {
                    return Err(Diagnostic::new("this is the name of the value of 'match': it cannot be assigned to", start));
                }
                self.assignment(e)?
            } else {
                use ExprKind::*;
                if !matches!(e.kind, Call(..) | CallValue(..) | MethodCall(..) | New(..) | Recv(_) | Try(_) | Ternary(..) | Chain(..)) {
                    return Err(Diagnostic::new("this expression does nothing: its value is not used", e.span)
                        .with_note("an operator at the start of a line does not continue the line above"));
                }
                StmtKind::Expr(e)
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
            "||" => (Or, 1),
            "&&" => (And, 2),
            "==" => (Eq, EQUALITY),
            "!=" => (Ne, EQUALITY),
            "<" => (Lt, 4),
            "<=" => (Le, 4),
            ">" => (Gt, 4),
            ">=" => (Ge, 4),
            "+" => (Add, 5),
            // a `-` at the start of a line begins another statement
            "-" if !self.nl() => (Sub, 5),
            "|" if !self.pattern => (BitOr, 5),
            "^" => (BitXor, 5),
            "*" if !self.nl() => (Mul, 6),
            "/" => (Div, 6),
            "%" => (Rem, 6),
            "<<" => (Shl, 6),
            ">>" => (Shr, 6),
            "&" if !self.nl() => (BitAnd, 6),
            _ => return None,
        })
    }

    fn binary(&mut self, min: u8) -> R<Expr> {
        let mut lhs = self.power()?;
        let mut count = 0;
        while let Some((op, prec)) = self.operator() {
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
                self.bump();
                // `chan(4)` or `chan(buffer: 4)`
                if self.is_word("buffer") && matches!(self.peek_at(1), Tok::Punct(":")) {
                    self.bump();
                    self.bump();
                }
                let size = if self.is(")") { None } else { Some(Box::new(self.expr()?)) };
                if !self.eat(")") {
                    return self.error("'chan' takes at most the buffer size");
                }
                ExprKind::MakeChan(element, size)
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
                            let mut p = Parser { depth: self.depth, functions: self.functions, aliases: self.aliases.clone(), ..Parser::new(toks) };
                            let e = p.expr()?;
                            if p.peek() != &Tok::Eof {
                                return p.error("`${...}` takes exactly one expression");
                            }
                            self.inner_names.extend(p.inner_names);
                            e
                        }
                    });
                }
                ExprKind::Template(out)
            }
            Tok::Ident(s) if s == "this" || (s == "self" && !matches!(self.peek_at(1), Tok::Punct("("))) => {
                self.bump();
                ExprKind::Var("self".into())
            }
            Tok::Ident(s) if s == "match" => self.match_value()?.kind,
            Tok::Ident(s) if s == "if" => self.if_value()?.kind,
            Tok::Ident(s) if s == "import" => return self.error("modules are known before the program runs: import x from \"...\", at the top of the file"),
            Tok::Ident(s) if s == "new" => {
                self.bump();
                let (mut name, _) = self.ident()?;
                while self.eat(".") {
                    name = format!("{name}.{}", self.ident()?.0);
                }
                let args = if self.is("(") && !self.nl() { self.arguments()? } else { Vec::new() };
                ExprKind::New(name, args)
            }
            Tok::Ident(s) if s == "fn" => {
                // the name of a function that is a value says nothing
                if matches!(self.peek_at(1), Tok::Ident(_)) {
                    self.bump();
                }
                let f = self.function_after_keyword("fn".into(), self.span())?;
                self.note_names(&f);
                ExprKind::Lambda(Box::new(f))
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
                let (name, _) = self.ident()?;
                let value = self.alias(&name).cloned();
                if let Some(value) = value {
                    value.kind
                } else if self.is("(") && !self.nl() {
                    ExprKind::Call(name, self.arguments()?)
                } else {
                    ExprKind::Var(name)
                }
            }
            Tok::Punct("(") if self.at_short_function() => {
                let f = self.short_function()?;
                self.note_names(&f);
                ExprKind::Lambda(Box::new(f))
            }
            Tok::Punct("(") => {
                self.bump();
                let e = self.expr()?;
                self.expect(")")?;
                e.kind
            }
            Tok::Punct("[") => {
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
            Tok::Punct("..") => return self.error("a range is only for a loop: for i in 0..10 { ... }"),
            _ => return self.error("expected an expression"),
        };
        let mut r = Expr { kind, span: span.to(self.prev_span()) };
        // the objects of `?.`, outside in, with the name that each one has in what follows
        let mut objects: Vec<(Expr, String)> = Vec::new();
        let mut chain = 0;
        loop {
            let call = matches!(r.kind, ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::CallValue(..));
            if call && !self.nl() && self.is_try() {
                self.bump();
                r = Expr { kind: ExprKind::Try(Box::new(closed(r, &mut objects))), span: span.to(self.prev_span()) };
                continue;
            }
            let optional = self.is("?.");
            let group = matches!(self.toks[self.pos - 1].tok, Tok::Punct(")"));
            let value = call || group || matches!(r.kind, ExprKind::Index(..) | ExprKind::Lambda(_));
            let called = self.is("(") && !self.nl() && value;
            if !(optional || called || self.is(".") || (self.is("[") && !self.nl())) {
                return Ok(closed(r, &mut objects));
            }
            chain += 1;
            if chain > MAX_DEPTH {
                return self.error("expression is too long");
            }
            if called {
                let args = self.arguments()?;
                r = Expr { kind: ExprKind::CallValue(Box::new(r), args), span: span.to(self.prev_span()) };
                continue;
            }
            if self.eat("[") {
                let index = self.expr()?;
                self.expect("]")?;
                r = Expr { kind: ExprKind::Index(Box::new(r), Box::new(index)), span: span.to(self.prev_span()) };
                continue;
            }
            if optional {
                let name = format!("chain@{}", self.span().start);
                let at = r.span;
                objects.push((std::mem::replace(&mut r, Expr { kind: ExprKind::Var(name.clone()), span: at }), name));
            }
            self.bump();
            let name = self.field_name()?;
            let kind = if self.is("(") && !self.nl() {
                ExprKind::MethodCall(Box::new(r), name, self.arguments()?)
            } else {
                ExprKind::Field(Box::new(r), name)
            };
            r = Expr { kind, span: span.to(self.prev_span()) };
        }
    }

    /// The value that a `match` around this point gives this name to.
    fn alias(&self, name: &str) -> Option<&Expr> {
        self.aliases.iter().rev().find(|a| a.0 == name)?.1.as_ref()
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

/// The level of `==` in `Parser::operator`.
const EQUALITY: u8 = 3;

/// The operator of `+=`; `None` inside for `=`.
fn assignment(p: &str) -> Option<Option<BinOp>> {
    use BinOp::*;
    Some(match p {
        "=" => None,
        "+=" => Some(Add),
        "-=" => Some(Sub),
        "*=" => Some(Mul),
        "/=" => Some(Div),
        "%=" => Some(Rem),
        "&=" => Some(BitAnd),
        "|=" => Some(BitOr),
        "^=" => Some(BitXor),
        "<<=" => Some(Shl),
        ">>=" => Some(Shr),
        _ => return None,
    })
}

/// `rest` and the `?.` that it is in.
fn closed(rest: Expr, objects: &mut Vec<(Expr, String)>) -> Expr {
    objects.drain(..).rev().fold(rest, |rest, (object, name)| {
        let span = object.span.to(rest.span);
        Expr { kind: ExprKind::Chain(Box::new(object), name, Box::new(rest)), span }
    })
}
