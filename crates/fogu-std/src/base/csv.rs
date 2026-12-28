//! `fogu:csv`: tables as text (RFC 4180). A cell in quotes may have anything, with each quote twice.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::output::die;
use crate::runtime::text::{bytes, Str};

const DELIMITERS: [u8; 4] = *b",;\t|";

struct Row {
    /// Where it starts, from 1.
    line: i64,
    cells: Vec<Buffer>,
}

per_thread! {
    static ROWS: Vec<Row> = Vec::new();
    static PROBLEM: Buffer = Buffer::new();
    static OUT: Buffer = Buffer::new();
}

/// "" is not known: a file says it by how it starts.
unsafe fn delimiter(s: Str) -> Option<u8> {
    match bytes(s) {
        [] => None,
        [c] if c.is_ascii() && !matches!(c, b'"' | b'\n' | b'\r') => Some(*c),
        other => die(format!("csv: the delimiter has to be one ASCII character, got '{}'", String::from_utf8_lossy(other))),
    }
}

/// The one that the first line has more times, not counting what is in quotes.
fn guess(text: &[u8]) -> u8 {
    let mut counts = [0; 4];
    let mut quoted = false;
    for c in text {
        match c {
            b'"' => quoted = !quoted,
            b'\n' if !quoted => break,
            c if !quoted => {
                if let Some(i) = DELIMITERS.iter().position(|d| d == c) {
                    counts[i] += 1;
                }
            }
            _ => {}
        }
    }
    let most = counts.iter().max().copied().unwrap_or(0);
    DELIMITERS[counts.iter().position(|n| *n == most).unwrap_or(0)]
}

fn parse(text: &[u8], delimiter: u8) -> Result<Vec<Row>, String> {
    let mut rows = vec![];
    let mut at = 0;
    let mut line = 1;
    while at < text.len() {
        let start = at;
        let mut row = Row { line, cells: vec![] };
        loop {
            let mut cell = vec![];
            if text.get(at) == Some(&b'"') {
                let opened = line;
                at += 1;
                loop {
                    match text.get(at) {
                        None => return Err(format!("csv: the quote opened in line {opened} is not closed")),
                        Some(b'"') if text.get(at + 1) == Some(&b'"') => at += 1,
                        Some(b'"') => break,
                        Some(c) => line += i64::from(*c == b'\n'),
                    }
                    cell.push(text[at]);
                    at += 1;
                }
                at += 1;
            }
            let rest = text[at..].iter().position(|c| *c == delimiter || *c == b'\n').unwrap_or(text.len() - at);
            let end = text.get(at + rest);
            let plain = &text[at..at + rest];
            cell.extend_from_slice(if end == Some(&delimiter) { plain } else { plain.strip_suffix(b"\r").unwrap_or(plain) });
            row.cells.push(Buffer(cell));
            at += rest + 1;
            if end != Some(&delimiter) {
                break;
            }
        }
        line += 1;
        // an empty line is not a row
        if !matches!(&text[start..at.min(text.len())], b"\n" | b"\r\n" | b"\r") {
            rows.push(row);
        }
    }
    Ok(rows)
}

/// How many rows, or -1 and a problem.
#[no_mangle]
pub unsafe extern "C" fn fogu_csv_parse(text: Str, by: Str) -> i64 {
    let text = bytes(text);
    let text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(text);
    match parse(text, delimiter(by).unwrap_or_else(|| guess(text))) {
        Ok(rows) => {
            *ROWS.get() = rows;
            ROWS.get().len() as i64
        }
        Err(why) => {
            PROBLEM.get().set(why);
            -1
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_csv_problem() -> Str {
    PROBLEM.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_csv_line(row: i64) -> i64 {
    ROWS.get()[row as usize].line
}
#[no_mangle]
pub unsafe extern "C" fn fogu_csv_size(row: i64) -> i64 {
    ROWS.get()[row as usize].cells.len() as i64
}
#[no_mangle]
pub unsafe extern "C" fn fogu_csv_cell(row: i64, i: i64) -> Str {
    ROWS.get()[row as usize].cells[i as usize].pointer()
}
/// The program has copied the rows.
#[no_mangle]
pub unsafe extern "C" fn fogu_csv_forget() {
    *ROWS.get() = Vec::new();
}

#[no_mangle]
pub unsafe extern "C" fn fogu_csv_start() {
    OUT.get().set("");
}
/// The cell `i` of a row with `count`.
#[no_mangle]
pub unsafe extern "C" fn fogu_csv_add(cell: Str, i: i64, count: i64, by: Str) {
    let (out, cell) = (OUT.get(), bytes(cell));
    let by = delimiter(by).unwrap_or(b',');
    // alone and empty, it would be an empty line
    if (cell.is_empty() && count == 1) || cell.iter().any(|c| *c == by || matches!(c, b'"' | b'\n' | b'\r')) {
        out.add("\"");
        for part in cell.split_inclusive(|c| *c == b'"') {
            out.add(part);
            if part.ends_with(b"\"") {
                out.add("\"");
            }
        }
        out.add("\"");
    } else {
        out.add(cell);
    }
    out.add(if i + 1 == count { [b'\n'] } else { [by] });
}
#[no_mangle]
pub unsafe extern "C" fn fogu_csv_out() -> Str {
    OUT.get().pointer()
}
