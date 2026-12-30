//! `fogu:xml`: XML 1.0. `quick-xml` gives the events of the text; here they become elements, each one a map with its
//! `name`, `attrs`, `children` and `text`. Nothing outside the text is ever read: a DTD is passed over, and an entity
//! that it declares is an error.

use super::tree::{give, place, Token, DEEPEST, LEVELS, ZERO};
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

enum Child {
    Element(Element),
    Text(String),
}

#[derive(Default)]
struct Element {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Child>,
    /// It has text that is more than the space between its elements.
    has_text: bool,
}

/// A character that XML 1.0 lets a text have.
fn is_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}
fn is_name_start(c: char) -> bool {
    matches!(c, ':' | '_' | 'A'..='Z' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}'
        | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}' | '\u{200D}' | '\u{2070}'..='\u{218F}'
        | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}'
        | '\u{10000}'..='\u{EFFFF}')
}
fn is_name(s: &str) -> bool {
    let more = |c: char| is_name_start(c) || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}' | '\u{2040}');
    s.starts_with(is_name_start) && s.chars().all(more)
}

fn checked(s: &str) -> Result<&str, String> {
    match s.chars().find(|c| !is_char(*c)) {
        None => Ok(s),
        Some('\0') => Err(ZERO.into()),
        Some(c) => Err(format!("the character U+{:04X} cannot be in XML", u32::from(c))),
    }
}
fn name(s: &str) -> Result<String, String> {
    if is_name(s) { Ok(s.to_string()) } else { Err(format!("'{s}' is not a name")) }
}

/// What is wrong, without the kind of error and the position, which is that inside a tag.
fn why(e: quick_xml::Error) -> String {
    use quick_xml::Error::*;
    let text = match e {
        Syntax(e) => e.to_string(),
        IllFormed(e) => e.to_string(),
        InvalidAttr(e) => e.to_string(),
        Escape(e) => e.to_string(),
        e => e.to_string(),
    };
    match text.strip_prefix("position ").and_then(|t| t.split_once(": ")) {
        Some((_, rest)) => rest.split(", previous declaration").next().unwrap_or(rest).to_string(),
        None => text,
    }
}

impl Element {
    fn new(start: &BytesStart) -> Result<Element, String> {
        let mut e = Element { name: name(start.name().as_ref())?, ..Element::default() };
        // a name that is there twice is an error of the iterator
        for a in start.attributes() {
            let a = a.map_err(|e| why(e.into()))?;
            if a.value.contains('<') {
                return Err("'<' cannot be in an attribute: write &lt;".into());
            }
            let value = a.normalized_value(XmlVersion::Explicit1_0).map_err(why)?;
            e.attrs.push((name(a.key.as_ref())?, checked(&value)?.to_string()));
        }
        Ok(e)
    }

    /// `solid`: it was written so that it is kept, even if it is only space.
    fn add(&mut self, text: &str, solid: bool) -> Result<(), String> {
        let text = checked(text)?;
        self.has_text |= solid || text.contains(|c| !matches!(c, ' ' | '\t' | '\n' | '\r'));
        match self.children.last_mut() {
            Some(Child::Text(before)) => before.push_str(text),
            _ if text.is_empty() => {}
            _ => self.children.push(Child::Text(text.to_string())),
        }
        Ok(())
    }

    /// The space that only puts each element in its line is not a value.
    fn end(mut self) -> Element {
        if !self.has_text && self.children.iter().any(|c| matches!(c, Child::Element(_))) {
            self.children.retain(|c| matches!(c, Child::Element(_)));
        }
        self
    }

    fn tell(self, out: &mut Vec<Token>) {
        let key = |k: &str| Token::Key(k.as_bytes().to_vec());
        out.extend([Token::Map, key("name"), Token::Text(self.name.into()), key("attrs"), Token::Map]);
        for (k, v) in self.attrs {
            out.extend([Token::Key(k.into()), Token::Text(v.into())]);
        }
        out.extend([Token::End, key("children"), Token::List]);
        let mut text = String::new();
        for c in self.children {
            match c {
                Child::Element(e) => e.tell(out),
                Child::Text(t) => {
                    text.push_str(&t);
                    out.push(Token::Text(t.into()));
                }
            }
        }
        out.extend([Token::End, key("text"), Token::Text(text.into()), Token::End]);
    }
}

/// Puts the element where it goes: in the one that is open, or as the root.
fn close(e: Element, open: &mut [Element], root: &mut Option<Element>) -> Result<(), String> {
    let e = e.end();
    match open.last_mut() {
        Some(parent) => parent.children.push(Child::Element(e)),
        None if root.is_some() => return Err("there is more than one element at the top".into()),
        None => *root = Some(e),
    }
    Ok(())
}

