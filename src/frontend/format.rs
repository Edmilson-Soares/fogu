//! `fogu fmt`: the layout of a file. Only spaces, indentation and blank lines change: the lines stay where the
//! author broke them, and comments and strings stay as they are written. What comes out has the same tokens as
//! what came in, which is checked before anything is written.

use super::lexer::{lex, Tok, Token};
use super::parser;
use std::collections::HashSet;
use crate::diag::{Diagnostic, Span};

/// The columns of one level.
const INDENT: usize = 4;

/// A token or a comment, and what was before it.
struct Item<'a> {
    text: &'a str,
    kind: Kind,
    /// The line breaks before it.
    lines: usize,
    /// The spaces before it, in its line.
    spaces: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Word,
    /// A number or a string.
    Value,
    Punct(&'static str),
    /// `// ...`
    Comment,
    /// `/* ... */`
    Block,
}

/// The file with the usual layout, or the error that stops it from being read.
pub fn format(src: &str) -> Result<String, Diagnostic> {
    let text = src.replace("\r\n", "\n");
    let tokens = lex(&text)?;
    // what does not parse may be half written: it stays as it is
    let program = parser::parse(tokens.clone())?;
    let out = lay_out(&text, &tokens, &program.list_braces);
    let after = lex(&out)?;
    if !same(&lex(src)?, &after) {
        return Err(Diagnostic::new("'fogu fmt' would change this program: the file stays as it was. Please report it", Span::new(0, 0)));
    }
    Ok(out)
}

/// The same tokens, with the line breaks where they were.
fn same(a: &[Token], b: &[Token]) -> bool {
    use super::lexer::Part;
    let tok = |a: &Tok, b: &Tok| match (a, b) {
        (Tok::Template(a), Tok::Template(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| match (a, b) {
                    (Part::Lit(a), Part::Lit(b)) => a == b,
                    (Part::Code(a), Part::Code(b)) => same(a, b),
                    _ => false,
                })
        }
        _ => a == b,
    };
    // a line break before the first one says nothing
    a.len() == b.len() && a.iter().zip(b).enumerate().all(|(i, (a, b))| (a.nl == b.nl || i == 0) && tok(&a.tok, &b.tok))
}

/// The tokens and the comments of the file, in order; what is before the first one is `head`, a `#!` line.
fn items<'a>(text: &'a str, tokens: &[Token]) -> (&'a str, Vec<Item<'a>>) {
    let mut out = Vec::new();
    let mut at = if text.starts_with('\u{FEFF}') { '\u{FEFF}'.len_utf8() } else { 0 };
    let mut head = "";
    if text[at..].starts_with("#!") {
        let end = text.find('\n').unwrap_or(text.len());
        head = &text[at..end];
        at = end;
    }
    for t in tokens {
        let (mut lines, mut spaces) = (0, 0);
        while at < t.span.start {
            let rest = &text[at..t.span.start];
            let c = rest.chars().next().expect("not at the end");
            let length = if rest.starts_with("//") {
                rest.find('\n').unwrap_or(rest.len())
            } else if rest.starts_with("/*") {
                2 + rest[2..].find("*/").expect("the lexer read it") + 2
            } else {
                if c == '\n' {
                    lines += 1;
                    spaces = 0;
                } else {
                    spaces += 1;
                }
                at += c.len_utf8();
                continue;
            };
            let kind = if rest.starts_with("//") { Kind::Comment } else { Kind::Block };
            out.push(Item { text: rest[..length].trim_end(), kind, lines, spaces });
            (lines, spaces) = (0, 0);
            at += length;
        }
        let kind = match &t.tok {
            Tok::Eof => break,
            Tok::Ident(_) => Kind::Word,
            Tok::Punct(p) => Kind::Punct(p),
            _ => Kind::Value,
        };
        out.push(Item { text: &text[t.span.start..t.span.end], kind, lines, spaces });
        at = t.span.end;
    }
    (head, out)
}

