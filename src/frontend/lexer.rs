//! Lexer with Fogu 0.8 syntax. There is no newline token: each token records whether
//! there was a line break before it (it only matters for `(`, `-` and `return`).

use crate::diag::{Diagnostic, Span};

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Lit(String),
    /// Text of `${...}`, already turned into tokens (ending in `Eof`).
    Code(Vec<Token>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Int(u64),
    Float(f64),
    /// `10ms`, `2s`: in nanoseconds.
    Duration(u64),
    Str(String),
    Template(Vec<Part>),
    Ident(String),
    Punct(&'static str),
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
    pub nl: bool,
}

/// Ordered from longest to shortest.
const PUNCT: [&str; 50] = [
    "<<=", ">>=", "...", "**", "==", "!=", "<=", ">=", "<-", "&&", "||", "<<", ">>", "->", "=>", "??", "?.",
    "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "..", "+", "-", "*", "/", "%", "=", "!", "<", ">", "|", "&", "^", "~", "?",
    "(", ")", "{", "}", "[", "]", ",", ";", ":", ".",
];

pub fn lex(src: &str) -> Result<Vec<Token>, Diagnostic> {
    lex_at(src, 0)
}

/// Strings inside `${...}` inside strings, and so on.
const MAX_TEMPLATES: usize = 100;

pub fn lex_at(src: &str, base: usize) -> Result<Vec<Token>, Diagnostic> {
    tokens(src, base, 0)
}

fn tokens(src: &str, base: usize, depth: usize) -> Result<Vec<Token>, Diagnostic> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut nl = false;
    let err = |msg: &str, a: usize, b: usize| Diagnostic::new(msg, Span::new(base + a, base + b));
    if src.starts_with('\u{FEFF}') {
        i = 3;
    }
    // `#!/usr/bin/env fogu`: the system reads this line, of a file that runs by itself
    if src[i..].starts_with("#!") {
        i = src.find('\n').unwrap_or(src.len());
    }
    while i < src.len() {
        let rest = &src[i..];
        let c = rest.chars().next().unwrap();
        if c.is_whitespace() {
            nl |= c == '\n';
            i += c.len_utf8();
            continue;
        }
        if rest.starts_with("//") {
            i += rest.find('\n').unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with("/*") {
            let n = rest[2..].find("*/").ok_or_else(|| err("unterminated block comment", i, i + 2))?;
            nl |= rest[..n + 4].contains('\n');
            i += n + 4;
            continue;
        }
        let start = i;
        let tok = if c.is_alphabetic() || c == '_' {
            let n = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
            i += n;
            Tok::Ident(rest[..n].to_string())
        } else if c.is_ascii_digit() {
            let (tok, n) = number(rest).map_err(|m| err(&m, i, i + 1))?;
            i += n;
            tok
        } else if c == '"' || c == '\'' || c == '`' {
            let (tok, n) = string(rest, c, base + i, depth)?;
            i += n;
            tok
        } else {
            let p = PUNCT
                .iter()
                .find(|p| rest.starts_with(**p))
                .ok_or_else(|| err("unexpected character", i, i + c.len_utf8()))?;
            i += p.len();
            Tok::Punct(p)
        };
        out.push(Token { tok, span: Span::new(base + start, base + i), nl });
        nl = false;
    }
    out.push(Token { tok: Tok::Eof, span: Span::new(base + src.len(), base + src.len()), nl: true });
    Ok(out)
}

fn number(s: &str) -> Result<(Tok, usize), String> {
    let b = s.as_bytes();
    let digits = |mut i: usize, radix: u32| {
        while i < b.len() && ((b[i] as char).is_digit(radix) || b[i] == b'_') {
            i += 1;
        }
        i
    };
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0b", 2), ("0B", 2)] {
        if s.starts_with(prefix) {
            let end = digits(2, radix);
            let text = s[2..end].replace('_', "");
            let v = u64::from_str_radix(&text, radix).map_err(|_| "invalid integer literal".to_string())?;
            return Ok((Tok::Int(v), end));
        }
    }
    let mut end = digits(0, 10);
    let mut float = false;
    if end + 1 < b.len() && b[end] == b'.' && b[end + 1].is_ascii_digit() {
        float = true;
        end = digits(end + 1, 10);
    }
    if end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut j = end + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            float = true;
            end = digits(j, 10);
        }
    }
    let text = s[..end].replace('_', "");
    let rest = &s[end..];
    for (unit, nanos) in [("ns", 1.0), ("us", 1e3), ("ms", 1e6), ("s", 1e9), ("m", 6e10), ("h", 3.6e12), ("d", 8.64e13)] {
        if rest.starts_with(unit) && !rest[unit.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            let v: f64 = text.parse().map_err(|_| "invalid duration".to_string())?;
            let nanos = (v * nanos).round();
            if nanos >= i64::MAX as f64 {
                return Err("the duration is too long: it has at most 64 bits of nanoseconds".to_string());
            }
            return Ok((Tok::Duration(nanos as u64), end + unit.len()));
        }
    }
    let tok = if float {
        Tok::Float(text.parse().map_err(|_| "invalid float literal".to_string())?)
    } else {
        Tok::Int(text.parse().map_err(|_| "integer literal is too large".to_string())?)
    };
    Ok((tok, end))
}

