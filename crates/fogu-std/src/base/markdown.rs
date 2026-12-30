//! `fogu:markdown`: CommonMark with the extensions of GitHub (tables, struck text, lists of tasks, footnotes, alerts).
//! `pulldown-cmark` gives the events of the text; here they become HTML, plain text, a tree of nodes, headings with
//! their anchors, and a table of contents. The block of data on top (`---` YAML or `+++` TOML) is not part of the text.

use super::tree::{give, Token, DEEPEST};
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::collections::{HashMap, HashSet};

fn options(gfm: bool, smart: bool) -> Options {
    let mut o = Options::empty();
    if gfm {
        o |= Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_GFM;
    }
    if smart {
        o |= Options::ENABLE_SMART_PUNCTUATION;
    }
    o
}

// =====================================================================
// Front matter
// =====================================================================

struct FrontMatter<'a> {
    toml: bool,
    meta: &'a str,
    body: &'a str,
}

/// A `---` (YAML, closed by `---` or `...`) or `+++` (TOML) block that starts
/// on the first line.
fn split_frontmatter(text: &str) -> Option<FrontMatter<'_>> {
    let t = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let first_end = t.find('\n')?;
    let fence = t[..first_end].trim_end();
    if fence != "---" && fence != "+++" {
        return None;
    }
    let mut pos = first_end + 1;
    while pos <= t.len() {
        let end = t[pos..].find('\n').map_or(t.len(), |i| pos + i);
        let line = t[pos..end].trim_end();
        if line == fence || (fence == "---" && line == "...") {
            let body = if end < t.len() { &t[end + 1..] } else { "" };
            return Some(FrontMatter { toml: fence == "+++", meta: &t[first_end + 1..pos], body });
        }
        if end == t.len() {
            break;
        }
        pos = end + 1;
    }
    None
}

/// The text without its front matter.
fn body_of(text: &str) -> &str {
    split_frontmatter(text).map_or(text, |f| f.body)
}

// =====================================================================
// Slugs
// =====================================================================

/// GitHub-style anchor: lowercase, spaces → `-`, punctuation dropped.
fn slug(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                Some(c)
            } else if c.is_whitespace() {
                Some('-')
            } else {
                None
            }
        })
        .collect()
}

/// Unique slugs within one document: `intro`, `intro-1`, `intro-2`…
#[derive(Default)]
struct Slugger {
    used: HashSet<String>,
    /// The last number given to each one: a text with the same heading many times is not searched from 1 each time.
    last: HashMap<String, usize>,
}

impl Slugger {
    fn make(&mut self, text: &str) -> String {
        let mut base = slug(text);
        if base.is_empty() {
            base = "section".into();
        }
        let mut candidate = base.clone();
        let mut n = self.last.get(&base).copied().unwrap_or(0);
        if n > 0 {
            candidate = format!("{base}-{n}");
        }
        while self.used.contains(&candidate) {
            n += 1;
            candidate = format!("{}-{}", base, n);
        }
        self.last.insert(base, n);
        self.used.insert(candidate.clone());
        candidate
    }
}

// =====================================================================
// HTML
// =====================================================================

#[derive(Clone, Copy)]
struct HtmlOpts {
    gfm: bool,
    sanitize: bool,
    heading_ids: bool,
    smart: bool,
}

/// URLs a sanitized document may not link to (scripts, local files, non-image data).
fn unsafe_url(url: &str) -> bool {
    let u: String = url.chars().filter(|c| !c.is_ascii_whitespace() && !c.is_ascii_control()).collect::<String>().to_lowercase();
    if let Some(data) = u.strip_prefix("data:") {
        return !["image/png", "image/gif", "image/jpeg", "image/webp"].iter().any(|t| data.starts_with(t));
    }
    u.starts_with("javascript:") || u.starts_with("vbscript:") || u.starts_with("file:")
}

/// Markdown → HTML. `sanitize` escapes raw HTML and neutralizes unsafe link
/// targets; `heading_ids` gives every heading an `id` (its unique slug).
/// For a template.
pub fn plain_html(md: &str) -> String {
    to_html(md, HtmlOpts { gfm: true, sanitize: false, heading_ids: false, smart: false })
}

