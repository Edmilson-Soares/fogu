//! `.env`: variables for the program, in the folder of the project or, without one, in the current one.
//! Those that the system already has stay. An executable does not read it: there the system gives them.

use super::project;
use std::path::Path;

/// One `NAME=value` per line, also with `export` before it. Between double quotes there are `\n`, `\t`, `\"` and
/// `\\`; between single ones, nothing changes. Without quotes, ` #` begins a comment. Errors start with the line.
fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut all = Vec::new();
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fail = |why: &str| Err(format!("{}: {why}", i + 1));
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, value)) = line.split_once('=') else { return fail("expected NAME=value") };
        let name = name.trim();
        if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
            return fail("invalid name of a variable");
        }
        let value = value.trim();
        let mut out = String::new();
        if let Some(quote) = value.chars().next().filter(|c| "\"'".contains(*c)) {
            let mut rest = value[1..].chars();
            loop {
                match rest.next() {
                    None => return fail("the quotes are not closed"),
                    Some(c) if c == quote => break,
                    Some('\\') if quote == '"' => match rest.next() {
                        Some('n') => out.push('\n'),
                        Some('r') => out.push('\r'),
                        Some('t') => out.push('\t'),
                        Some(c @ ('"' | '\\' | '$')) => out.push(c),
                        Some(c) => out.extend(['\\', c]),
                        None => return fail("the quotes are not closed"),
                    },
                    Some(c) => out.push(c),
                }
            }
            let after = rest.as_str().trim();
            if !after.is_empty() && !after.starts_with('#') {
                return fail("unexpected text after the value");
            }
        } else if !value.starts_with('#') {
            let end = value.find(" #").or(value.find("\t#")).unwrap_or(value.len());
            out = value[..end].trim_end().to_string();
        }
        if out.contains('\0') {
            return fail("a value cannot have a zero character");
        }
        all.push((name.to_string(), out));
    }
    Ok(all)
}

/// The names that a script received from `.env`, separated by commas: a `fogu` inside it reads them again, as the
/// file may have changed.
pub const FROM_FILE: &str = "FOGU_FROM_DOTENV";

/// What `.env` adds for a program in `folder`; with `FOGU_DOTENV=0`, nothing. The last one with a name counts.
pub fn load(folder: &Path) -> Result<Vec<(String, String)>, String> {
    let ours = std::env::var(FROM_FILE).unwrap_or_default();
    // the program does not see it
    std::env::remove_var(FROM_FILE);
    if std::env::var_os("FOGU_DOTENV").is_some_and(|v| v == "0") {
        return Ok(Vec::new());
    }
    let root = project::root_of(folder)?;
    let file = root.join(".env");
    if !file.is_file() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut all = parse(&text).map_err(|e| format!("{}:{e}", file.display()))?;
    all.retain(|(name, _)| std::env::var_os(name).is_none() || ours.split(',').any(|o| o == name));
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        let text = "\u{feff}# comment\nA=1\r\n\nexport B = two words  # comment\nC=\"a\\n\\\"b\\\" # no\" # yes\nD='x\\n $A'\nE=\nF=a=b#c\nG= # nothing\nH=\"\"\nI=olá\n";
        let all = parse(text).unwrap();
        let all: Vec<(&str, &str)> = all.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        assert_eq!(all, [
            ("A", "1"), ("B", "two words"), ("C", "a\n\"b\" # no"), ("D", "x\\n $A"), ("E", ""), ("F", "a=b#c"), ("G", ""), ("H", ""), ("I", "olá"),
        ]);
    }

    #[test]
    fn errors_have_the_line() {
        for (text, line) in [("A=1\nB", "2:"), ("=1", "1:"), ("1A=x", "1:"), ("A B=x", "1:"), ("A=\"x", "1:"), ("A='x' y", "1:")] {
            assert!(parse(text).unwrap_err().starts_with(line), "{text}");
        }
    }
}
