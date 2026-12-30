//! `fogu:regex`: regular expressions without backtracking. A pattern becomes a small program, and all the
//! ways of reading the text go on at the same time (a Pike VM): a search takes at most the size of the
//! text times the size of the program, whatever the pattern. So there are no backreferences nor lookaround.
//!
//! The pattern is the key: the last ones compiled are kept, and nothing has to be closed by the program.
//! Positions are of characters for the program, and of bytes in here.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::memory::size;
use crate::runtime::text::{bytes, Str};

/// Bytes of a pattern.
const LONGEST: usize = 10_000;
/// Instructions of a compiled pattern.
const LARGEST: usize = 10_000;
/// Instructions times places of groups: the memory of a search.
const MOST_PLACES: usize = 500_000;
const MOST_GROUPS: usize = 100;
/// In `x{n,m}`.
const MOST_TIMES: u32 = 1000;
/// Groups inside groups.
const DEEPEST: usize = 100;
/// Compiled patterns that each core keeps.
const KEPT: usize = 32;

const NONE: usize = usize::MAX;

// ---- the pattern as a tree ----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Look {
    Start,
    End,
    LineStart,
    LineEnd,
    Word,
    NotWord,
}

enum Node {
    Empty,
    /// With the case ignored or not.
    Char(u32, bool),
    /// Also a line end or not.
    Any(bool),
    Set(usize),
    Look(Look),
    /// With the number of the group, if it is kept.
    Group(Box<Node>, Option<usize>),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat { node: Box<Node>, min: u32, max: Option<u32>, greedy: bool },
}

const WORD: u8 = 1;
const NOT_WORD: u8 = 2;
const SPACE: u8 = 4;
const NOT_SPACE: u8 = 8;
const NOT_DIGIT: u8 = 16;

/// `[...]`: ranges in order, and the classes that are not ranges.
#[derive(Default)]
struct Set {
    ranges: Vec<(u32, u32)>,
    kinds: u8,
    negated: bool,
    fold: bool,
}

fn is_word(c: u32) -> bool {
    if c < 128 {
        return (c as u8).is_ascii_alphanumeric() || c == u32::from(b'_');
    }
    char::from_u32(c).is_some_and(char::is_alphanumeric)
}

fn is_space(c: u32) -> bool {
    char::from_u32(c).is_some_and(char::is_whitespace)
}

/// The lower case of a character, when that is one character.
fn lower(c: u32) -> u32 {
    if c < 128 {
        return u32::from((c as u8).to_ascii_lowercase());
    }
    let Some(mut all) = char::from_u32(c).map(char::to_lowercase) else { return c };
    match (all.next(), all.next()) {
        (Some(one), None) => one as u32,
        _ => c,
    }
}

fn upper(c: u32) -> u32 {
    if c < 128 {
        return u32::from((c as u8).to_ascii_uppercase());
    }
    let Some(mut all) = char::from_u32(c).map(char::to_uppercase) else { return c };
    match (all.next(), all.next()) {
        (Some(one), None) => one as u32,
        _ => c,
    }
}

impl Set {
    fn plain(&self, c: u32) -> bool {
        let k = self.kinds;
        if k != 0
            && ((k & WORD != 0 && is_word(c))
                || (k & NOT_WORD != 0 && !is_word(c))
                || (k & SPACE != 0 && is_space(c))
                || (k & NOT_SPACE != 0 && !is_space(c))
                || (k & NOT_DIGIT != 0 && !(0x30..=0x39).contains(&c)))
        {
            return true;
        }
        let after = self.ranges.partition_point(|r| r.1 < c);
        self.ranges.get(after).is_some_and(|r| r.0 <= c)
    }

    fn has(&self, c: u32) -> bool {
        let found = self.plain(c) || (self.fold && (self.plain(lower(c)) || self.plain(upper(c))));
        found != self.negated
    }

    /// The ranges in order, with none that touches another.
    fn tidy(&mut self) {
        self.ranges.sort_unstable();
        let mut joined: Vec<(u32, u32)> = Vec::with_capacity(self.ranges.len());
        for &(low, high) in &self.ranges {
            match joined.last_mut() {
                Some(last) if low <= last.1.saturating_add(1) => last.1 = last.1.max(high),
                _ => joined.push((low, high)),
            }
        }
        self.ranges = joined;
    }
}

// ---- reading the pattern ----

#[derive(Clone, Copy, Default)]
struct Flags {
    fold: bool,
    lines: bool,
    dot_all: bool,
    spaced: bool,
}

/// A group that is still open: the alternatives before the last `|`, and what came after it.
struct Open {
    alts: Vec<Node>,
    items: Vec<Node>,
    group: Option<usize>,
    /// Those of before the group, which come back at its end.
    flags: Flags,
    at: usize,
}

enum Escape {
    Char(u32),
    Digit,
    Kind(u8),
    Look(Look),
}

type Fail = (usize, String);

struct Parser {
    source: Vec<char>,
    at: usize,
    flags: Flags,
    sets: Vec<Set>,
    /// The name of each group, from the first one.
    names: Vec<String>,
}