fn to_html(md: &str, o: HtmlOpts) -> String {
    let events: Vec<Event> = Parser::new_ext(md, options(o.gfm, o.smart)).collect();
    let mut slugs = Slugger::default();
    let mut out = Vec::with_capacity(events.len());
    for (i, ev) in events.iter().enumerate() {
        let ev = match ev {
            Event::Start(Tag::Heading { level, id: None, classes, attrs }) if o.heading_ids => {
                let id = slugs.make(&heading_text(&events[i + 1..]));
                Event::Start(Tag::Heading { level: *level, id: Some(id.into()), classes: classes.clone(), attrs: attrs.clone() })
            }
            Event::Html(s) | Event::InlineHtml(s) if o.sanitize => Event::Text(s.clone()),
            Event::Start(Tag::Link { link_type, dest_url, title, id }) if o.sanitize && unsafe_url(dest_url) => {
                Event::Start(Tag::Link { link_type: *link_type, dest_url: "#".into(), title: title.clone(), id: id.clone() })
            }
            Event::Start(Tag::Image { link_type, dest_url, title, id }) if o.sanitize && unsafe_url(dest_url) => {
                Event::Start(Tag::Image { link_type: *link_type, dest_url: "#".into(), title: title.clone(), id: id.clone() })
            }
            other => other.clone(),
        };
        out.push(ev);
    }
    let mut html = String::with_capacity(md.len() * 3 / 2);
    pulldown_cmark::html::push_html(&mut html, out.into_iter());
    html
}

/// The plain text of a heading, from the events after its start (same rules as `plain`).
fn heading_text(events: &[Event]) -> String {
    let mut s = String::new();
    for ev in events {
        match ev {
            Event::End(TagEnd::Heading(_)) => break,
            Event::Text(t) | Event::Code(t) => s.push_str(t),
            Event::SoftBreak | Event::HardBreak => s.push('\n'),
            _ => {}
        }
    }
    s
}

// =====================================================================
// The tree of nodes (parse, toText, headings)
// =====================================================================

#[derive(Default)]
struct Node {
    ty: &'static str,
    /// text / code / html / codeBlock content, image alt, footnote label
    text: String,
    level: u8,
    id: String,
    lang: String,
    url: String,
    title: String,
    kind: &'static str,
    ordered: bool,
    start: u64,
    checked: Option<bool>,
    header: bool,
    align: Vec<&'static str>,
    children: Vec<Node>,
}

fn node(ty: &'static str) -> Node {
    Node { ty, ..Default::default() }
}

fn open(tag: Tag) -> Node {
    match tag {
        Tag::Paragraph => node("paragraph"),
        Tag::Heading { level, .. } => Node { level: level as u8, ..node("heading") },
        Tag::BlockQuote(kind) => Node {
            kind: match kind {
                None => "",
                Some(BlockQuoteKind::Note) => "note",
                Some(BlockQuoteKind::Tip) => "tip",
                Some(BlockQuoteKind::Important) => "important",
                Some(BlockQuoteKind::Warning) => "warning",
                Some(BlockQuoteKind::Caution) => "caution",
            },
            ..node("blockquote")
        },
        Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
            Node { lang: info.split_whitespace().next().unwrap_or("").to_string(), ..node("codeBlock") }
        }
        Tag::CodeBlock(CodeBlockKind::Indented) => node("codeBlock"),
        Tag::HtmlBlock => node("html"),
        Tag::List(start) => Node { ordered: start.is_some(), start: start.unwrap_or(1), ..node("list") },
        Tag::Item => node("item"),
        Tag::FootnoteDefinition(label) => Node { text: label.to_string(), ..node("footnote") },
        Tag::DefinitionList => node("definitionList"),
        Tag::DefinitionListTitle => node("term"),
        Tag::DefinitionListDefinition => node("definition"),
        Tag::Table(align) => Node {
            align: align
                .iter()
                .map(|a| match a {
                    Alignment::None => "none",
                    Alignment::Left => "left",
                    Alignment::Center => "center",
                    Alignment::Right => "right",
                })
                .collect(),
            ..node("table")
        },
        Tag::TableHead => Node { header: true, ..node("row") },
        Tag::TableRow => node("row"),
        Tag::TableCell => node("cell"),
        Tag::Emphasis => node("emphasis"),
        Tag::Strong => node("strong"),
        Tag::Strikethrough => node("strikethrough"),
        Tag::Superscript => node("superscript"),
        Tag::Subscript => node("subscript"),
        Tag::Link { dest_url, title, .. } => Node { url: dest_url.to_string(), title: title.to_string(), ..node("link") },
        Tag::Image { dest_url, title, .. } => Node { url: dest_url.to_string(), title: title.to_string(), ..node("image") },
        Tag::MetadataBlock(_) => node("metadata"),
    }
}

