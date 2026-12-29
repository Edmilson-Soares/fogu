//! The line of a shell as commands, pipes and redirections.

/// `'…'` quoting for safe interpolation.
pub fn quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Literal text; `true` when quoted (no glob, no tilde).
    Lit(String, bool),
    /// `$NAME` / `${NAME}`
    Var(String),
    /// `$(…)`
    Sub(String),
    /// `*` `?` from unquoted text
    Glob(String),
}

pub type Word = Vec<Part>;

#[derive(Clone, Debug, PartialEq)]
pub enum Redir {
    Out(Word, bool),  // > / >>
    Err(Word, bool),  // 2> / 2>>
    All(Word),        // &>
    In(Word),         // <
    ErrToOut,         // 2>&1
    OutToErr,         // >&2 / 1>&2
}

#[derive(Clone, Debug, Default)]
pub struct Cmd {
    pub assigns: Vec<(String, Word)>,
    pub words: Vec<Word>,
    pub redirs: Vec<Redir>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    And,
    Or,
    Seq,
}

#[derive(Debug)]
pub struct Script {
    /// pipelines joined by `&&`, `||`, `;` (the op *before* each pipeline)
    pub items: Vec<(Op, Vec<Cmd>)>,
}

#[derive(Debug, PartialEq)]
enum Tok {
    Word(Word),
    Pipe,
    And,
    Or,
    Semi,
    Redir(String),
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut toks = Vec::new();
    while i < c.len() {
        let ch = c[i];
        if ch == ' ' || ch == '\t' || ch == '\r' {
            i += 1;
            continue;
        }
        if ch == '\n' || ch == ';' {
            toks.push(Tok::Semi);
            i += 1;
            continue;
        }
        if ch == '#' {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            continue;
        }
        let two: String = c[i..(i + 2).min(c.len())].iter().collect();
        let four: String = c[i..(i + 4).min(c.len())].iter().collect();
        if two == "&&" {
            toks.push(Tok::And);
            i += 2;
            continue;
        }
        if two == "||" {
            toks.push(Tok::Or);
            i += 2;
            continue;
        }
        if ch == '|' {
            toks.push(Tok::Pipe);
            i += 1;
            continue;
        }
        if four == "2>&1" {
            toks.push(Tok::Redir("2>&1".into()));
            i += 4;
            continue;
        }
        if four == "1>&2" || four.starts_with(">&2") {
            toks.push(Tok::Redir(">&2".into()));
            i += if four == "1>&2" { 4 } else { 3 };
            continue;
        }
        // a subshell would otherwise be read as words (`(echo a; echo b)` ran `b)`)
        if ch == '(' || ch == ')' {
            return Err(format!("'{}' (subshells) is not supported", ch));
        }
        if let Some(r) = ["2>>", "2>", "&>", ">>", ">", "<"]
            .iter()
            .find(|r| c[i..(i + r.len()).min(c.len())].iter().collect::<String>() == **r)
        {
            toks.push(Tok::Redir(r.to_string()));
            i += r.len();
            continue;
        }
        if ch == '&' {
            return Err("background jobs ('&') are not supported".into());
        }
        // a word
        let mut word: Word = Vec::new();
        let mut lit = String::new();
        let flush = |lit: &mut String, word: &mut Word, quoted: bool| {
            if !lit.is_empty() {
                word.push(Part::Lit(std::mem::take(lit), quoted));
            }
        };
        while i < c.len() && !" \t\r\n;|&<>".contains(c[i]) {
            match c[i] {
                '\'' => {
                    flush(&mut lit, &mut word, false);
                    let start = i + 1;
                    i = start;
                    while i < c.len() && c[i] != '\'' {
                        i += 1;
                    }
                    if i >= c.len() {
                        return Err("unterminated single quote".into());
                    }
                    word.push(Part::Lit(c[start..i].iter().collect(), true));
                    i += 1;
                }
                '"' => {
                    flush(&mut lit, &mut word, false);
                    i += 1;
                    let mut q = String::new();
                    // an empty "" still makes a word
                    word.push(Part::Lit(String::new(), true));
                    loop {
                        if i >= c.len() {
                            return Err("unterminated double quote".into());
                        }
                        match c[i] {
                            '"' => {
                                i += 1;
                                break;
                            }
                            '\\' if i + 1 < c.len() && "\"\\$`".contains(c[i + 1]) => {
                                q.push(c[i + 1]);
                                i += 2;
                            }
                            '$' => {
                                if !q.is_empty() {
                                    word.push(Part::Lit(std::mem::take(&mut q), true));
                                }
                                let (p, n) = dollar(&c, i)?;
                                word.push(p);
                                i = n;
                            }
                            other => {
                                q.push(other);
                                i += 1;
                            }
                        }
                    }
                    if !q.is_empty() {
                        word.push(Part::Lit(q, true));
                    }
                }
                '\\' if i + 1 < c.len() => {
                    lit.push(c[i + 1]);
                    i += 2;
                }
                '$' => {
                    flush(&mut lit, &mut word, false);
                    let (p, n) = dollar(&c, i)?;
                    word.push(p);
                    i = n;
                }
                '*' | '?' => {
                    flush(&mut lit, &mut word, false);
                    word.push(Part::Glob(c[i].to_string()));
                    i += 1;
                }
                other => {
                    lit.push(other);
                    i += 1;
                }
            }
        }
        flush(&mut lit, &mut word, false);
        toks.push(Tok::Word(word));
    }
    Ok(toks)
}