pub fn read(source: &[u8]) -> Result<Vec<Token>, String> {
    let said = |at: usize, why: String| format!("invalid XML at {}: {why}", place(source, at));
    let text = std::str::from_utf8(source).map_err(|e| said(e.valid_up_to(), "the text is not UTF-8".into()))?;
    let mut reader = Reader::from_str(text);
    reader.config_mut().check_comments = true;
    let (mut open, mut root) = (Vec::<Element>::new(), None);
    loop {
        let at = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|e| said(reader.error_position() as usize, why(e)))?;
        let take = || -> Result<bool, String> {
            match event {
                Event::Start(s) => {
                    if open.len() == DEEPEST {
                        return Err(LEVELS.into());
                    }
                    open.push(Element::new(&s)?);
                }
                Event::Empty(s) => {
                    if open.len() == DEEPEST {
                        return Err(LEVELS.into());
                    }
                    close(Element::new(&s)?, &mut open, &mut root)?;
                }
                // the reader has checked that it is the end of the last one
                Event::End(_) => {
                    let e = open.pop().ok_or("an element ends that did not begin")?;
                    close(e, &mut open, &mut root)?;
                }
                Event::Text(t) => {
                    let t = t.xml10_content();
                    match open.last_mut() {
                        Some(e) => {
                            if t.contains("]]>") {
                                return Err("']]>' cannot be in a text".into());
                            }
                            e.add(&t, false)?;
                        }
                        None if t.trim_start_matches('\u{FEFF}').trim().is_empty() => {}
                        None => return Err("there is text outside the root element".into()),
                    }
                }
                Event::CData(t) => {
                    let e = open.last_mut().ok_or("there is text outside the root element")?;
                    e.add(&t.xml10_content(), true)?;
                }
                Event::GeneralRef(r) => {
                    let e = open.last_mut().ok_or("there is text outside the root element")?;
                    match r.resolve_char_ref().map_err(why)? {
                        Some(c) => e.add(c.encode_utf8(&mut [0; 4]), true)?,
                        None => {
                            let name = r.xml10_content();
                            let known = resolve_xml_entity(&name).ok_or_else(|| format!("the entity '&{name};' is not known"))?;
                            e.add(known, true)?;
                        }
                    }
                }
                Event::DocType(_) if root.is_some() || !open.is_empty() => return Err("the DOCTYPE comes before the root element".into()),
                Event::Decl(_) if at > 3 => return Err("'<?xml' only comes at the start".into()),
                Event::Comment(_) | Event::PI(_) | Event::Decl(_) | Event::DocType(_) => {}
                Event::Eof => {
                    if let Some(e) = open.last() {
                        return Err(format!("the element '{}' does not end", e.name));
                    }
                    return Ok(true);
                }
            }
            Ok(false)
        };
        if take().map_err(|why| said(at, why))? {
            break;
        }
    }
    let root = root.ok_or_else(|| said(source.len(), "there is no element".into()))?;
    let mut out = Vec::new();
    root.tell(&mut out);
    Ok(out)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_xml_read(text: Str) -> i64 {
    give(read(bytes(text)))
}

// ---- the text that is written ----

per_thread! { static OUT: Buffer = Buffer::new(); }

#[no_mangle]
pub unsafe extern "C" fn fogu_xml_out_start() {
    OUT.get().0.clear();
}
#[no_mangle]
pub unsafe extern "C" fn fogu_xml_out() -> Str {
    OUT.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_xml_out_raw(text: Str) {
    OUT.get().add(bytes(text));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_xml_out_line(depth: i64) {
    OUT.get().add("\n");
    OUT.get().add("  ".repeat(depth.max(0) as usize));
}
/// 0 if it is not a name.
#[no_mangle]
pub unsafe extern "C" fn fogu_xml_out_name(text: Str) -> i64 {
    OUT.get().add(bytes(text));
    std::str::from_utf8(bytes(text)).is_ok_and(is_name).into()
}
/// 0 if it has a character that XML cannot have. What a reader would change (an end of line, the space of an
/// attribute) is written as a number.
#[no_mangle]
pub unsafe extern "C" fn fogu_xml_out_text(text: Str, attribute: i64) -> i64 {
    let Ok(s) = std::str::from_utf8(bytes(text)) else { return 0 };
    let out = OUT.get();
    for c in s.chars() {
        match c {
            '&' => out.add("&amp;"),
            '<' => out.add("&lt;"),
            '>' => out.add("&gt;"),
            '\r' => out.add("&#13;"),
            '"' if attribute != 0 => out.add("&quot;"),
            '\n' if attribute != 0 => out.add("&#10;"),
            '\t' if attribute != 0 => out.add("&#9;"),
            c if !is_char(c) => return 0,
            c => out.add(c.encode_utf8(&mut [0; 4])),
        }
    }
    1
}