/// Appends text to `parent`: into its content (code and HTML blocks) or as a
/// text node merged with the previous one.
fn push_text(parent: &mut Node, s: &str) {
    if matches!(parent.ty, "codeBlock" | "html") {
        parent.text.push_str(s);
        return;
    }
    if let Some(last) = parent.children.last_mut().filter(|n| n.ty == "text") {
        last.text.push_str(s);
        return;
    }
    parent.children.push(Node { text: s.to_string(), ..node("text") });
}

/// The block nodes of a document (front matter already removed).
fn tree(md: &str) -> Vec<Node> {
    let mut stack = vec![node("root")];
    let mut slugs = Slugger::default();
    let mut deeper = 0usize;
    for ev in Parser::new_ext(md, options(true, false)) {
        match ev {
            // what is deeper than any person writes stays, in the last level: nothing here ends by the stack
            Event::Start(_) if stack.len() > DEEPEST / 2 => deeper += 1,
            Event::End(_) if deeper > 0 => deeper -= 1,
            Event::Start(tag) => stack.push(open(tag)),
            Event::End(_) => {
                let mut n = stack.pop().expect("markdown: unbalanced events");
                match n.ty {
                    "heading" => n.id = slugs.make(&plain(&n.children)),
                    "image" => {
                        n.text = plain(&n.children);
                        n.children.clear();
                    }
                    "codeBlock" | "html" => {
                        if n.text.ends_with('\n') {
                            n.text.pop();
                        }
                    }
                    _ => {}
                }
                if n.ty != "metadata" {
                    stack.last_mut().expect("markdown: no parent").children.push(n);
                }
            }
            Event::Text(s) => push_text(stack.last_mut().unwrap(), &s),
            Event::Html(s) => push_text(stack.last_mut().unwrap(), &s),
            Event::InlineHtml(s) => stack.last_mut().unwrap().children.push(Node { text: s.to_string(), ..node("html") }),
            Event::Code(s) | Event::InlineMath(s) | Event::DisplayMath(s) => {
                stack.last_mut().unwrap().children.push(Node { text: s.to_string(), ..node("code") })
            }
            Event::FootnoteReference(label) => {
                stack.last_mut().unwrap().children.push(Node { text: label.to_string(), ..node("footnoteRef") })
            }
            Event::SoftBreak => push_text(stack.last_mut().unwrap(), "\n"),
            Event::HardBreak => stack.last_mut().unwrap().children.push(node("break")),
            Event::Rule => stack.last_mut().unwrap().children.push(node("rule")),
            Event::TaskListMarker(done) => {
                if let Some(item) = stack.iter_mut().rev().find(|n| n.ty == "item") {
                    item.checked = Some(done);
                }
            }
        }
    }
    stack.truncate(1);
    stack.pop().map(|r| r.children).unwrap_or_default()
}

/// The text of inline nodes (text, code, image alt, line breaks).
fn plain(nodes: &[Node]) -> String {
    let mut s = String::new();
    for n in nodes {
        match n.ty {
            "text" | "code" | "image" => s.push_str(&n.text),
            "break" => s.push('\n'),
            "html" | "footnoteRef" => {}
            _ => s.push_str(&plain(&n.children)),
        }
    }
    s
}

fn tell(n: &Node, out: &mut Vec<Token>) {
    let text = |t: &str| Token::Text(t.as_bytes().to_vec());
    let key = |k: &str| Token::Key(k.as_bytes().to_vec());
    out.extend([Token::Map, key("type"), text(n.ty)]);
    let mut children = true;
    match n.ty {
        "text" | "code" | "html" => {
            out.extend([key("text"), text(&n.text)]);
            children = false;
        }
        "codeBlock" => {
            out.extend([key("lang"), text(&n.lang), key("text"), text(&n.text)]);
            children = false;
        }
        "heading" => out.extend([key("level"), Token::Int(n.level.into()), key("id"), text(&n.id)]),
        "blockquote" if !n.kind.is_empty() => out.extend([key("kind"), text(n.kind)]),
        "list" => out.extend([key("ordered"), Token::Bool(n.ordered), key("start"), Token::Int(n.start as i64)]),
        "item" => {
            if let Some(c) = n.checked {
                out.extend([key("checked"), Token::Bool(c)]);
            }
        }
        "link" => out.extend([key("url"), text(&n.url), key("title"), text(&n.title)]),
        "image" => {
            out.extend([key("url"), text(&n.url), key("title"), text(&n.title), key("alt"), text(&n.text)]);
            children = false;
        }
        "footnote" => out.extend([key("label"), text(&n.text)]),
        "footnoteRef" => {
            out.extend([key("label"), text(&n.text)]);
            children = false;
        }
        "table" => {
            out.extend([key("align"), Token::List]);
            out.extend(n.align.iter().map(|a| text(a)));
            out.push(Token::End);
        }
        "row" => out.extend([key("header"), Token::Bool(n.header)]),
        "rule" | "break" => children = false,
        _ => {}
    }
    if children {
        out.extend([key("children"), Token::List]);
        n.children.iter().for_each(|c| tell(c, out));
        out.push(Token::End);
    }
    out.push(Token::End);
}

