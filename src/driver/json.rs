//! JSON for `fogu.json` and `fogu.lock`: the order of the keys and the text of the numbers stay, so that a
//! file that is written again only changes where it has to.

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Json {
    #[default]
    Null,
    Bool(bool),
    /// As it was written.
    Number(String),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

/// Nothing that a person writes is deeper, and the stack is enough for it.
const DEEPEST: usize = 100;

impl Json {
    /// Errors start with the line and the column.
    pub fn parse(text: &str) -> Result<Json, String> {
        let mut reader = Reader { text, at: text.len() - text.trim_start_matches('\u{feff}').len() };
        let value = reader.value(0).and_then(|value| match reader.next() {
            None => Ok(value),
            Some(_) => Err("unexpected text after the end".to_string()),
        });
        value.map_err(|why| {
            let before = &text[..reader.at];
            let line = before.rsplit('\n').next().unwrap_or_default();
            format!("{}:{}: {why}", before.matches('\n').count() + 1, line.chars().count() + 1)
        })
    }

    /// The value of a key, if this is an object that has it.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(all) => all.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The value of a key, which is added at the end if it is not there. What is not an object becomes one.
    pub fn entry(&mut self, key: &str) -> &mut Json {
        if !matches!(self, Json::Object(_)) {
            *self = Json::Object(Vec::new());
        }
        let Json::Object(all) = self else { unreachable!() };
        let at = all.iter().position(|(k, _)| k == key).unwrap_or_else(|| {
            all.push((key.to_string(), Json::Null));
            all.len() - 1
        });
        &mut all[at].1
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Json::Text(text) => Some(text),
            _ => None,
        }
    }

    /// With two spaces for each level, and a line break at the end.
    pub fn pretty(&self) -> String {
        let mut out = String::new();
        self.write(0, &mut out);
        out.push('\n');
        out
    }

    fn write(&self, level: usize, out: &mut String) {
        fn all<T>(items: &[T], (open, close): (char, char), level: usize, out: &mut String, one: impl Fn(&T, &mut String)) {
            out.push(open);
            for (i, item) in items.iter().enumerate() {
                out.push_str(if i == 0 { "\n" } else { ",\n" });
                out.push_str(&"  ".repeat(level + 1));
                one(item, out);
            }
            if !items.is_empty() {
                out.push('\n');
                out.push_str(&"  ".repeat(level));
            }
            out.push(close);
        }
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Number(n) => out.push_str(n),
            Json::Text(text) => out.push_str(&quoted(text)),
            Json::List(items) => all(items, ('[', ']'), level, out, |item, out| item.write(level + 1, out)),
            Json::Object(items) => all(items, ('{', '}'), level, out, |(key, value), out| {
                out.push_str(&quoted(key));
                out.push_str(": ");
                value.write(level + 1, out);
            }),
        }
    }
}

impl From<&str> for Json {
    fn from(text: &str) -> Json {
        Json::Text(text.to_string())
    }
}

/// An object with these keys, in this order.
pub fn object<const N: usize>(all: [(&str, Json); N]) -> Json {
    Json::Object(all.into_iter().map(|(key, value)| (key.to_string(), value)).collect())
}

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

type Read<T> = Result<T, String>;

impl Reader<'_> {
    /// The next character that is not a space, which is not consumed.
    fn next(&mut self) -> Option<char> {
        let rest = &self.text[self.at..];
        let rest = rest.trim_start_matches([' ', '\t', '\n', '\r']);
        self.at = self.text.len() - rest.len();
        rest.chars().next()
    }

    fn take(&mut self, c: char) -> bool {
        let found = self.next() == Some(c);
        if found {
            self.at += c.len_utf8();
        }
        found
    }

    fn value(&mut self, level: usize) -> Read<Json> {
        if level > DEEPEST {
            return Err("too many levels".into());
        }
        match self.next() {
            None => Err("the text ends before the value".into()),
            Some('"') => self.string().map(Json::Text),
            Some('[') => {
                self.at += 1;
                let mut items = Vec::new();
                while !self.take(']') {
                    self.comma(items.is_empty(), ']')?;
                    items.push(self.value(level + 1)?);
                }
                Ok(Json::List(items))
            }
            Some('{') => {
                self.at += 1;
                let mut items: Vec<(String, Json)> = Vec::new();
                while !self.take('}') {
                    self.comma(items.is_empty(), '}')?;
                    if self.next() != Some('"') {
                        return Err("expected a key between double quotes".into());
                    }
                    let start = self.at;
                    let key = self.string()?;
                    if items.iter().any(|(k, _)| *k == key) {
                        self.at = start;
                        return Err(format!("'{key}' is repeated"));
                    }
                    if !self.take(':') {
                        return Err(format!("expected ':' after '{key}'"));
                    }
                    items.push((key, self.value(level + 1)?));
                }
                Ok(Json::Object(items))
            }
            Some(_) => self.word(),
        }
    }

    /// Between two items; the last one has none after it.
    fn comma(&mut self, first: bool, end: char) -> Read<()> {
        if first {
            return Ok(());
        }
        if !self.take(',') {
            return Err(format!("expected ',' or '{end}'"));
        }
        if self.next() == Some(end) { Err(format!("unexpected ',' before '{end}'")) } else { Ok(()) }
    }

    /// `true`, `false`, `null` or a number.
    fn word(&mut self) -> Read<Json> {
        let rest = &self.text[self.at..];
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && !"+-.".contains(c)).unwrap_or(rest.len());
        let word = &rest[..end];
        let value = match word {
            "null" => Json::Null,
            "true" => Json::Bool(true),
            "false" => Json::Bool(false),
            _ if is_number(word) => Json::Number(word.to_string()),
            _ => return Err("expected a value: \"text\", a number, true, false, null, [...] or {...}".into()),
        };
        self.at += end;
        Ok(value)
    }

    fn string(&mut self) -> Read<String> {
        let start = self.at;
        let mut out = String::new();
        let mut rest = self.text[start + 1..].chars();
        let result = loop {
            match rest.next() {
                None => break Err("the quotes are not closed".to_string()),
                Some('"') => break Ok(out),
                Some('\\') => match escape(&mut rest) {
                    Some(c) => out.push(c),
                    None => break Err("invalid escape after '\\'".to_string()),
                },
                Some(c) if c < ' ' => break Err("a line break or a tab inside quotes is written \\n or \\t".to_string()),
                Some(c) => out.push(c),
            }
        };
        if result.is_ok() {
            self.at = self.text.len() - rest.as_str().len();
        }
        result
    }
}