/// `$NAME`, `${NAME}`, `$?`, `$(…)` at `c[i] == '$'`.
fn dollar(c: &[char], i: usize) -> Result<(Part, usize), String> {
    let mut j = i + 1;
    match c.get(j) {
        Some('(') => {
            let mut depth = 1;
            j += 1;
            let start = j;
            let mut quote: Option<char> = None;
            while j < c.len() {
                match (quote, c[j]) {
                    (None, '\'' | '"') => quote = Some(c[j]),
                    (Some(q), ch) if ch == q => quote = None,
                    (None, '(') => depth += 1,
                    (None, ')') => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            if j >= c.len() {
                return Err("unterminated $(".into());
            }
            Ok((Part::Sub(c[start..j].iter().collect()), j + 1))
        }
        Some('{') => {
            let start = j + 1;
            while j < c.len() && c[j] != '}' {
                j += 1;
            }
            if j >= c.len() {
                return Err("unterminated ${".into());
            }
            Ok((Part::Var(c[start..j].iter().collect()), j + 1))
        }
        Some('?') => Ok((Part::Var("?".into()), j + 1)),
        Some(ch) if ch.is_ascii_alphabetic() || *ch == '_' => {
            let start = j;
            while j < c.len() && (c[j].is_ascii_alphanumeric() || c[j] == '_') {
                j += 1;
            }
            Ok((Part::Var(c[start..j].iter().collect()), j))
        }
        _ => Ok((Part::Lit("$".into(), true), j)),
    }
}

pub fn parse(src: &str) -> Result<Script, String> {
    let toks = lex(src)?;
    let mut items: Vec<(Op, Vec<Cmd>)> = Vec::new();
    let mut pipeline: Vec<Cmd> = Vec::new();
    let mut cmd = Cmd::default();
    let mut op = Op::Seq;
    let mut it = toks.into_iter().peekable();
    let end_cmd = |cmd: &mut Cmd, pipeline: &mut Vec<Cmd>, what: &str| -> Result<(), String> {
        if cmd.words.is_empty() && cmd.assigns.is_empty() {
            if cmd.redirs.is_empty() {
                return Err(format!("syntax error near '{}'", what));
            }
        }
        pipeline.push(std::mem::take(cmd));
        Ok(())
    };
    while let Some(t) = it.next() {
        match t {
            Tok::Word(w) => {
                // NAME=value before the command
                if cmd.words.is_empty() {
                    if let Some(Part::Lit(s, false)) = w.first() {
                        if let Some((name, rest)) = s.split_once('=') {
                            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                                let mut value: Word = Vec::new();
                                if !rest.is_empty() {
                                    value.push(Part::Lit(rest.to_string(), true));
                                }
                                value.extend(w[1..].iter().cloned());
                                cmd.assigns.push((name.to_string(), value));
                                continue;
                            }
                        }
                    }
                }
                cmd.words.push(w);
            }
            Tok::Redir(r) => {
                let target = if r == "2>&1" || r == ">&2" {
                    None
                } else {
                    match it.next() {
                        Some(Tok::Word(w)) => Some(w),
                        _ => return Err(format!("'{}' needs a file name", r)),
                    }
                };
                cmd.redirs.push(match (r.as_str(), target) {
                    ("2>&1", _) => Redir::ErrToOut,
                    (">&2", _) => Redir::OutToErr,
                    (">", Some(w)) => Redir::Out(w, false),
                    (">>", Some(w)) => Redir::Out(w, true),
                    ("2>", Some(w)) => Redir::Err(w, false),
                    ("2>>", Some(w)) => Redir::Err(w, true),
                    ("&>", Some(w)) => Redir::All(w),
                    ("<", Some(w)) => Redir::In(w),
                    _ => unreachable!(),
                });
            }
            Tok::Pipe => end_cmd(&mut cmd, &mut pipeline, "|")?,
            Tok::And | Tok::Or | Tok::Semi => {
                let sym = match t {
                    Tok::And => "&&",
                    Tok::Or => "||",
                    _ => ";",
                };
                if cmd.words.is_empty() && cmd.assigns.is_empty() && cmd.redirs.is_empty() && pipeline.is_empty() {
                    if t == Tok::Semi {
                        continue;
                    }
                    return Err(format!("syntax error near '{}'", sym));
                }
                end_cmd(&mut cmd, &mut pipeline, sym)?;
                items.push((op, std::mem::take(&mut pipeline)));
                op = match t {
                    Tok::And => Op::And,
                    Tok::Or => Op::Or,
                    _ => Op::Seq,
                };
                if op != Op::Seq && it.peek().is_none() {
                    return Err(format!("'{}' at the end of the command", sym));
                }
            }
        }
    }
    if !cmd.words.is_empty() || !cmd.assigns.is_empty() || !cmd.redirs.is_empty() {
        pipeline.push(cmd);
    } else if !pipeline.is_empty() {
        return Err("'|' at the end of the command".into());
    }
    if !pipeline.is_empty() {
        items.push((op, pipeline));
    }
    Ok(Script { items })
}