// ---------- toText ----------

fn is_block(ty: &str) -> bool {
    matches!(
        ty,
        "paragraph" | "heading" | "codeBlock" | "blockquote" | "list" | "table" | "rule" | "footnote" | "definitionList"
    )
}

/// Inline nodes as text: links keep their text, images their alt text.
fn inline_text(nodes: &[Node]) -> String {
    let mut s = String::new();
    for n in nodes {
        match n.ty {
            "text" | "code" | "image" => s.push_str(&n.text),
            "break" => s.push('\n'),
            "html" => {}
            "footnoteRef" => {
                s.push('[');
                s.push_str(&n.text);
                s.push(']');
            }
            _ => s.push_str(&inline_text(&n.children)),
        }
    }
    s
}

/// Block nodes as text, separated by blank lines.
fn blocks_text(nodes: &[Node]) -> String {
    let parts: Vec<String> = nodes.iter().map(block_text).filter(|p| !p.trim().is_empty()).collect();
    parts.join("\n\n")
}

/// The parts of a list item or definition: runs of inline nodes and blocks, one per line.
fn mixed_text(nodes: &[Node]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut run: Vec<&Node> = Vec::new();
    let flush = |run: &mut Vec<&Node>, parts: &mut Vec<String>| {
        if !run.is_empty() {
            let owned: String = run.iter().map(|n| inline_text(std::slice::from_ref(*n))).collect();
            if !owned.trim().is_empty() {
                parts.push(owned.trim().to_string());
            }
            run.clear();
        }
    };
    for n in nodes {
        if is_block(n.ty) {
            flush(&mut run, &mut parts);
            let t = block_text(n);
            if !t.trim().is_empty() {
                parts.push(t);
            }
        } else {
            run.push(n);
        }
    }
    flush(&mut run, &mut parts);
    parts.join("\n")
}

fn block_text(n: &Node) -> String {
    match n.ty {
        "paragraph" | "heading" | "cell" | "term" => inline_text(&n.children).trim().to_string(),
        "codeBlock" => n.text.clone(),
        "html" | "rule" => String::new(),
        "blockquote" | "definition" => blocks_text(&n.children),
        "definitionList" => n.children.iter().map(block_text).collect::<Vec<_>>().join("\n"),
        "list" => {
            let mut lines = Vec::new();
            for (i, item) in n.children.iter().enumerate() {
                let marker = if n.ordered { format!("{}. ", n.start + i as u64) } else { "- ".to_string() };
                let check = match item.checked {
                    Some(true) => "[x] ",
                    Some(false) => "[ ] ",
                    None => "",
                };
                let pad = " ".repeat(marker.chars().count());
                let body = mixed_text(&item.children);
                let mut first = true;
                for line in body.split('\n') {
                    if first {
                        lines.push(format!("{}{}{}", marker, check, line));
                        first = false;
                    } else if line.is_empty() {
                        lines.push(String::new());
                    } else {
                        lines.push(format!("{}{}", pad, line));
                    }
                }
                if first {
                    lines.push(format!("{}{}", marker, check).trim_end().to_string());
                }
            }
            lines.join("\n")
        }
        "table" => n
            .children
            .iter()
            .map(|row| row.children.iter().map(block_text).collect::<Vec<_>>().join(" | "))
            .collect::<Vec<_>>()
            .join("\n"),
        "footnote" => format!("[{}]: {}", n.text, mixed_text(&n.children)),
        _ => mixed_text(std::slice::from_ref(n)),
    }
}

// ---------- headings ----------

struct Heading {
    level: u8,
    text: String,
    id: String,
}

