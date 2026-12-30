//! `fogu:excel`: the cells of a sheet, read with `calamine` and written with `rust_xlsxwriter`. What goes in and out is
//! `Json`: see `base/tree.rs`.

use super::tree::{give, Token};
use crate::runtime::text::{bytes, Str};
use crate::runtime::worker::{Effect, FILES};
use crate::system::{name, reason};
use calamine::{Data, DataRef, Reader, Sheets};
use rust_xlsxwriter::{Format, Workbook, Worksheet, XlsxError};
use serde_json::Value;
use std::collections::HashSet;
use std::io::BufReader;
use std::path::PathBuf;

type Done<T> = Result<T, String>;
type Book = Sheets<BufReader<std::fs::File>>;

/// Values that a sheet can give: one cell at the end of an empty sheet makes a lot of nothing.
const MOST: usize = 20_000_000;

unsafe fn text(s: Str) -> String {
    String::from_utf8_lossy(bytes(s)).into_owned()
}

fn native(p: &str) -> PathBuf {
    name(p.as_bytes()).into()
}

// ---- reading ----

fn open(path: &str) -> Done<Book> {
    // the system's reason, and not the one of each kind of file
    std::fs::File::open(native(path)).map_err(|e| format!("{path}: {}", reason(&e)))?;
    calamine::open_workbook_auto(native(path)).map_err(|e| format!("{path}: it is not a workbook ({e})"))
}

fn number(f: f64) -> Token {
    if f.fract() == 0.0 && f.abs() < 9e15 {
        Token::Int(f as i64)
    } else {
        Token::Float(f)
    }
}

/// A date is ISO text; a time that has no date is "10:30:00"; a duration is a number of days.
fn moment(d: &calamine::ExcelDateTime) -> Token {
    if d.is_duration() {
        return Token::Float(d.as_f64());
    }
    // rounded to the second, that a fraction of a day does not give exactly
    let whole = (d.as_f64() * 86400.0).round() as i64;
    if (0..86400).contains(&whole) {
        return word(format!("{:02}:{:02}:{:02}", whole / 3600, whole / 60 % 60, whole % 60));
    }
    let (y, m, day, h, min, s, milli) = d.to_ymd_hms_milli();
    if (h, min, s, milli) == (0, 0, 0, 0) {
        word(format!("{y:04}-{m:02}-{day:02}"))
    } else if milli == 0 {
        word(format!("{y:04}-{m:02}-{day:02}T{h:02}:{min:02}:{s:02}"))
    } else {
        word(format!("{y:04}-{m:02}-{day:02}T{h:02}:{min:02}:{s:02}.{milli:03}"))
    }
}

fn word(s: impl Into<String>) -> Token {
    // a text of the language has no zero
    Token::Text(s.into().replace('\0', "\u{fffd}").into_bytes())
}

fn value(cell: DataRef) -> Token {
    match cell {
        DataRef::Int(n) => Token::Int(n),
        DataRef::Float(f) => number(f),
        DataRef::String(s) | DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => word(s),
        DataRef::SharedString(s) => word(s),
        DataRef::Bool(b) => Token::Bool(b),
        DataRef::DateTime(d) => moment(&d),
        DataRef::Error(e) => word(e.to_string()),
        DataRef::Empty => Token::Null,
    }
}

type Cell = (u32, u32, Token);

/// The cells that have something, in order.
fn cells(book: &mut Book, sheet: &str, path: &str) -> Done<Vec<Cell>> {
    let bad = |e: String| format!("{path}: '{sheet}': {e}");
    let mut out: Vec<Cell> = Vec::new();
    if let Sheets::Xlsx(x) = book {
        // one by one: the crate makes the whole rectangle, that a file can say is of thousands of millions
        let mut reader = x.worksheet_cells_reader(sheet).map_err(|e| bad(e.to_string()))?;
        while let Some(c) = reader.next_cell().map_err(|e| bad(e.to_string()))? {
            let (row, column) = c.get_position();
            let v = value(c.get_value().clone());
            if !matches!(v, Token::Null) {
                out.push((row, column, v));
            }
        }
        out.sort_by_key(|c| (c.0, c.1));
        out.dedup_by_key(|c| (c.0, c.1));
    } else {
        let range = book.worksheet_range(sheet).map_err(|e| bad(e.to_string()))?;
        let (top, left) = range.start().unwrap_or_default();
        for (r, c, v) in range.used_cells() {
            let v = value(match v {
                Data::Int(n) => DataRef::Int(*n),
                Data::Float(f) => DataRef::Float(*f),
                Data::String(s) => DataRef::SharedString(s),
                Data::Bool(b) => DataRef::Bool(*b),
                Data::DateTime(d) => DataRef::DateTime(*d),
                Data::DateTimeIso(s) | Data::DurationIso(s) => DataRef::SharedString(s),
                Data::Error(e) => DataRef::Error(e.clone()),
                Data::Empty => DataRef::Empty,
            });
            if !matches!(v, Token::Null) {
                out.push((top + r as u32, left + c as u32, v));
            }
        }
    }
    Ok(out)
}