fn fail<T>(at: usize, why: impl Into<String>) -> Result<T, Fail> {
    Err((at, why.into()))
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.source.get(self.at).copied()
    }

    fn ahead(&self, n: usize) -> Option<char> {
        self.source.get(self.at + n).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        self.at += usize::from(found);
        found
    }

    /// With `x`, spaces and what follows a `#` in its line are not part of the pattern.
    fn skip(&mut self) {
        while self.flags.spaced {
            match self.peek() {
                Some(c) if c.is_whitespace() => self.at += 1,
                Some('#') => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                _ => break,
            }
        }
    }

    fn parse(&mut self) -> Result<Node, Fail> {
        let mut open = vec![Open { alts: Vec::new(), items: Vec::new(), group: None, flags: self.flags, at: 0 }];
        loop {
            self.skip();
            let Some(c) = self.peek() else { break };
            let start = self.at;
            let node = match c {
                '(' => {
                    self.at += 1;
                    let before = self.flags;
                    let Some(group) = self.group(start)? else { continue };
                    if open.len() > DEEPEST {
                        return fail(start, format!("more than {DEEPEST} groups inside each other"));
                    }
                    open.push(Open { alts: Vec::new(), items: Vec::new(), group, flags: before, at: start });
                    continue;
                }
                ')' => {
                    self.at += 1;
                    if open.len() == 1 {
                        return fail(start, "')' without '('");
                    }
                    let done = open.pop().unwrap();
                    self.flags = done.flags;
                    let group = done.group;
                    Node::Group(Box::new(close(done)), group)
                }
                '|' => {
                    self.at += 1;
                    let top = open.last_mut().unwrap();
                    let items = std::mem::take(&mut top.items);
                    top.alts.push(concat(items));
                    continue;
                }
                '*' | '+' | '?' => return fail(start, format!("there is nothing for '{c}' to repeat")),
                '{' if self.times()?.is_some() => return fail(start, "there is nothing for '{' to repeat"),
                _ => self.atom()?,
            };
            let node = self.repeated(node)?;
            open.last_mut().unwrap().items.push(node);
        }
        if open.len() > 1 {
            return fail(open.last().unwrap().at, "'(' without ')'");
        }
        Ok(close(open.pop().unwrap()))
    }

    /// After a `(`. `None` is `(?i)`, which only changes the flags; the other is the number of the group, if it is kept.
    fn group(&mut self, start: usize) -> Result<Option<Option<usize>>, Fail> {
        if !self.eat('?') {
            return Ok(Some(Some(self.number(start, String::new())?)));
        }
        let named = match (self.peek(), self.ahead(1)) {
            (Some('='), _) | (Some('!'), _) | (Some('<'), Some('=')) | (Some('<'), Some('!')) => {
                return fail(start, "lookaround is not supported");
            }
            (Some('P'), Some('<')) => 2,
            (Some('<'), _) => 1,
            (Some('P'), _) => return fail(start, "backreferences are not supported"),
            _ => 0,
        };
        if named > 0 {
            self.at += named;
            let from = self.at;
            while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                self.at += 1;
            }
            let name: String = self.source[from..self.at].iter().collect();
            if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || !self.eat('>') {
                return fail(from, "the name of a group has letters, digits and '_', does not start with a digit, and ends with '>'");
            }
            if self.names.contains(&name) {
                return fail(from, format!("two groups have the name '{name}'"));
            }
            return Ok(Some(Some(self.number(start, name)?)));
        }
        let (mut on, mut any) = (true, false);
        loop {
            let at = self.at;
            let Some(c) = self.peek() else { return fail(start, "'(' without ')'") };
            self.at += 1;
            let flag = match c {
                'i' => &mut self.flags.fold,
                'm' => &mut self.flags.lines,
                's' => &mut self.flags.dot_all,
                'x' => &mut self.flags.spaced,
                '-' if on => {
                    (on, any) = (false, false);
                    continue;
                }
                ':' | ')' if any || (on && c == ':') => return Ok(if c == ':' { Some(None) } else { None }),
                _ => return fail(at, "after '(?' comes ':', a name as in '(?<name>', or flags of 'imsx' as in '(?i)' and '(?i-s:'"),
            };
            *flag = on;
            any = true;
        }
    }

    fn number(&mut self, at: usize, name: String) -> Result<usize, Fail> {
        if self.names.len() == MOST_GROUPS {
            return fail(at, format!("more than {MOST_GROUPS} groups"));
        }
        self.names.push(name);
        Ok(self.names.len())
    }

    /// `{n}`, `{n,}` or `{n,m}` here, without moving. Anything else after a `{` is that character.
    fn times(&self) -> Result<Option<(u32, Option<u32>, usize)>, Fail> {
        let mut at = self.at + 1;
        let number = |at: &mut usize| -> Result<Option<u32>, Fail> {
            let from = *at;
            let mut v: u32 = 0;
            while let Some(d) = self.source.get(*at).and_then(|c| c.to_digit(10)) {
                v = v.saturating_mul(10).saturating_add(d);
                *at += 1;
            }
            if v > MOST_TIMES {
                return fail(from, format!("a repetition goes up to {MOST_TIMES}"));
            }
            Ok((*at > from).then_some(v))
        };
        let from = at;
        let Some(min) = number(&mut at).or_else(|e| if self.closes(from) { Err(e) } else { Ok(None) })? else { return Ok(None) };
        let mut max = Some(min);
        if self.source.get(at) == Some(&',') {
            at += 1;
            let from = at;
            max = number(&mut at).or_else(|e| if self.closes(from) { Err(e) } else { Ok(None) })?;
        }
        if self.source.get(at) != Some(&'}') {
            return Ok(None);
        }
        if max.is_some_and(|max| max < min) {
            return fail(self.at, "in '{n,m}' the first number is the smaller one");
        }
        Ok(Some((min, max, at + 1 - self.at)))
    }

    /// Is there a `}` after the digits and commas from here? Then a number that is too large is a mistake.
    fn closes(&self, from: usize) -> bool {
        self.source[from..].iter().find(|c| !c.is_ascii_digit() && **c != ',') == Some(&'}')
    }

    /// The `*`, `+`, `?` or `{n,m}` after `node`, and a `?` after that for the shortest.
    fn repeated(&mut self, node: Node) -> Result<Node, Fail> {
        self.skip();
        let (min, max, used) = match self.peek() {
            Some('*') => (0, None, 1),
            Some('+') => (1, None, 1),
            Some('?') => (0, Some(1), 1),
            Some('{') => match self.times()? {
                Some(times) => times,
                None => return Ok(node),
            },
            _ => return Ok(node),
        };
        self.at += used;
        let greedy = !self.eat('?');
        self.skip();
        let again = match self.peek() {
            Some('*' | '+' | '?') => true,
            Some('{') => self.times()?.is_some(),
            _ => false,
        };
        if again {
            return fail(self.at, "a repetition cannot be repeated: put it in a group");
        }
        Ok(Node::Repeat { node: Box::new(node), min, max, greedy })
    }

    fn atom(&mut self) -> Result<Node, Fail> {
        let at = self.at;
        let c = self.source[at];
        self.at += 1;
        Ok(match c {
            '.' => Node::Any(self.flags.dot_all),
            '^' => Node::Look(if self.flags.lines { Look::LineStart } else { Look::Start }),
            '$' => Node::Look(if self.flags.lines { Look::LineEnd } else { Look::End }),
            '[' => self.set(at)?,
            '\\' => match self.escape(at)? {
                Escape::Char(c) => Node::Char(c, self.flags.fold),
                Escape::Look(look) => Node::Look(look),
                Escape::Digit => self.kept(Set { ranges: vec![(0x30, 0x39)], ..Set::default() }),
                Escape::Kind(kinds) => self.kept(Set { kinds, ..Set::default() }),
            },
            c => Node::Char(c as u32, self.flags.fold),
        })
    }

    fn kept(&mut self, mut set: Set) -> Node {
        set.tidy();
        self.sets.push(set);
        Node::Set(self.sets.len() - 1)
    }

    /// After a `\`, which is at `at`.
    fn escape(&mut self, at: usize) -> Result<Escape, Fail> {
        let Some(c) = self.peek() else { return fail(at, "the pattern ends with '\\'") };
        self.at += 1;
        Ok(match c {
            'd' => Escape::Digit,
            'D' => Escape::Kind(NOT_DIGIT),
            'w' => Escape::Kind(WORD),
            'W' => Escape::Kind(NOT_WORD),
            's' => Escape::Kind(SPACE),
            'S' => Escape::Kind(NOT_SPACE),
            'b' => Escape::Look(Look::Word),
            'B' => Escape::Look(Look::NotWord),
            'A' => Escape::Look(Look::Start),
            'z' => Escape::Look(Look::End),
            'n' => Escape::Char(10),
            'r' => Escape::Char(13),
            't' => Escape::Char(9),
            'f' => Escape::Char(12),
            'v' => Escape::Char(11),
            'x' | 'u' => Escape::Char(self.code(at, if c == 'x' { 2 } else { 4 })?),
            '1'..='9' | 'k' => return fail(at, "backreferences are not supported"),
            'p' | 'P' => return fail(at, "Unicode classes ('\\p') are not supported"),
            c if c.is_alphanumeric() => return fail(at, format!("'\\{c}' has no meaning")),
            c => Escape::Char(c as u32),
        })
    }

    /// `digits` hexadecimal digits, or any number of them between `{` and `}`.
    fn code(&mut self, at: usize, digits: usize) -> Result<u32, Fail> {
        let braces = self.eat('{');
        let from = self.at;
        let mut v: u32 = 0;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(16)) {
            if !braces && self.at - from == digits {
                break;
            }
            v = v.saturating_mul(16).saturating_add(d);
            self.at += 1;
        }
        let complete = if braces { self.at > from && self.eat('}') } else { self.at - from == digits };
        match char::from_u32(v) {
            Some(c) if complete && c != '\0' => Ok(c as u32),
            _ => fail(at, "not the code of a character: '\\x41', '\\u00e9' or '\\x{1F600}'"),
        }
    }

    /// After a `[`, which is at `start`.
    fn set(&mut self, start: usize) -> Result<Node, Fail> {
        let mut set = Set { negated: self.eat('^'), fold: self.flags.fold, ..Set::default() };
        let mut first = true;
        loop {
            let at = self.at;
            let Some(c) = self.peek() else { return fail(start, "'[' without ']'") };
            self.at += 1;
            let low = match c {
                ']' if !first => break,
                '[' if self.peek() == Some(':') => {
                    self.named(at, &mut set)?;
                    None
                }
                '\\' => match self.escape(at)? {
                    Escape::Char(c) => Some(c),
                    Escape::Digit => {
                        set.ranges.push((0x30, 0x39));
                        None
                    }
                    Escape::Kind(kind) => {
                        set.kinds |= kind;
                        None
                    }
                    Escape::Look(_) => return fail(at, "not valid inside '[...]'"),
                },
                c => Some(c as u32),
            };
            first = false;
            let Some(low) = low else { continue };
            if self.peek() != Some('-') || matches!(self.ahead(1), Some(']') | None) {
                set.ranges.push((low, low));
                continue;
            }
            self.at += 1;
            let high = match self.source[self.at] {
                '\\' => {
                    self.at += 1;
                    match self.escape(self.at - 1)? {
                        Escape::Char(c) => c,
                        _ => return fail(at, "a range ends with a character"),
                    }
                }
                c => {
                    self.at += 1;
                    c as u32
                }
            };
            if high < low {
                return fail(at, "a range goes from the smaller character to the larger one");
            }
            set.ranges.push((low, high));
        }
        Ok(self.kept(set))
    }

    /// `[:alpha:]` inside a `[...]`, after its `[`: the classes of ASCII.
    fn named(&mut self, at: usize, set: &mut Set) -> Result<(), Fail> {
        let rest = &self.source[self.at + 1..];
        let size = rest.iter().take_while(|c| c.is_ascii_lowercase()).count();
        let name: String = rest[..size].iter().collect();
        let ranges: &[(u8, u8)] = match name.as_str() {
            _ if rest.get(size..size + 2) != Some(&[':', ']']) => &[],
            "alpha" => &[(b'A', b'Z'), (b'a', b'z')],
            "digit" => &[(b'0', b'9')],
            "alnum" => &[(b'0', b'9'), (b'A', b'Z'), (b'a', b'z')],
            "upper" => &[(b'A', b'Z')],
            "lower" => &[(b'a', b'z')],
            "space" => &[(9, 13), (b' ', b' ')],
            "punct" => &[(b'!', b'/'), (b':', b'@'), (b'[', b'`'), (b'{', b'~')],
            "xdigit" => &[(b'0', b'9'), (b'A', b'F'), (b'a', b'f')],
            "word" => &[(b'0', b'9'), (b'A', b'Z'), (b'a', b'z'), (b'_', b'_')],
            _ => &[],
        };
        if ranges.is_empty() {
            return fail(at, "the classes with a name are alpha, digit, alnum, upper, lower, space, punct, xdigit and word, as in '[[:alpha:]]'");
        }
        set.ranges.extend(ranges.iter().map(|r| (u32::from(r.0), u32::from(r.1))));
        self.at += size + 3;
        Ok(())
    }
}