fn headings(md: &str) -> Vec<Heading> {
    fn walk(nodes: &[Node], out: &mut Vec<Heading>) {
        for n in nodes {
            if n.ty == "heading" {
                let text = plain(&n.children).replace('\n', " ").trim().to_string();
                out.push(Heading { level: n.level, text, id: n.id.clone() });
            } else {
                walk(&n.children, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&tree(md), &mut out);
    out
}

/// A nested list of links to the headings.
fn toc(md: &str, from: i64, to: i64) -> String {
    let all: Vec<Heading> = headings(md).into_iter().filter(|h| (from..=to).contains(&i64::from(h.level))).collect();
    let base = all.iter().map(|h| h.level).min().unwrap_or(1);
    let line = |h: &Heading| {
        let label = h.text.replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]");
        format!("{}- [{}](#{})", "  ".repeat((h.level - base).into()), label, h.id)
    };
    all.iter().map(line).collect::<Vec<_>>().join("\n")
}

per_thread! { static OUT: Buffer = Buffer::new(); }

unsafe fn result(text: impl AsRef<[u8]>) -> Str {
    OUT.get().set(text);
    OUT.get().pointer()
}

/// `flags`: 1, the extensions of GitHub; 2, safe; 4, the headings with their anchors; 8, curved quotes.
#[no_mangle]
pub unsafe extern "C" fn fogu_markdown_html(text: Str, flags: i64) -> Str {
    let text = String::from_utf8_lossy(bytes(text));
    let o = HtmlOpts { gfm: flags & 1 != 0, sanitize: flags & 2 != 0, heading_ids: flags & 4 != 0, smart: flags & 8 != 0 };
    result(to_html(body_of(&text), o))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_markdown_text(text: Str) -> Str {
    result(blocks_text(&tree(body_of(&String::from_utf8_lossy(bytes(text))))).trim())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_markdown_toc(text: Str, from: i64, to: i64) -> Str {
    result(toc(body_of(&String::from_utf8_lossy(bytes(text))), from, to))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_markdown_slug(text: Str) -> Str {
    result(slug(&String::from_utf8_lossy(bytes(text))))
}
/// 0, the block on top; 1, the text without it.
#[no_mangle]
pub unsafe extern "C" fn fogu_markdown_part(text: Str, which: i64) -> Str {
    let text = String::from_utf8_lossy(bytes(text));
    result(if which == 0 { split_frontmatter(&text).map_or("", |f| f.meta) } else { body_of(&text) })
}
/// 0 without a block on top, 1 for YAML and 2 for TOML.
#[no_mangle]
pub unsafe extern "C" fn fogu_markdown_front(text: Str) -> i64 {
    split_frontmatter(&String::from_utf8_lossy(bytes(text))).map_or(0, |f| if f.toml { 2 } else { 1 })
}
/// The nodes, for `fogu:json/tree`.
#[no_mangle]
pub unsafe extern "C" fn fogu_markdown_nodes(text: Str) -> i64 {
    let mut out = vec![Token::List];
    tree(body_of(&String::from_utf8_lossy(bytes(text)))).iter().for_each(|n| tell(n, &mut out));
    out.push(Token::End);
    give(Ok(out))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_markdown_headings(text: Str) -> i64 {
    let mut out = vec![Token::List];
    for h in headings(body_of(&String::from_utf8_lossy(bytes(text)))) {
        let key = |k: &str| Token::Key(k.as_bytes().to_vec());
        out.extend([Token::Map, key("level"), Token::Int(h.level.into()), key("text"), Token::Text(h.text.into()), key("id"), Token::Text(h.id.into()), Token::End]);
    }
    out.push(Token::End);
    give(Ok(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_frontmatter() {
        assert_eq!(slug(" Hello, World! "), "hello-world");
        let mut s = Slugger::default();
        assert_eq!((s.make("A"), s.make("A"), s.make("!!")), ("a".into(), "a-1".into(), "section".into()));
        let fm = split_frontmatter("---\na: 1\n...\nbody\n").unwrap();
        assert_eq!((fm.toml, fm.meta, fm.body), (false, "a: 1\n", "body\n"));
        assert!(split_frontmatter("text\n---\n").is_none());
        assert_eq!(split_frontmatter("+++\nx = 1\n+++").unwrap().body, "");
    }

    #[test]
    fn html_ids_and_sanitize() {
        let o = HtmlOpts { gfm: true, sanitize: true, heading_ids: true, smart: false };
        assert_eq!(
            to_html("# Hi\n\n<b>x</b> [a](javascript:alert(1))\n", o),
            "<h1 id=\"hi\">Hi</h1>\n<p>&lt;b&gt;x&lt;/b&gt; <a href=\"#\">a</a></p>\n"
        );
    }
}