/// An open bracket.
struct Open {
    /// The levels of the line that it belongs to.
    level: usize,
    /// Of a `select`: what is between a `case` and the next one has a level more.
    select: bool,
    /// Of `[]int{1, 2}`.
    list: bool,
    statement: Statement,
}

/// The statement being read inside a bracket.
#[derive(Clone, Copy, Default)]
struct Statement {
    /// The levels of its first line.
    level: usize,
    /// It is an `if`, `for`, `fn`...: its `{` belongs to that line, also when it is on another one.
    header: bool,
}

const HEADERS: [&str; 13] = ["if", "else", "while", "for", "loop", "fn", "match", "select", "export", "struct", "interface", "unsafe", "shared"];

/// At the end of a line, they say that the statement goes on in the next one.
const UNFINISHED: [&str; 30] = [
    "=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", "==", "!=", "<=", ">=", "&&", "||", "??", "=>", "+", "-", "*", "/", "%", "**", "<<", "|",
    "^", "<-", ".",
];
/// At the start of a line, that it goes on with the one above.
const GOES_ON: [&str; 6] = [".", "?.", "&&", "||", "??", "?"];

/// With a space on each side, whatever is next to them.
const APART: [&str; 20] = ["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", "==", "!=", "<=", "&&", "||", "??", "=>", "/", "%", "+"];

/// Is there a space between two items of a line? `had` is what the author wrote, where both are right or where
/// only the parser could tell: `a - b` and `-b`, `a < b` and `list<int>`, `c ? a : b` and `a: int`.
fn apart(a: Kind, b: Kind, had: bool) -> bool {
    use Kind::*;
    match (a, b) {
        (Block, _) | (_, Block) => had,
        (_, Punct("," | ";" | ")" | "]")) => false,
        (Punct("(" | "["), _) => false,
        (Punct("," | ";" | ":"), _) => true,
        (Punct("{"), Punct("}")) => had,
        (Punct("{"), _) | (_, Punct("}" | "{")) => true,
        (Punct("}"), Punct("." | "?." | "(" | "[" | "?" | ":")) => had,
        (Punct("}"), _) => true,
        (Punct(p), _) | (_, Punct(p)) if APART.contains(&p) => true,
        (_, Punct(p)) if APART.contains(&p) => true,
        _ => had,
    }
}