fn concat(mut items: Vec<Node>) -> Node {
    match items.len() {
        0 => Node::Empty,
        1 => items.pop().unwrap(),
        _ => Node::Concat(items),
    }
}

fn close(mut open: Open) -> Node {
    let last = concat(open.items);
    if open.alts.is_empty() {
        return last;
    }
    open.alts.push(last);
    Node::Alt(open.alts)
}

// ---- the program ----

#[derive(Clone, Copy)]
enum Inst {
    Char(u32),
    /// The lower and the upper case of the character.
    Fold(u32, u32),
    Any,
    NotLineEnd,
    Set(usize),
    Look(Look),
    /// The place of a group: `2 * n` for its start and `2 * n + 1` for its end.
    Save(usize),
    Jump(usize),
    /// The first one is tried first.
    Split(usize, usize),
    Match,
}

struct Program {
    insts: Vec<Inst>,
    sets: Vec<Set>,
    /// Of each group, from the first one; empty if it has none.
    names: Vec<String>,
    /// It can only match at the start of the text.
    anchored: bool,
}

const TOO_LARGE: &str = "the pattern is too large";

impl Program {
    fn push(&mut self, inst: Inst) -> Result<usize, Fail> {
        if self.insts.len() >= LARGEST {
            return fail(NONE, TOO_LARGE);
        }
        self.insts.push(inst);
        Ok(self.insts.len() - 1)
    }