/// The rows that are not empty, as lists or, with the first one as the names, as maps.
fn rows(all: Vec<Cell>, header: bool, path: &str, out: &mut Vec<Token>) -> Done<()> {
    out.push(Token::List);
    let left = all.iter().map(|c| c.1).min().unwrap_or(0);
    let width = all.iter().map(|c| c.1 - left + 1).max().unwrap_or(0) as usize;
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    for c in all {
        match rows.last_mut() {
            Some(row) if row[0].0 == c.0 => row.push(c),
            _ => rows.push(vec![c]),
        }
    }
    if rows.len().saturating_mul(width) > MOST {
        return Err(format!("{path}: a sheet of {} rows and {width} columns is too large", rows.len()));
    }
    let mut rows = rows.into_iter().map(|row| {
        let mut line = vec![Token::Null; width];
        for (_, c, v) in row {
            line[(c - left) as usize] = v;
        }
        line
    });
    let names = if header { rows.next().map(titles) } else { None };
    for row in rows {
        match &names {
            Some(names) => {
                out.push(Token::Map);
                for (n, v) in names.iter().zip(row) {
                    out.extend([Token::Key(n.clone()), v]);
                }
            }
            None => {
                out.push(Token::List);
                out.extend(row);
            }
        }
        out.push(Token::End);
    }
    out.push(Token::End);
    Ok(())
}

/// A name that is there twice has a number after it: one column would hide the other.
fn titles(row: Vec<Token>) -> Vec<Vec<u8>> {
    let mut seen = HashSet::new();
    let one = |(i, v)| {
        let title = match v {
            Token::Text(s) => String::from_utf8_lossy(&s).into_owned(),
            Token::Int(n) => n.to_string(),
            Token::Float(f) => f.to_string(),
            Token::Bool(b) => b.to_string(),
            _ => format!("col{}", i + 1),
        };
        let mut n = 1;
        let mut name = title.clone();
        while !seen.insert(name.clone()) {
            n += 1;
            name = format!("{title}_{n}");
        }
        name.into_bytes()
    };
    row.into_iter().enumerate().map(one).collect()
}

fn read(path: &str, sheet: &str, header: bool, every: bool) -> Done<Vec<Token>> {
    let mut book = open(path)?;
    let names = book.sheet_names();
    let mut out = Vec::new();
    if every {
        out.push(Token::Map);
        for n in &names {
            out.push(Token::Key(n.clone().into_bytes()));
            rows(cells(&mut book, n, path)?, header, path, &mut out)?;
        }
        out.push(Token::End);
        return Ok(out);
    }
    let name = match names.iter().find(|n| sheet.is_empty() || *n == sheet) {
        Some(n) => n.clone(),
        None if names.is_empty() => return Err(format!("{path}: it has no sheets")),
        None => return Err(format!("{path}: there is no sheet '{sheet}' (it has: {})", names.join(", "))),
    };
    rows(cells(&mut book, &name, path)?, header, path, &mut out)?;
    Ok(out)
}

// ---- writing ----

fn put(sheet: &mut Worksheet, row: usize, column: usize, v: &Value, bold: Option<&Format>) -> Done<()> {
    let bad = |e: XlsxError| format!("row {}, column {}: {e}", row + 1, column + 1);
    let (Ok(r), Ok(c)) = (u32::try_from(row), u16::try_from(column)) else { return Err(format!("row {}, column {}: a sheet does not have so many", row + 1, column + 1)) };
    // always as text, and never as a formula
    let words = |sheet: &mut Worksheet, s: &str| match bold {
        Some(b) => sheet.write_string_with_format(r, c, s, b).map(|_| ()).map_err(bad),
        None => sheet.write_string(r, c, s).map(|_| ()).map_err(bad),
    };
    match v {
        Value::Null => Ok(()),
        Value::Bool(b) => sheet.write_boolean(r, c, *b).map(|_| ()).map_err(bad),
        Value::String(s) => words(sheet, s),
        // a number of Excel has 53 bits: a larger int is text, or it would be another one
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) if i.unsigned_abs() > 1 << 53 => words(sheet, &i.to_string()),
            (_, Some(f)) if f.is_finite() => sheet.write_number(r, c, f).map(|_| ()).map_err(bad),
            _ => Err(format!("row {}, column {}: {n} has no value in Excel", row + 1, column + 1)),
        },
        other => words(sheet, &other.to_string()),
    }
}