/// `list_braces`: the `{` of `[]int{1, 2}`, which has no spaces inside.
fn lay_out(text: &str, tokens: &[Token], list_braces: &HashSet<usize>) -> String {
    let (head, items) = items(text, tokens);
    let mut out = String::from(if text.starts_with('\u{FEFF}') { "\u{FEFF}" } else { "" });
    out.push_str(head);
    let mut open: Vec<Open> = Vec::new();
    let mut top = Statement::default();
    // the last token before this one, which is not a comment
    let mut last: Option<Kind> = None;
    let mut last_word = "";
    let mut level = 0;
    let mut i = 0;
    let list_brace = |x: &Item| x.kind == Kind::Punct("{") && list_braces.contains(&(x.text.as_ptr() as usize - text.as_ptr() as usize));
    while i < items.len() {
        let item = &items[i];
        let first = i == 0;
        if first || item.lines > 0 {
            if !first || !head.is_empty() {
                out.push('\n');
                // one blank line at most, and none at the start or the end of a block
                let opens = matches!(last, Some(Kind::Punct("{" | "(" | "["))) && !matches!(items[i - 1].kind, Kind::Comment | Kind::Block);
                let closes = matches!(item.kind, Kind::Punct("}" | ")" | "]"));
                if item.lines > 1 && !opens && !closes {
                    out.push('\n');
                }
            }
            level = level_of(&items, i, &mut open, &mut top, last);
            // a line of a string or of a comment is not indented again: only where the item starts
            out.extend(std::iter::repeat_n(' ', level * INDENT));
        } else {
            let before = items[i - 1].kind;
            let tight = list_brace(item) || list_brace(&items[i - 1]) || item.kind == Kind::Punct("}") && open.last().is_some_and(|o| o.list);
            match item.kind {
                Kind::Punct(_) | Kind::Word | Kind::Value if tight && before != Kind::Block => {}
                // comments at the end of the lines may be aligned
                Kind::Comment => out.extend(std::iter::repeat_n(' ', item.spaces.max(1))),
                kind if apart(before, kind, item.spaces > 0) => out.push(' '),
                _ => {}
            }
        }
        out.push_str(item.text);
        match item.kind {
            Kind::Comment | Kind::Block => {
                i += 1;
                continue;
            }
            Kind::Punct("{" | "(" | "[") => {
                let statement = open.last().map_or(top, |o| o.statement);
                let block = item.kind == Kind::Punct("{");
                let own = if block && statement.header { statement.level } else { level };
                open.push(Open { level: own, select: block && last_word == "select", list: list_brace(item), statement: Statement { level: own + 1, header: false } });
            }
            Kind::Punct("}" | ")" | "]") => {
                open.pop();
            }
            _ => {}
        }
        if let Kind::Word = item.kind {
            last_word = item.text;
        } else if item.kind != Kind::Punct("{") {
            last_word = "";
        }
        last = Some(item.kind);
        // `;` ends a statement in the middle of a line
        if item.kind == Kind::Punct(";") {
            let next = items.get(i + 1).filter(|n| n.lines == 0).is_some_and(|n| HEADERS.contains(&n.text));
            let statement = open.last_mut().map_or(&mut top, |o| &mut o.statement);
            *statement = Statement { level, header: next };
        }
        i += 1;
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// The levels of the line that starts at item `i`.
fn level_of(items: &[Item], i: usize, open: &mut [Open], top: &mut Statement, last: Option<Kind>) -> usize {
    // a comment goes with what comes after it, but inside the block that ends there
    let ahead = items[i..].iter().find(|x| !matches!(x.kind, Kind::Comment | Kind::Block));
    let alone = matches!(items[i].kind, Kind::Comment | Kind::Block);
    if !alone {
        // what closes here is in the column of the line that opened it
        let closes = |x: &Item| matches!(x.kind, Kind::Punct("}" | ")" | "]"));
        let closing = items[i..].iter().enumerate().take_while(|(n, x)| closes(x) && (*n == 0 || x.lines == 0)).count();
        if closing > 0 {
            let at = open.len().saturating_sub(closing);
            return open.get(at).map_or(0, |o| o.level);
        }
    }
    let inside = open.last();
    let base = inside.map_or(0, |o| o.level + 1);
    let is_case = ahead.is_some_and(|x| matches!(x.text, "case" | "default") && x.kind == Kind::Word);
    let base = base + usize::from(inside.is_some_and(|o| o.select) && !is_case);
    let unfinished = matches!(last, Some(Kind::Punct(p)) if UNFINISHED.contains(&p)) || (last == Some(Kind::Punct(",")) && inside.is_none());
    let goes_on = ahead.is_some_and(|x| matches!(x.kind, Kind::Punct(p) if GOES_ON.contains(&p)));
    if unfinished || goes_on {
        return base + 1;
    }
    let header = HEADERS.contains(&items[i].text) && items[i].kind == Kind::Word;
    if !alone {
        let statement = match open.last_mut() {
            Some(o) => &mut o.statement,
            None => top,
        };
        *statement = Statement { level: base, header };
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(from: &str, to: &str) {
        let once = format(from).map_err(|e| e.message).unwrap();
        assert_eq!(once, to);
        assert_eq!(format(&once).map_err(|e| e.message).unwrap(), to, "again");
    }

    #[test]
    fn spaces() {
        check("fn  main( ){let a=1;print( a,-a ,[ 1,2 ] )}", "fn main() { let a = 1; print(a, -a, [1, 2]) }\n");
        check("fn f(a:int=2):int{return a%2==0?a:-a}\n", "fn f(a: int = 2): int { return a % 2 == 0?a: -a }\n");
        check("fn main() {\n    let m: map<str, int> = {}\n    m[\"a\"]=1\n}", "fn main() {\n    let m: map<str, int> = {}\n    m[\"a\"] = 1\n}\n");
    }

    #[test]
    fn lists_with_their_type() {
        check("fn f(): []int{return []int { 1,2 }}\nconst A=[][]str{ [ \"a\" ],[]str{ } }", "fn f(): []int { return []int{1, 2} }\nconst A = [][]str{[\"a\"], []str{}}\n");
        check("const A = []int{\n1,\n2,\n}", "const A = []int{\n    1,\n    2,\n}\n");
    }

    #[test]
    fn lines() {
        check("\n\nfn main() {\n\n  print(1)\n\n\n\n  print(2)   \n\n}\n\n\n", "fn main() {\n    print(1)\n\n    print(2)\n}\n");
        check("fn main() {\r\n\tprint(1)\r\n}\r\n", "fn main() {\n    print(1)\n}\n");
        check("fn main() {\r\n    print(`a\r\nb`, \"c\r\nd\")\r\n}\r\n", "fn main() {\n    print(`a\nb`, \"c\nd\")\n}\n");
        check("", "");
    }

    #[test]
    fn comments() {
        check("// a\nfn main() { // b\n// c\nprint(1)    // d\n      // e\n}\n/* x\n   y */", "// a\nfn main() { // b\n    // c\n    print(1)    // d\n    // e\n}\n/* x\n   y */\n");
        check("#!/usr/bin/env fogu\nprint(1)//x\n", "#!/usr/bin/env fogu\nprint(1) //x\n");
    }

    #[test]
    fn strings_stay() {
        check("fn main() {\n  const a = `x\n  ${ 1+1 }\n y`\n  print(a)\n}", "fn main() {\n    const a = `x\n  ${ 1+1 }\n y`\n    print(a)\n}\n");
    }

    #[test]
    fn brackets_and_long_statements() {
        check(
            "fn main() {\nconst l = [1, 2]\n.map((x) => {\nreturn x\n})\n.filter((x) => x > 1)\nprint(\nl,\n[\n1,\n],\n)\nif l.len() > 1 &&\nl[0] == 1 {\nprint(1)\n} else {\nprint(2)\n}\n}",
            "fn main() {\n    const l = [1, 2]\n        .map((x) => {\n            return x\n        })\n        .filter((x) => x > 1)\n    print(\n        l,\n        [\n            1,\n        ],\n    )\n    if l.len() > 1 &&\n        l[0] == 1 {\n        print(1)\n    } else {\n        print(2)\n    }\n}\n",
        );
    }

    #[test]
    fn select_and_match() {
        check(
            "fn main() {\nconst c = chan<int>(1)\nselect {\ncase v = <-c:\nprint(v)\n// last\ndefault:\nprint(0)\n}\nmatch 1 {\n1 => print(1)\n_ => {\nprint(2)\n}\n}\n}",
            "fn main() {\n    const c = chan<int>(1)\n    select {\n        case v = <-c:\n            print(v)\n        // last\n        default:\n            print(0)\n    }\n    match 1 {\n        1 => print(1)\n        _ => {\n            print(2)\n        }\n    }\n}\n",
        );
    }

    #[test]
    fn the_library_has_this_layout() {
        for m in crate::frontend::stdlib::MODULES {
            assert!(format(m.source).map_err(|e| e.message).unwrap() == m.source, "{}: run 'fogu fmt std'", m.name);
        }
    }

    #[test]
    fn what_does_not_parse_stays() {
        assert!(format("fn main( {").is_err());
    }
}