    fn emit(&mut self, node: &Node) -> Result<(), Fail> {
        match node {
            Node::Empty => {}
            Node::Char(c, false) => drop(self.push(Inst::Char(*c))?),
            Node::Char(c, true) => {
                let (low, up) = (lower(*c), upper(*c));
                self.push(if low == up { Inst::Char(*c) } else { Inst::Fold(low, up) })?;
            }
            Node::Any(true) => drop(self.push(Inst::Any)?),
            Node::Any(false) => drop(self.push(Inst::NotLineEnd)?),
            Node::Set(set) => drop(self.push(Inst::Set(*set))?),
            Node::Look(look) => drop(self.push(Inst::Look(*look))?),
            Node::Group(inner, None) => self.emit(inner)?,
            Node::Group(inner, Some(group)) => {
                self.push(Inst::Save(group * 2))?;
                self.emit(inner)?;
                self.push(Inst::Save(group * 2 + 1))?;
            }
            Node::Concat(items) => {
                for item in items {
                    self.emit(item)?;
                }
            }
            Node::Alt(alts) => {
                let mut ends = Vec::with_capacity(alts.len());
                for (i, alt) in alts.iter().enumerate() {
                    if i + 1 == alts.len() {
                        self.emit(alt)?;
                        break;
                    }
                    let split = self.push(Inst::Split(0, 0))?;
                    self.emit(alt)?;
                    ends.push(self.push(Inst::Jump(0))?);
                    self.insts[split] = Inst::Split(split + 1, self.insts.len());
                }
                let end = self.insts.len();
                for jump in ends {
                    self.insts[jump] = Inst::Jump(end);
                }
            }
            Node::Repeat { node, min, max, greedy } => {
                let split = |body: usize, out: usize| if *greedy { Inst::Split(body, out) } else { Inst::Split(out, body) };
                // the copies that must be there; the last one is the loop of `x+` and `x{n,}`
                let plain = if max.is_none() { min.saturating_sub(1) } else { *min };
                for _ in 0..plain {
                    let before = self.insts.len();
                    self.emit(node)?;
                    if self.insts.len() == before {
                        return Ok(()); // nothing to repeat: `(?:){1000}`
                    }
                }
                match max {
                    None if *min == 0 => {
                        let start = self.push(Inst::Split(0, 0))?;
                        self.emit(node)?;
                        if self.insts.len() == start + 1 {
                            self.insts.pop();
                            return Ok(());
                        }
                        // as `(x+)?`, and not with a jump back to the start: if `x` can be empty, as in
                        // `(|a)*`, the empty one is then the first choice, as with backtracking
                        let end = self.insts.len();
                        self.push(split(start + 1, end + 1))?;
                        self.insts[start] = split(start + 1, end + 1);
                    }
                    None => {
                        let start = self.insts.len();
                        self.emit(node)?;
                        let end = self.insts.len();
                        if end > start {
                            self.push(split(start, end + 1))?;
                        }
                    }
                    Some(max) => {
                        let mut splits = Vec::new();
                        for _ in *min..*max {
                            let at = self.push(Inst::Split(0, 0))?;
                            self.emit(node)?;
                            if self.insts.len() == at + 1 {
                                self.insts.pop();
                                break;
                            }
                            splits.push(at);
                        }
                        let end = self.insts.len();
                        for at in splits {
                            self.insts[at] = split(at + 1, end);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Places of a search that keeps every group.
    fn places(&self) -> usize {
        (self.names.len() + 1) * 2
    }
}

fn compile(pattern: &[u8]) -> Result<Program, String> {
    if pattern.len() > LONGEST {
        return Err(format!("invalid regex: the pattern has more than {LONGEST} bytes"));
    }
    let source: Vec<char> = String::from_utf8_lossy(pattern).chars().collect();
    let mut parser = Parser { source, at: 0, flags: Flags::default(), sets: Vec::new(), names: Vec::new() };
    let built = parser.parse().and_then(|tree| {
        let mut program = Program { insts: Vec::new(), sets: Vec::new(), names: Vec::new(), anchored: false };
        program.push(Inst::Save(0))?;
        program.emit(&tree)?;
        program.push(Inst::Save(1))?;
        program.push(Inst::Match)?;
        program.anchored = matches!(program.insts[1], Inst::Look(Look::Start));
        program.sets = std::mem::take(&mut parser.sets);
        program.names = std::mem::take(&mut parser.names);
        if program.insts.len() * program.places() > MOST_PLACES {
            return fail(NONE, TOO_LARGE);
        }
        Ok(program)
    });
    built.map_err(|(at, why)| if at == NONE { format!("invalid regex: {why}") } else { format!("invalid regex at position {at}: {why}") })
}

// ---- the search ----

/// The character at `at` and its bytes; a byte that is not UTF-8 counts as one U+FFFD.
fn decode(text: &[u8], at: usize) -> (Option<u32>, usize) {
    const BAD: (Option<u32>, usize) = (Some(0xFFFD), 1);
    let Some(&first) = text.get(at) else { return (None, 0) };
    let (size, least, mut c) = match first {
        0..0x80 => return (Some(u32::from(first)), 1),
        0xC2..=0xDF => (2, 0x80, u32::from(first & 0x1F)),
        0xE0..=0xEF => (3, 0x800, u32::from(first & 0x0F)),
        0xF0..=0xF4 => (4, 0x10000, u32::from(first & 0x07)),
        _ => return BAD,
    };
    let Some(rest) = text.get(at + 1..at + size) else { return BAD };
    for &b in rest {
        if b & 0xC0 != 0x80 {
            return BAD;
        }
        c = c << 6 | u32::from(b & 0x3F);
    }
    if c < least || char::from_u32(c).is_none() { BAD } else { (Some(c), size) }
}

/// The character that ends at `at`.
fn before(text: &[u8], at: usize) -> Option<u32> {
    if at == 0 {
        return None;
    }
    let mut start = at - 1;
    while start > 0 && at - start < 4 && text[start] & 0xC0 == 0x80 {
        start -= 1;
    }
    match decode(text, start) {
        (c, size) if start + size == at => c,
        _ => Some(0xFFFD),
    }
}

fn holds(look: Look, prev: Option<u32>, next: Option<u32>) -> bool {
    match look {
        Look::Start => prev.is_none(),
        Look::End => next.is_none(),
        Look::LineStart => prev.is_none_or(|c| c == 10),
        Look::LineEnd => next.is_none_or(|c| c == 10),
        Look::Word => prev.is_some_and(is_word) != next.is_some_and(is_word),
        Look::NotWord => prev.is_some_and(is_word) == next.is_some_and(is_word),
    }
}

/// The instructions where a reading of the text is, the first ones first, each with its places.
struct Threads {
    order: Vec<usize>,
    /// Where each instruction is in `order`.
    index: Vec<usize>,
    places: Vec<usize>,
    width: usize,
}

impl Threads {
    const fn new() -> Threads {
        Threads { order: Vec::new(), index: Vec::new(), places: Vec::new(), width: 0 }
    }

    fn start(&mut self, insts: usize, width: usize) {
        self.order.clear();
        // what is left there from another search does no harm: see `has`
        if self.index.len() < insts {
            self.index.resize(insts, 0);
        }
        if self.places.len() < insts * width {
            self.places.resize(insts * width, NONE);
        }
        self.width = width;
    }

    fn has(&self, pc: usize) -> bool {
        self.order.get(self.index[pc]) == Some(&pc)
    }

    fn of(&self, pc: usize) -> &[usize] {
        &self.places[pc * self.width..(pc + 1) * self.width]
    }
}

enum Job {
    Explore(usize),
    Restore(usize, usize),
}

struct Machine {
    now: Threads,
    next: Threads,
    jobs: Vec<Job>,
    places: Vec<usize>,
    /// Of the match of the last search.
    found: Vec<usize>,
}

/// Puts in `list` every instruction that reads a character and is reached from `pc` without reading one.
#[allow(clippy::too_many_arguments)]
fn add(program: &Program, list: &mut Threads, jobs: &mut Vec<Job>, places: &mut [usize], pc: usize, at: usize, prev: Option<u32>, next: Option<u32>) {
    jobs.push(Job::Explore(pc));
    while let Some(job) = jobs.pop() {
        let mut pc = match job {
            Job::Explore(pc) => pc,
            Job::Restore(place, old) => {
                places[place] = old;
                continue;
            }
        };
        loop {
            if list.has(pc) {
                break;
            }
            list.index[pc] = list.order.len();
            list.order.push(pc);
            match program.insts[pc] {
                Inst::Jump(to) => pc = to,
                Inst::Split(first, second) => {
                    jobs.push(Job::Explore(second));
                    pc = first;
                }
                Inst::Save(place) => {
                    if place < places.len() {
                        jobs.push(Job::Restore(place, places[place]));
                        places[place] = at;
                    }
                    pc += 1;
                }
                Inst::Look(look) => {
                    if !holds(look, prev, next) {
                        break;
                    }
                    pc += 1;
                }
                _ => {
                    let width = list.width;
                    list.places[pc * width..(pc + 1) * width].copy_from_slice(places);
                    break;
                }
            }
        }
    }
}

impl Machine {
    const fn new() -> Machine {
        Machine { now: Threads::new(), next: Threads::new(), jobs: Vec::new(), places: Vec::new(), found: Vec::new() }
    }

    /// The first match from `start`, and of those the one that the pattern prefers; its places stay in
    /// `found`, the first `width` of them. `whole`: only a match of the text from `start` to its end.
    fn search(&mut self, program: &Program, text: &[u8], start: usize, width: usize, whole: bool) -> bool {
        let Machine { now, next, jobs, places, found } = self;
        now.start(program.insts.len(), width);
        next.start(program.insts.len(), width);
        places.clear();
        places.resize(width, NONE);
        found.clear();
        found.resize(width, NONE);
        let fixed = program.anchored || whole;
        let mut matched = false;
        let mut at = start;
        let mut prev = before(text, at);
        let mut current = decode(text, at);
        loop {
            if !matched && (at == start || !fixed) {
                places.fill(NONE);
                add(program, now, jobs, places, 0, at, prev, current.0);
            }
            if now.order.is_empty() {
                break;
            }
            let after = at + current.1;
            let following = decode(text, after);
            next.order.clear();
            for i in 0..now.order.len() {
                let pc = now.order[i];
                let c = current.0;
                let passes = match program.insts[pc] {
                    Inst::Match => {
                        if whole && c.is_some() {
                            continue;
                        }
                        found.copy_from_slice(now.of(pc));
                        matched = true;
                        break; // the readings after this one are those that the pattern likes less
                    }
                    Inst::Char(x) => c == Some(x),
                    Inst::Fold(low, up) => c.is_some_and(|c| lower(c) == low || upper(c) == up),
                    Inst::Any => c.is_some(),
                    Inst::NotLineEnd => c.is_some_and(|c| c != 10),
                    Inst::Set(set) => c.is_some_and(|c| program.sets[set].has(c)),
                    _ => false,
                };
                if passes {
                    places.copy_from_slice(now.of(pc));
                    add(program, next, jobs, places, pc + 1, after, c, following.0);
                }
            }
            if current.0.is_none() {
                break;
            }
            std::mem::swap(now, next);
            (prev, at, current) = (current.0, after, following);
        }
        matched
    }
}

/// The matches of a text one after the other, none inside another. An empty one right after a match is not one.
struct Matches {
    from: usize,
    last: Option<usize>,
}

impl Matches {
    fn next(&mut self, machine: &mut Machine, program: &Program, text: &[u8], width: usize) -> Option<(usize, usize)> {
        loop {
            if self.from > text.len() || !machine.search(program, text, self.from, width.max(2), false) {
                return None;
            }
            let (start, end) = (machine.found[0], machine.found[1]);
            if start == end && self.last == Some(end) {
                if end >= text.len() {
                    return None;
                }
                self.from = end + decode(text, end).1;
                continue;
            }
            self.from = end;
            self.last = Some(end);
            return Some((start, end));
        }
    }
}

/// `by` with `$1`, `${1}` and `${name}` as the groups of the match, and `$$` as a `$`. What names no group stays as it is.
fn expand(by: &[u8], program: &Program, text: &[u8], places: &[usize], out: &mut Vec<u8>) {
    let mut at = 0;
    while at < by.len() {
        let rest = &by[at..];
        if rest[0] != b'$' {
            let run = rest.iter().position(|c| *c == b'$').unwrap_or(rest.len());
            out.extend_from_slice(&rest[..run]);
            at += run;
            continue;
        }
        if rest.get(1) == Some(&b'$') {
            out.push(b'$');
            at += 2;
            continue;
        }
        let braces = rest.get(1) == Some(&b'{');
        let from = 1 + usize::from(braces);
        let size = rest[from..].iter().take_while(|c| if braces { **c != b'}' } else { c.is_ascii_digit() }).count();
        let name = &rest[from..from + size];
        let used = from + size + usize::from(braces);
        let group = if used > rest.len() || name.is_empty() {
            None
        } else if name.iter().all(u8::is_ascii_digit) {
            // a number that does not fit is of no group
            std::str::from_utf8(name).ok().and_then(|n| n.parse::<usize>().ok()).filter(|n| *n <= program.names.len())
        } else {
            program.names.iter().position(|n| n.as_bytes() == name).map(|i| i + 1)
        };
        let Some(group) = group else {
            out.push(b'$');
            at += 1;
            continue;
        };
        if let (Some(&start), Some(&end)) = (places.get(group * 2), places.get(group * 2 + 1)) {
            if end != NONE && start != NONE {
                out.extend_from_slice(&text[start..end]);
            }
        }
        at += used;
    }
}

// ---- what the module calls ----

struct Kept {
    pattern: Vec<u8>,
    program: Result<Program, String>,
}

struct State {
    /// The last one used is the first.
    kept: Vec<Kept>,
    machine: Machine,
    problem: Buffer,
    out: Buffer,
    items: Vec<Buffer>,
    /// The text of the last `find` from byte `base` to the end of its last match, and for each match the
    /// places of its groups (`width` of them, in bytes of all the text).
    text: Vec<u8>,
    base: usize,
    found: Vec<usize>,
    width: usize,
    /// For each match, where it starts and ends in characters.
    positions: Vec<(i64, i64)>,
    /// The number of each group with a name, in order.
    named: Vec<usize>,
}

per_thread! {
    static STATE: State = State {
        kept: Vec::new(), machine: Machine::new(), problem: Buffer::new(), out: Buffer::new(), items: Vec::new(),
        text: Vec::new(), base: 0, found: Vec::new(), width: 0, positions: Vec::new(), named: Vec::new(),
    };
}

/// The program of a pattern, compiled now if it is not one of the last ones.
fn program<'a>(kept: &'a mut Vec<Kept>, pattern: &[u8]) -> &'a Result<Program, String> {
    match kept.iter().position(|k| k.pattern == pattern) {
        Some(at) => kept[..=at].rotate_right(1),
        None => {
            kept.truncate(KEPT - 1);
            // one that is too long is not kept: only what says so
            let short = &pattern[..pattern.len().min(LONGEST + 1)];
            kept.insert(0, Kept { pattern: short.to_vec(), program: compile(pattern) });
        }
    }
    &kept[0].program
}

/// Characters before each byte, for bytes that only grow.
struct Counter {
    byte: usize,
    chars: i64,
}

impl Counter {
    fn at(&mut self, text: &[u8], byte: usize) -> i64 {
        self.chars += text[self.byte..byte].iter().filter(|c| **c & 0xC0 != 0x80).count() as i64;
        self.byte = byte;
        self.chars
    }
}

/// The number of groups, or -1 with the problem of the pattern.
#[no_mangle]
pub unsafe extern "C" fn fogu_regex_compile(pattern: Str) -> i64 {
    let state = STATE.get();
    match program(&mut state.kept, bytes(pattern)) {
        Ok(program) => program.names.len() as i64,
        Err(why) => {
            state.problem.set(why);
            -1
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_regex_problem() -> Str {
    STATE.get().problem.pointer()
}

/// The name of group `group`, from 1; empty if it has none.
#[no_mangle]
pub unsafe extern "C" fn fogu_regex_name(pattern: Str, group: i64) -> Str {
    let state = STATE.get();
    let name = program(&mut state.kept, bytes(pattern)).as_ref().ok().and_then(|p| p.names.get(size(group - 1)));
    state.out.set(name.map_or("", |n| n.as_str()));
    state.out.pointer()
}

/// Is there a match? `whole`: of all the text.
#[no_mangle]
pub unsafe extern "C" fn fogu_regex_test(pattern: Str, text: Str, whole: i64) -> i64 {
    let state = STATE.get();
    let Ok(program) = program(&mut state.kept, bytes(pattern)) else { return 0 };
    state.machine.search(program, bytes(text), 0, 0, whole != 0).into()
}

/// The first match, or all of them: how many. They are read with `fogu_regex_position` and `fogu_regex_part`.
#[no_mangle]
pub unsafe extern "C" fn fogu_regex_find(pattern: Str, text: Str, all: i64) -> i64 {
    let state = STATE.get();
    let text = bytes(text);
    state.found.clear();
    state.positions.clear();
    state.named.clear();
    state.text.clear();
    let Ok(program) = program(&mut state.kept, bytes(pattern)) else { return 0 };
    state.width = program.places();
    state.named.extend((1..=program.names.len()).filter(|g| !program.names[g - 1].is_empty()));
    let mut matches = Matches { from: 0, last: None };
    let mut counter = Counter { byte: 0, chars: 0 };
    while let Some((start, end)) = matches.next(&mut state.machine, program, text, state.width) {
        state.found.extend_from_slice(&state.machine.found);
        state.positions.push((counter.at(text, start), counter.at(text, end)));
        if all == 0 {
            break;
        }
    }
    if let (Some(&first), Some(&[.., last])) = (state.found.first(), state.found.chunks(state.width).last().map(|m| &m[..2])) {
        state.base = first;
        state.text.extend_from_slice(&text[first..last]);
    }
    state.positions.len() as i64
}

/// Where match `index` starts, or ends: in characters.
#[no_mangle]
pub unsafe extern "C" fn fogu_regex_position(index: i64, end: i64) -> i64 {
    STATE.get().positions.get(index as usize).map_or(-1, |p| if end != 0 { p.1 } else { p.0 })
}

unsafe fn part(index: i64, group: usize) -> Str {
    let state = STATE.get();
    state.out.0.clear();
    let places = (index as usize).checked_mul(state.width).and_then(|at| state.found.get(at..at.checked_add(state.width)?));
    let group = group.min(MOST_GROUPS + 1) * 2;
    if let Some(&[start, end]) = places.and_then(|p| p.get(group..group + 2)) {
        if start != NONE && end != NONE {
            state.out.add(&state.text[start - state.base..end - state.base]);
        }
    }
    state.out.pointer()
}

/// The text of group `group` of match `index`; 0 is all the match. Empty if the group took no part.
#[no_mangle]
pub unsafe extern "C" fn fogu_regex_part(index: i64, group: i64) -> Str {
    part(index, size(group.max(0)))
}

/// The same for the group that has the name number `name`, from 0.
#[no_mangle]
pub unsafe extern "C" fn fogu_regex_named(index: i64, name: i64) -> Str {
    let group = STATE.get().named.get(name as usize).copied().unwrap_or(NONE);
    part(index, group)
}

/// The text with the first match, or every match, replaced by `by`.
#[no_mangle]
pub unsafe extern "C" fn fogu_regex_replace(pattern: Str, text: Str, by: Str, all: i64) -> Str {
    let state = STATE.get();
    let (text, by) = (bytes(text), bytes(by));
    state.out.0.clear();
    let Ok(program) = program(&mut state.kept, bytes(pattern)) else {
        state.out.add(text);
        return state.out.pointer();
    };
    let width = if by.contains(&b'$') { program.places() } else { 2 };
    let mut matches = Matches { from: 0, last: None };
    let mut copied = 0;
    while let Some((start, end)) = matches.next(&mut state.machine, program, text, width) {
        state.out.add(&text[copied..start]);
        expand(by, program, text, &state.machine.found, &mut state.out.0);
        copied = end;
        if all == 0 {
            break;
        }
    }
    state.out.add(&text[copied..]);
    state.out.pointer()
}

/// The parts of the text between the matches: how many, for `fogu_regex_item`. With `limit` > 0, at most that
/// many, and the last one is the rest of the text.
#[no_mangle]
pub unsafe extern "C" fn fogu_regex_split(pattern: Str, text: Str, limit: i64) -> i64 {
    let state = STATE.get();
    let text = bytes(text);
    state.items.clear();
    let mut copied = 0;
    if let Ok(program) = program(&mut state.kept, bytes(pattern)) {
        let mut matches = Matches { from: 0, last: None };
        while limit <= 0 || (state.items.len() as i64) < limit - 1 {
            let Some((start, end)) = matches.next(&mut state.machine, program, text, 2) else { break };
            state.items.push(Buffer(text[copied..start].to_vec()));
            copied = end;
        }
    }
    state.items.push(Buffer(text[copied..].to_vec()));
    state.items.len() as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_regex_item(index: i64) -> Str {
    let state = STATE.get();
    match state.items.get_mut(index as usize) {
        Some(item) => item.pointer(),
        None => c"".as_ptr(),
    }
}

/// A pattern that matches exactly this text.
#[no_mangle]
pub unsafe extern "C" fn fogu_regex_escape(text: Str) -> Str {
    let state = STATE.get();
    state.out.0.clear();
    for &c in bytes(text) {
        if SPECIAL.contains(&c) {
            state.out.0.push(b'\\');
        }
        state.out.0.push(c);
    }
    state.out.pointer()
}

/// A pattern for the rest of the library, in any thread.
pub struct Matcher {
    program: Program,
    machine: Machine,
}

impl Matcher {
    pub fn new(pattern: &str) -> Result<Matcher, String> {
        Ok(Matcher { program: compile(pattern.as_bytes())?, machine: Machine::new() })
    }

    pub fn is_match(&mut self, text: &str) -> bool {
        self.machine.search(&self.program, text.as_bytes(), 0, 0, false)
    }
}

const SPECIAL: &[u8] = b"\\.+*?()|[]{}^$#&-~";

/// The pattern of a text that is only itself.
pub fn escape_text(text: &str) -> String {
    text.chars().flat_map(|c| (c.is_ascii() && SPECIAL.contains(&(c as u8))).then_some('\\').into_iter().chain([c])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The places of the first match, in bytes: of all of it and of each group.
    fn find(pattern: &str, text: &str) -> Option<Vec<Option<(usize, usize)>>> {
        let program = compile(pattern.as_bytes()).unwrap_or_else(|e| panic!("{pattern}: {e}"));
        let mut machine = Machine::new();
        machine.search(&program, text.as_bytes(), 0, program.places(), false).then(|| {
            machine.found.chunks(2).map(|p| (p[0] != NONE).then_some((p[0], p[1]))).collect()
        })
    }

    fn first<'a>(pattern: &str, text: &'a str) -> Option<&'a str> {
        find(pattern, text).map(|m| &text[m[0].unwrap().0..m[0].unwrap().1])
    }

    fn all<'a>(pattern: &str, text: &'a str) -> Vec<&'a str> {
        let program = compile(pattern.as_bytes()).unwrap();
        let (mut machine, mut matches, mut found) = (Machine::new(), Matches { from: 0, last: None }, Vec::new());
        while let Some((start, end)) = matches.next(&mut machine, &program, text.as_bytes(), 2) {
            found.push(&text[start..end]);
        }
        found
    }

    fn whole(pattern: &str, text: &str) -> bool {
        let program = compile(pattern.as_bytes()).unwrap();
        Machine::new().search(&program, text.as_bytes(), 0, 0, true)
    }

    fn replaced(pattern: &str, text: &str, by: &str) -> String {
        let program = compile(pattern.as_bytes()).unwrap();
        let (mut machine, mut matches, mut out, mut copied) = (Machine::new(), Matches { from: 0, last: None }, Vec::new(), 0);
        while let Some((start, end)) = matches.next(&mut machine, &program, text.as_bytes(), program.places()) {
            out.extend_from_slice(&text.as_bytes()[copied..start]);
            expand(by.as_bytes(), &program, text.as_bytes(), &machine.found, &mut out);
            copied = end;
        }
        out.extend_from_slice(&text.as_bytes()[copied..]);
        String::from_utf8(out).unwrap()
    }

    fn problem(pattern: &str) -> String {
        compile(pattern.as_bytes()).err().unwrap_or_else(|| panic!("{pattern} is accepted"))
    }

    #[test]
    fn the_first_match_and_the_one_that_the_pattern_prefers() {
        assert_eq!(first("b+", "aabbbc"), Some("bbb"));
        assert_eq!(first("b+?", "aabbbc"), Some("b"));
        assert_eq!(first("a|ab", "xab"), Some("a"));
        assert_eq!(first("ab|a", "xab"), Some("ab"));
        assert_eq!(first("a*?", "aaa"), Some(""));
        assert_eq!(first("a??b", "ab"), Some("ab"));
        assert_eq!(first("<.*>", "<a><b>"), Some("<a><b>"));
        assert_eq!(first("<.*?>", "<a><b>"), Some("<a>"));
        assert_eq!(first("x", "abc"), None);
        assert_eq!(first("", "abc"), Some(""));
        assert_eq!(first("a{2}", "aaaa"), Some("aa"));
        assert_eq!(first("a{2,}", "aaaa"), Some("aaaa"));
        assert_eq!(first("a{2,3}", "aaaa"), Some("aaa"));
        assert_eq!(first("a{2,3}?", "aaaa"), Some("aa"));
        assert_eq!(first("a{0}b", "ab"), Some("b"));
        assert_eq!(first("a{,2}", "a{,2}"), Some("a{,2}"));
        assert_eq!(first("a{x", "a{x"), Some("a{x"));
        assert_eq!(first("(?:ab)+", "ababa"), Some("abab"));
        assert_eq!(first("(a*)*", "aa"), Some("aa"));
        assert_eq!(first("(a|b)*c", "abbac"), Some("abbac"));
        assert_eq!(first("(?:)+x", "x"), Some("x"));
        // an empty alternative first is the one that is taken
        assert_eq!(first("(|a)*", "aa"), Some(""));
        assert_eq!(first("(|a)+", "aa"), Some(""));
        assert_eq!(first("(a|)*", "aa"), Some("aa"));
        assert_eq!(first("(?:|a)*?b", "aab"), Some("aab"));
        assert_eq!(first("(a*?)*", "aa"), Some(""));
        assert_eq!(first("(a*)+b", "aab"), Some("aab"));
    }

    #[test]
    fn groups() {
        let m = find("(\\w+)@(?P<host>\\w+)(\\.\\w+)?(z)?", "to ana@fogu.dev!").unwrap();
        assert_eq!(m, vec![Some((3, 15)), Some((3, 6)), Some((7, 11)), Some((11, 15)), None]);
        // of a group that repeats, the last time
        assert_eq!(find("(?:(a)|(b))+", "ab").unwrap(), vec![Some((0, 2)), Some((0, 1)), Some((1, 2))]);
        assert_eq!(find("(a)|(b)", "b").unwrap(), vec![Some((0, 1)), None, Some((0, 1))]);
        let program = compile(b"(?<year>\\d+)-(\\d+)-(?P<day>\\d+)").unwrap();
        assert_eq!(program.names, ["year", "", "day"]);
    }

    #[test]
    fn classes_and_characters() {
        assert_eq!(first("[a-c]+", "xxabcd"), Some("abc"));
        assert_eq!(first("[^a-c]+", "abxyc"), Some("xy"));
        assert_eq!(first("[]a]+", "a]b"), Some("a]"));
        assert_eq!(first("[^]a]+", "]ab"), Some("b"));
        assert_eq!(first("[a-]+", "-a-b"), Some("-a-"));
        assert_eq!(first("[\\d.]+", "v1.25b"), Some("1.25"));
        assert_eq!(first("[\\D]+", "12ab3"), Some("ab"));
        assert_eq!(first("[\\w-]+", "a-b c"), Some("a-b"));
        assert_eq!(first("[[:alpha:]_]+", "12ab_c3"), Some("ab_c"));
        assert_eq!(first("[\\x41-\\u0043]+", "xABCD"), Some("ABC"));
        assert_eq!(first("\\x{1F600}+", "a😀😀b"), Some("😀😀"));
        assert_eq!(first("\\w+", "  ação_1 x"), Some("ação_1"));
        assert_eq!(first("\\W+", "ação, x"), Some(", "));
        assert_eq!(first("\\d+", "a٣12b"), Some("12"));
        assert_eq!(first("\\s+", "a \t\n\u{a0}b"), Some(" \t\n\u{a0}"));
        assert_eq!(first("\\S+", " ab "), Some("ab"));
        assert_eq!(first("a.c", "a\nc aéc"), Some("aéc"));
        assert_eq!(first("(?s)a.c", "a\nc"), Some("a\nc"));
        assert_eq!(first("\\.\\*\\\\", "a.*\\"), Some(".*\\"));
        assert_eq!(first("[é-í]", "aêb"), Some("ê"));
    }

    #[test]
    fn anchors_and_words() {
        assert_eq!(first("^a", "ba"), None);
        assert_eq!(first("a$", "ab"), None);
        assert_eq!(first("a$", "a\n"), None);
        assert_eq!(all("(?m)^\\w+$", "one\ntwo\n\nthree"), ["one", "two", "three"]);
        assert_eq!(all("(?m)\\Aa|b\\z", "a\nab"), ["a", "b"]);
        assert_eq!(all("\\bé\\w*", "é été,élan xé"), ["é", "été", "élan"]);
        assert_eq!(all("\\Ba", "a ba aa"), ["a", "a"]);
        assert_eq!(first("^$", ""), Some(""));
        assert_eq!(all("^a", "aaa"), ["a"]);
    }

    #[test]
    fn flags() {
        assert_eq!(first("(?i)straße|ÁGUA", "Água"), Some("Água"));
        assert_eq!(first("(?i)[a-c]+", "xAbCd"), Some("AbC"));
        assert_eq!(first("(?i)[^a-c]+", "AbxYc"), Some("xY"));
        assert_eq!(first("a(?i)b", "aB"), Some("aB"));
        assert_eq!(first("a(?i)b", "AB"), None);
        assert_eq!(first("(?i:a)b", "Ab"), Some("Ab"));
        assert_eq!(first("(?i:a)b", "AB"), None);
        assert_eq!(first("((?i)a)b", "AB"), None);
        assert_eq!(first("(?i)a(?-i)b", "AB"), None);
        assert_eq!(first("(?i)a(?-i:b)C", "Abc"), Some("Abc"));
        assert_eq!(first("(?is)a.B", "A\nb"), Some("A\nb"));
        assert_eq!(first("(?x) a b # the letters\n c+ \\  [ ]", "abcc  "), Some("abcc  "));
        assert_eq!(first("(?x)a {2}", "aa"), Some("aa"));
    }

    #[test]
    fn every_match() {
        assert_eq!(all("\\d+", "a1b22c333"), ["1", "22", "333"]);
        assert_eq!(all("a*", "baaa"), ["", "aaa"]);
        assert_eq!(all("", "aé"), ["", "", ""]);
        assert_eq!(all("a|", "aba"), ["a", "a"]);
        assert_eq!(all("\\b", "ab cd"), ["", "", "", ""]);
        assert!(whole("a|ab", "ab"));
        assert!(!whole("a|ab", "abc"));
        assert!(whole("", ""));
        assert!(whole("a*?", "aaa"));
        assert!(!whole("a", "a\n"));
    }

    #[test]
    fn replacing() {
        assert_eq!(replaced("(\\w+)@(?<host>\\w+)", "a@x b@y", "${host}:$1"), "x:a y:b");
        assert_eq!(replaced("a", "banana", "$$0"), "b$0n$0n$0");
        assert_eq!(replaced("(a)(b)?", "ac", "[$2$1$0]"), "[aa]c");
        assert_eq!(replaced("(a)", "a", "$3 ${x} ${1 $ ${1}0 $1x"), "$3 ${x} ${1 $ a0 ax");
        assert_eq!(replaced("a*", "baac", "-"), "-b-c-");
        assert_eq!(replaced("é", "été", "e"), "ete");
        assert_eq!(replaced("x", "abc", "y"), "abc");
        assert_eq!(replaced("(a)", "a", "$99999999999999999999"), "$99999999999999999999");
    }

    #[test]
    fn what_is_not_a_pattern() {
        for (pattern, at, why) in [
            ("a(b", 1, "'(' without ')'"),
            ("ab)", 2, "')' without '('"),
            ("[ab", 0, "'[' without ']'"),
            ("[]", 0, "'[' without ']'"),
            ("*a", 0, "nothing for '*' to repeat"),
            ("a|+", 2, "nothing for '+' to repeat"),
            ("(?i)?", 4, "nothing for '?' to repeat"),
            ("{2}", 0, "nothing for '{' to repeat"),
            ("a**", 2, "cannot be repeated"),
            ("a+{2}", 2, "cannot be repeated"),
            ("a{3,2}", 1, "the smaller one"),
            ("a{1001}", 2, "goes up to 1000"),
            ("a{1,99999999999}", 4, "goes up to 1000"),
            ("a\\", 1, "ends with"),
            ("\\1", 0, "backreferences"),
            ("\\k<a>", 0, "backreferences"),
            ("(?P=a)", 0, "backreferences"),
            ("a(?=b)", 1, "lookaround"),
            ("(?<!a)b", 0, "lookaround"),
            ("\\pL", 0, "Unicode classes"),
            ("\\q", 0, "no meaning"),
            ("\\xZZ", 0, "code of a character"),
            ("\\x{110000}", 0, "code of a character"),
            ("\\x{}", 0, "code of a character"),
            ("\\u00", 0, "code of a character"),
            ("\\x00", 0, "code of a character"),
            ("[z-a]", 1, "smaller character"),
            ("[a-\\d]", 1, "ends with a character"),
            ("[\\b]", 1, "not valid inside"),
            ("[[:nothing:]]", 1, "classes with a name"),
            ("(?<1a>x)", 3, "name of a group"),
            ("(?<a>x)(?<a>y)", 10, "two groups"),
            ("(?<>x)", 3, "name of a group"),
            ("(?z)", 2, "after '(?'"),
            ("(?)", 2, "after '(?'"),
            ("(?i-)", 4, "after '(?'"),
            ("(?i", 0, "'(' without ')'"),
        ] {
            let said = problem(pattern);
            assert!(said.starts_with(&format!("invalid regex at position {at}: ")) && said.contains(why), "{pattern}: {said}");
        }
    }

    #[test]
    fn limits() {
        assert!(problem(&"a".repeat(LONGEST + 1)).contains("more than 10000 bytes"));
        assert!(compile("a".repeat(LONGEST - 10).as_bytes()).is_ok());
        assert_eq!(problem("(?:a{1000}){1000}"), "invalid regex: the pattern is too large");
        assert_eq!(problem("((((a{100}){100}){100}){100})"), "invalid regex: the pattern is too large");
        assert!(compile(b"(?:(?:(?:){1000}){1000}){1000}").is_ok());
        assert!(compile(b"(?:(?:(?:){0,1000}){0,1000}){0,1000}").is_ok());
        assert!(compile(b"(?:(?:(?:)*){1000}){1000}").is_ok());
        assert!(problem(&"(a)".repeat(MOST_GROUPS + 1)).contains("more than 100 groups"));
        // many groups leave room for fewer instructions
        assert!(compile(format!("{}b{{1000}}", "(a)".repeat(MOST_GROUPS)).as_bytes()).is_ok());
        assert_eq!(problem(&format!("{}(?:b{{1000}}){{3}}", "(a)".repeat(MOST_GROUPS))), "invalid regex: the pattern is too large");
        assert!(compile(format!("{}a{}", "(".repeat(DEEPEST), ")".repeat(DEEPEST)).as_bytes()).is_ok());
        assert!(problem(&format!("{}a{}", "(?:".repeat(DEEPEST + 1), ")".repeat(DEEPEST + 1))).contains("inside each other"));
        assert!(compile("(".repeat(5000).as_bytes()).is_err());
        assert!(compile("[".repeat(5000).as_bytes()).is_err());
    }

    /// With backtracking these take longer than the age of the universe.
    #[test]
    fn the_time_does_not_depend_on_the_pattern() {
        let text = format!("{}b", "a".repeat(50_000));
        let started = std::time::Instant::now();
        for pattern in ["(a+)+$", "(a|aa)+$", "(.*a){20}$", "^(([a-z])+.)+[A-Z]([a-z])+$", "(?:a?){50}a{50}$", "(x+x+)+y"] {
            assert_eq!(first(pattern, &text), None, "{pattern}");
        }
        // at the end of the text, with nothing
        for pattern in ["(a*)*$", "(a|a?)+$"] {
            assert_eq!(find(pattern, &text).unwrap()[0], Some((50_001, 50_001)), "{pattern}");
        }
        assert!(whole("(a+)+b", &text));
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    #[test]
    fn text_that_is_not_utf8() {
        let program = compile(b"a.+?b|\\w+").unwrap();
        let mut machine = Machine::new();
        for text in [&b"a\xFF\xC3b"[..], b"\x80\x80", b"\xF0\x9F", b"x\xED\xA0\x80y", b"\xC3"] {
            let mut matches = Matches { from: 0, last: None };
            while let Some((start, end)) = matches.next(&mut machine, &program, text, program.places()) {
                assert!(start <= end && end <= text.len());
            }
        }
        assert_eq!(decode(b"\xC3\xA9", 0), (Some(0xE9), 2));
        assert_eq!(decode(b"\xC0\x80", 0), (Some(0xFFFD), 1));
        assert_eq!(before("aé".as_bytes(), 3), Some(0xE9));
        assert_eq!(before(b"a\xA9", 2), Some(0xFFFD));
    }

    #[test]
    fn the_last_patterns_are_kept() {
        let mut kept = Vec::new();
        for i in 0..KEPT + 5 {
            assert!(program(&mut kept, format!("a{{{i}}}").as_bytes()).is_ok());
        }
        assert_eq!(kept.len(), KEPT);
        assert!(program(&mut kept, b"(").is_err());
        assert!(program(&mut kept, b"a{20}").is_ok());
        assert_eq!((kept[0].pattern.as_slice(), kept[1].pattern.as_slice(), kept.len()), (&b"a{20}"[..], &b"("[..], KEPT));
        assert!(program(&mut kept, "a".repeat(50_000).as_bytes()).is_err());
        assert_eq!(kept[0].pattern.len(), LONGEST + 1);
    }
}