fn fill(sheet: &mut Worksheet, rows: &Value) -> Done<()> {
    let Value::Array(rows) = rows else { return Err("the rows are not a list".into()) };
    let bold = Format::new().set_bold();
    // the names of all the rows, in the order in which they come
    let mut seen = HashSet::new();
    let names: Vec<&String> = rows.iter().filter_map(Value::as_object).flat_map(|m| m.keys()).filter(|k| seen.insert(*k)).collect();
    let mut at = 0;
    if !names.is_empty() {
        for (c, n) in names.iter().enumerate() {
            put(sheet, 0, c, &Value::String((*n).clone()), Some(&bold))?;
        }
        sheet.set_freeze_panes(1, 0).map_err(|e| e.to_string())?;
        at = 1;
    }
    for row in rows {
        match row {
            Value::Object(m) => {
                for (c, n) in names.iter().enumerate() {
                    put(sheet, at, c, m.get(*n).unwrap_or(&Value::Null), None)?;
                }
            }
            Value::Array(l) => {
                for (c, v) in l.iter().enumerate() {
                    put(sheet, at, c, v, None)?;
                }
            }
            one => put(sheet, at, 0, one, None)?,
        }
        at += 1;
    }
    sheet.autofit();
    Ok(())
}

/// `data` is a map: each sheet and its rows.
fn make(data: &str) -> Done<Vec<u8>> {
    let data: Value = serde_json::from_str(data).map_err(|e| e.to_string())?;
    let Value::Object(sheets) = data else { return Err("the sheets are not a map".into()) };
    if sheets.is_empty() {
        return Err("a workbook has one sheet or more".into());
    }
    let mut book = Workbook::new();
    let mut seen = HashSet::new();
    for (name, rows) in &sheets {
        if !seen.insert(name.to_lowercase()) {
            return Err(format!("the sheet '{name}' is there twice (Excel does not see the case)"));
        }
        let sheet = book.add_worksheet();
        sheet.set_name(name).map_err(|_| format!("'{name}' is not a name for a sheet: from 1 to 31 characters, with none of [ ] : * ? / \\ and no ' at the ends"))?;
        fill(sheet, rows).map_err(|e| format!("'{name}': {e}"))?;
    }
    book.save_to_buffer().map_err(|e| e.to_string())
}

// ---- for the module ----

#[no_mangle]
pub unsafe extern "C" fn fogu_excel_sheets(path: Str) -> i64 {
    let path = text(path);
    give(FILES.call(Effect::Reads, move || {
        let mut out = vec![Token::List];
        out.extend(open(&path)?.sheet_names().into_iter().map(word));
        out.push(Token::End);
        Ok(out)
    }))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_excel_read(path: Str, sheet: Str, header: i64, every: i64) -> i64 {
    let (path, sheet) = (text(path), text(sheet));
    give(FILES.call(Effect::Reads, move || read(&path, &sheet, header != 0, every != 0)))
}
/// The bytes of the file: `fogu:fs` writes them.
#[no_mangle]
pub unsafe extern "C" fn fogu_excel_make(data: Str) -> i64 {
    let data = text(data);
    match FILES.call(Effect::Reads, move || make(&data)) {
        Ok(made) => {
            give(Ok(vec![Token::Null]));
            crate::runtime::bytes::new(&made)
        }
        Err(e) => {
            give(Err(e));
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn a_far_cell_is_not_a_rectangle() {
        let all = (0..1000).map(|i| (i * 1000, if i == 999 { 16383 } else { 0 }, Token::Int(1))).collect();
        let mut out = Vec::new();
        assert!(rows(all, false, "x", &mut out).is_ok());
        let all = (0..4000).map(|i| (i, if i == 0 { 16383 } else { 0 }, Token::Int(1))).collect();
        assert!(rows(all, false, "x", &mut out).unwrap_err().contains("too large"));
    }

    #[test]
    fn a_name_twice() {
        let names = titles(vec![word("a"), word("a"), Token::Null, word("a_2")]);
        assert_eq!(names, ["a", "a_2", "col3", "a_2_2"].map(|s| s.as_bytes().to_vec()));
    }

    #[test]
    fn what_is_made_is_a_workbook() {
        let made = make(r#"{"S":[{"b":1,"a":"=1+1"},{"a":null,"b":9007199254740993}]}"#).unwrap();
        let mut book = calamine::Xlsx::new(Cursor::new(made)).unwrap();
        let range = book.worksheet_range("S").unwrap();
        assert_eq!(range.get((0, 0)), Some(&Data::String("b".into())));
        assert_eq!(range.get((1, 1)), Some(&Data::String("=1+1".into())));
        assert_eq!(range.get((2, 0)), Some(&Data::String("9007199254740993".into())));
    }
}