fn string(s: &str, quote: char, base: usize, nesting: usize) -> Result<(Tok, usize), Diagnostic> {
    let err = |msg: &str| Diagnostic::new(msg, Span::new(base, base + 1));
    let mut parts = Vec::new();
    let mut lit = String::new();
    let mut it = s.char_indices().skip(1).peekable();
    while let Some((i, c)) = it.next() {
        if c == quote {
            let tok = if quote == '`' {
                if !lit.is_empty() || parts.is_empty() {
                    parts.push(Part::Lit(lit));
                }
                Tok::Template(parts)
            } else {
                Tok::Str(lit)
            };
            return Ok((tok, i + 1));
        }
        if c == '\\' {
            let (_, e) = it.next().ok_or_else(|| err("unterminated string"))?;
            lit.push(match e {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                '\\' | '\'' | '"' | '`' | '$' => e,
                'u' => {
                    let mut hex = String::new();
                    if it.next().map(|x| x.1) != Some('{') {
                        return Err(err("expected `{` after `\\u`"));
                    }
                    for (_, h) in it.by_ref() {
                        if h == '}' {
                            break;
                        }
                        hex.push(h);
                    }
                    u32::from_str_radix(&hex, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .filter(|c| *c != '\0')
                        .ok_or_else(|| err("invalid unicode escape"))?
                }
                _ => return Err(err("unknown escape sequence")),
            });
        } else if c == '\r' && it.peek().map(|x| x.1) == Some('\n') {
            // the end of a line is one character, also in a file with those of Windows: a text does not change
            // when git or an editor converts the file
        } else if quote == '`' && c == '$' && it.peek().map(|x| x.1) == Some('{') {
            it.next();
            let from = i + 2;
            let mut depth = 0usize;
            let mut inner_quote = None;
            let mut to = None;
            while let Some((j, d)) = it.next() {
                match inner_quote {
                    Some(q) => {
                        if d == '\\' {
                            it.next();
                        } else if d == q {
                            inner_quote = None;
                        }
                    }
                    None => match d {
                        '"' | '\'' | '`' => inner_quote = Some(d),
                        '{' => depth += 1,
                        '}' if depth == 0 => {
                            to = Some(j);
                            break;
                        }
                        '}' => depth -= 1,
                        _ => {}
                    },
                }
            }
            let to = to.ok_or_else(|| err("unterminated `${` in template string"))?;
            if !lit.is_empty() {
                parts.push(Part::Lit(std::mem::take(&mut lit)));
            }
            if nesting == MAX_TEMPLATES {
                return Err(err("strings are nested too deeply"));
            }
            parts.push(Part::Code(tokens(&s[from..to], base + from, nesting + 1)?));
        } else if c == '\0' {
            return Err(err("NUL byte in string"));
        } else {
            lit.push(c);
        }
    }
    Err(err("unterminated string"))
}
