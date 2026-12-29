//! What a text of data gives, value by value, in order: `fogu:json/tree` makes the `Json` of it. The readers of
//! `fogu:json5` and `fogu:yaml` leave it here.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::Str;
use std::collections::VecDeque;

/// Levels of lists and maps, one inside the other: as in `fogu:json`.
pub const DEEPEST: usize = 200;
pub const LEVELS: &str = "too many levels";
pub const ZERO: &str = "text cannot have a zero character";

#[derive(Clone)]
pub enum Token {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(Vec<u8>),
    /// Of the value that comes next, in a map.
    Key(Vec<u8>),
    Map,
    List,
    End,
}

struct Tree {
    tokens: VecDeque<Token>,
    text: Buffer,
    integer: i64,
    number: f64,
    problem: Buffer,
}
per_thread! { static TREE: Tree = Tree { tokens: VecDeque::new(), text: Buffer::new(), integer: 0, number: 0.0, problem: Buffer::new() }; }

/// 1 if there is something to take, 0 if there was a problem.
pub unsafe fn give(read: Result<Vec<Token>, String>) -> i64 {
    let tree = TREE.get();
    match read {
        Ok(tokens) => {
            tree.tokens = tokens.into();
            1
        }
        Err(why) => {
            tree.tokens.clear();
            tree.problem.set(why);
            0
        }
    }
}

/// "line 2, column 5" of a place in the text; the column counts characters.
pub fn place(source: &[u8], at: usize) -> String {
    let before = &source[..at.min(source.len())];
    let start = before.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
    let line = before.iter().filter(|c| **c == b'\n').count() + 1;
    let column = before[start..].iter().filter(|c| **c & 0xC0 != 0x80).count() + 1;
    format!("line {line}, column {column}")
}

/// `s` text, `k` key, `i` int, `f` float, `t` bool, `n` null, `{`, `[`, and `]` the end of either; 0 the end.
#[no_mangle]
pub unsafe extern "C" fn fogu_json_tree_next() -> i64 {
    let tree = TREE.get();
    let token = match tree.tokens.pop_front() {
        None => 0,
        Some(Token::Null) => b'n',
        Some(Token::Bool(b)) => {
            tree.integer = b.into();
            b't'
        }
        Some(Token::Int(i)) => {
            tree.integer = i;
            b'i'
        }
        Some(Token::Float(f)) => {
            tree.number = f;
            b'f'
        }
        Some(Token::Text(s)) => {
            tree.text = Buffer(s);
            b's'
        }
        Some(Token::Key(s)) => {
            tree.text = Buffer(s);
            b'k'
        }
        Some(Token::Map) => b'{',
        Some(Token::List) => b'[',
        Some(Token::End) => b']',
    };
    token.into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_tree_text() -> Str {
    TREE.get().text.pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_tree_integer() -> i64 {
    TREE.get().integer
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_tree_number() -> f64 {
    TREE.get().number
}
#[no_mangle]
pub unsafe extern "C" fn fogu_json_tree_problem() -> Str {
    TREE.get().problem.pointer()
}