fn escape(rest: &mut std::str::Chars) -> Option<char> {
    let unit = |rest: &mut std::str::Chars| (0..4).try_fold(0, |n, _| Some(n * 16 + rest.next()?.to_digit(16)?));
    Some(match rest.next()? {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        'b' => '\u{8}',
        'f' => '\u{c}',
        c @ ('"' | '\\' | '/') => c,
        'u' => {
            let first = unit(rest)?;
            if !(0xD800..0xDC00).contains(&first) {
                return char::from_u32(first);
            }
            // a character in two parts
            if (rest.next()?, rest.next()?) != ('\\', 'u') {
                return None;
            }
            let second = unit(rest)?.checked_sub(0xDC00).filter(|n| *n < 0x400)?;
            return char::from_u32(0x10000 + ((first - 0xD800) << 10) + second);
        }
        _ => return None,
    })
}

/// `-12`, `1.5`, `2e-3`; not `01`, `.5` nor `1.`.
fn is_number(word: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let word = word.strip_prefix('-').unwrap_or(word);
    let (word, exponent) = word.split_once(['e', 'E']).map_or((word, None), |(w, e)| (w, Some(e)));
    let (whole, fraction) = word.split_once('.').map_or((word, None), |(w, f)| (w, Some(f)));
    digits(whole)
        && (whole == "0" || !whole.starts_with('0'))
        && fraction.is_none_or(digits)
        && exponent.is_none_or(|e| digits(e.strip_prefix(['+', '-']).unwrap_or(e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_read_is_written() {
        let text = "{\n  \"z\": 1.50,\n  \"a\": [\n    true,\n    null,\n    -2e+3\n  ],\n  \"empty\": {},\n  \"none\": [],\n  \"text\": \"a\\\"b\\\\ \\n\\u0001 é/😀\"\n}\n";
        assert_eq!(Json::parse(text).unwrap().pretty(), text);
        assert_eq!(Json::parse("\u{feff} \"\\u00e9\\ud83d\\ude00\\/\" ").unwrap(), "é😀/".into());
    }

    #[test]
    fn objects() {
        let mut j = Json::parse("{\"a\": 1}").unwrap();
        *j.entry("b").entry("c") = "x".into();
        assert_eq!(j.get("b").and_then(|b| b.get("c")).and_then(Json::text), Some("x"));
        *j.entry("a") = Json::Null;
        assert_eq!(j, object([("a", Json::Null), ("b", object([("c", "x".into())]))]));
    }

    #[test]
    fn mistakes_have_the_place() {
        for (text, message) in [
            ("", "1:1: the text ends"),
            ("{\n  \"a\": 1,\n}", "3:1: unexpected ','"),
            ("{\n  \"a\": x\n}", "2:8: expected a value"),
            ("{\"a\" 1}", "1:6: expected ':'"),
            ("{a: 1}", "1:2: expected a key"),
            ("{\"a\": 1 \"b\": 2}", "1:9: expected ','"),
            ("{\"a\": 1, \"a\": 2}", "1:10: 'a' is repeated"),
            ("[1", "1:3: expected ',' or ']'"),
            ("\"é\" 1", "1:5: unexpected text"),
            ("\"a\nb\"", "1:1: a line break"),
            ("\"a", "1:1: the quotes"),
            ("\"\\x\"", "1:1: invalid escape"),
            ("\"\\ud800\"", "1:1: invalid escape"),
            ("name = \"a\"", "1:1: expected a value"),
            ("01", "1:1: expected a value"),
            ("1.", "1:1: expected a value"),
            ("nan", "1:1: expected a value"),
        ] {
            let e = Json::parse(text).unwrap_err();
            assert!(e.starts_with(message), "{text:?}: {e}");
        }
        assert!(Json::parse(&"[".repeat(100_000)).unwrap_err().contains("too many levels"));
    }
}
