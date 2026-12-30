//! `fogu:html`: a page as a tree, with CSS selectors (`scraper`), text that is safe to show (`ammonia`), conversions to
//! plain text and Markdown, and Jinja templates (`minijinja`).
//!
//! The text of the page is the key: the last pages read are kept, and nothing has to be closed by the program. An
//! element is a number, its place among the elements of the page, which is the same each time that the page is read.

use super::markdown;
use super::tree::{give, Token};
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};
use ego_tree::{NodeId, NodeRef};
use minijinja::{value::ValueKind, AutoEscape, Environment};
use scraper::{ElementRef, Html, Node, Selector};
use std::borrow::Cow;
use std::collections::HashMap;

/// Pages that each core keeps.
const KEPT: usize = 8;
/// Elements inside elements, for the conversions: what is below comes as plain words.
const DEEPEST: usize = 200;

struct Page {
    source: String,
    fragment: bool,
    html: Html,
    elements: Vec<NodeId>,
    numbers: HashMap<NodeId, usize>,
}

struct State {
    /// The last one used comes last.
    pages: Vec<Page>,
    found: Vec<usize>,
    out: Buffer,
    problem: Buffer,
}
per_thread! { static STATE: State = State { pages: Vec::new(), found: Vec::new(), out: Buffer::new(), problem: Buffer::new() }; }

unsafe fn text<'a>(s: Str) -> Cow<'a, str> {
    String::from_utf8_lossy(bytes(s))
}

unsafe fn result(text: impl AsRef<[u8]>) -> Str {
    let out = &mut STATE.get().out;
    out.set(text);
    out.pointer()
}

/// 1, and the text in `fogu_html_out`; or 0, and why in `fogu_html_problem`.
unsafe fn outcome(r: Result<String, String>) -> i64 {
    match r {
        Ok(text) => {
            result(text);
            1
        }
        Err(why) => {
            STATE.get().problem.set(why);
            0
        }
    }
}

/// WebAssembly has one stack, and what is too deep for it ends the program.
#[cfg(target_family = "wasm")]
fn roomy<T>(f: impl FnOnce() -> T) -> T {
    f()
}

/// Runs on a large stack: what comes from outside may be deep, and the stack of a task is small.
#[cfg(not(target_family = "wasm"))]
fn roomy<T>(f: impl FnOnce() -> T) -> T {
    struct Carry<T>(T);
    // Safety: this thread waits for the other one, so only one of them uses what is carried.
    unsafe impl<T> Send for Carry<T> {}
    impl<T> Carry<T> {
        fn take(self) -> T {
            self.0
        }
    }
    let f = Carry(f);
    std::thread::scope(|s| {
        let run = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(s, move || Carry(f.take()()));
        match run.map(|t| t.join()) {
            Ok(Ok(v)) => v.take(),
            _ => crate::runtime::output::die("fogu:html: no thread for the work"),
        }
    })
}

/// The page of a text, read now or kept from before.
unsafe fn page<'a>(source: Str, fragment: i64) -> &'a Page {
    let source = text(source);
    let pages = &mut STATE.get().pages;
    let page = match pages.iter().position(|p| p.source == source && p.fragment == (fragment != 0)) {
        Some(i) => pages.remove(i),
        None => {
            let html = if fragment != 0 { Html::parse_fragment(&source) } else { Html::parse_document(&source) };
            let elements: Vec<NodeId> = html.tree.root().descendants().filter(|n| n.value().is_element()).map(|n| n.id()).collect();
            let numbers = elements.iter().enumerate().map(|(i, id)| (*id, i)).collect();
            if pages.len() == KEPT {
                pages.remove(0);
            }
            Page { source: source.into_owned(), fragment: fragment != 0, html, elements, numbers }
        }
    };
    pages.push(page);
    &pages[pages.len() - 1]
}

impl Page {
    fn element(&self, number: i64) -> Option<ElementRef<'_>> {
        let id = usize::try_from(number).ok().and_then(|n| self.elements.get(n))?;
        self.html.tree.get(*id).and_then(ElementRef::wrap)
    }

    fn number(&self, e: Option<ElementRef>) -> i64 {
        e.and_then(|e| self.numbers.get(&e.id())).map_or(-1, |n| *n as i64)
    }
}

fn selector(css: &str) -> Result<Selector, String> {
    Selector::parse(css).map_err(|e| format!("invalid CSS selector '{css}': {e}"))
}

/// How many elements match, or -1 for a selector that is wrong. `how`: 0, all those inside; 1, the first one;
/// 2, the element itself or the nearest one around it.
#[no_mangle]
pub unsafe extern "C" fn fogu_html_select(source: Str, fragment: i64, inside: i64, css: Str, how: i64) -> i64 {
    let state = STATE.get();
    state.found.clear();
    let css = match selector(&text(css)) {
        Ok(css) => css,
        Err(why) => {
            state.problem.set(why);
            return -1;
        }
    };
    let page = page(source, fragment);
    let number = |e: ElementRef| page.numbers[&e.id()];
    let found: Vec<usize> = if how == 2 {
        let mut e = page.element(inside);
        while e.is_some_and(|x| !css.matches(&x)) {
            e = e.and_then(|x| x.parent()).and_then(ElementRef::wrap);
        }
        e.into_iter().map(number).collect()
    } else {
        let most = if how == 1 { 1 } else { usize::MAX };
        match page.element(inside) {
            Some(e) => e.select(&css).take(most).map(number).collect(),
            None => page.html.select(&css).take(most).map(number).collect(),
        }
    };
    state.found = found;
    state.found.len() as i64
}

/// The elements directly inside: how many.
#[no_mangle]
pub unsafe extern "C" fn fogu_html_children(source: Str, fragment: i64, of: i64) -> i64 {
    let page = page(source, fragment);
    let found = page.element(of).map_or(Vec::new(), |e| e.children().filter_map(ElementRef::wrap).map(|c| page.numbers[&c.id()]).collect());
    let state = STATE.get();
    state.found = found;
    state.found.len() as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_html_found(index: i64) -> i64 {
    STATE.get().found.get(index as usize).map_or(-1, |n| *n as i64)
}

/// The number of the element around it, or -1.
#[no_mangle]
pub unsafe extern "C" fn fogu_html_parent(source: Str, fragment: i64, of: i64) -> i64 {
    let page = page(source, fragment);
    page.number(page.element(of).and_then(|e| e.parent()).and_then(ElementRef::wrap))
}

/// For `fogu:json/tree`: the tag and then the names and the values of the attributes, in alphabetical order.
#[no_mangle]
pub unsafe extern "C" fn fogu_html_element(source: Str, fragment: i64, number: i64) -> i64 {
    let word = |s: &str| Token::Text(s.as_bytes().to_vec());
    let mut out = vec![Token::List];
    if let Some(e) = page(source, fragment).element(number) {
        out.push(word(e.value().name()));
        let mut attributes: Vec<_> = e.value().attrs().collect();
        attributes.sort_unstable();
        out.extend(attributes.into_iter().flat_map(|(k, v)| [word(k), word(v)]));
    }
    out.push(Token::End);
    give(Ok(out))
}

/// Of an element, or of the page with -1. `what`: 0, the words, with one space between them; 1, the HTML inside;
/// 2, the HTML with the element; 3, plain text with its lines; 4, Markdown.
#[no_mangle]
pub unsafe extern "C" fn fogu_html_part(source: Str, fragment: i64, number: i64, what: i64) -> Str {
    let page = page(source, fragment);
    let e = page.element(number);
    let node = e.map_or(page.html.tree.root(), |e| *e);
    result(match what {
        0 => collapse_ws(&words(node)).trim().to_string(),
        1 => roomy(|| e.map_or_else(|| page.html.html(), |e| e.inner_html())),
        2 => roomy(|| e.map_or_else(|| page.html.html(), |e| e.html())),
        3 => roomy(|| to_text(node)),
        _ => roomy(|| to_markdown(node)),
    })
}

#[no_mangle]
pub unsafe extern "C" fn fogu_html_escape(s: Str) -> Str {
    result(escape(&text(s)))
}

/// What a browser shows for this text: with the tags written as text, only the entities are left to read.
#[no_mangle]
pub unsafe extern "C" fn fogu_html_unescape(s: Str) -> Str {
    let s = text(s);
    if !s.contains('&') {
        return result(&*s);
    }
    result(words(Html::parse_fragment(&s.replace('<', "&lt;")).tree.root()))
}

/// Lists of names with a space between them. Without `tags`, those that are usual in a text.
#[no_mangle]
pub unsafe extern "C" fn fogu_html_sanitize(s: Str, tags: Str, add: Str, remove: Str, attributes: Str, comments: i64) -> Str {
    let (s, tags, add, remove, attributes) = (text(s), text(tags), text(add), text(remove), text(attributes));
    let names = |s: &'static str| s.split_whitespace();
    // the builder keeps them only until the end of this function
    let still = |s: &Cow<str>| std::mem::transmute::<&str, &'static str>(&**s);
    let (tags, add, remove, attributes) = (still(&tags), still(&add), still(&remove), still(&attributes));
    let mut b = ammonia::Builder::default();
    if !tags.is_empty() {
        b.tags(names(tags).collect());
    }
    b.add_tags(names(add)).rm_tags(names(remove));
    // a tag that was asked for keeps what it has, also `style`: both at once is a panic there
    b.rm_clean_content_tags(names(tags).chain(names(add)));
    b.add_generic_attributes(names(attributes));
    if names(attributes).any(|a| a == "rel") {
        b.link_rel(None);
    }
    b.strip_comments(comments == 0);
    result(roomy(|| b.clean(&s).to_string()))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_html_out() -> Str {
    STATE.get().out.pointer()
}

#[no_mangle]
pub unsafe extern "C" fn fogu_html_problem() -> Str {
    STATE.get().problem.pointer()
}

/// All the text inside, as it is written.
fn words(node: NodeRef<Node>) -> String {
    node.descendants().filter_map(|n| n.value().as_text().map(|t| t.to_string())).collect()
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            space = true;
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    if space {
        out.push(' ');
    }
    out
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

// ---- conversions ----

const SKIP: &[&str] = &["script", "style", "head", "noscript", "template", "svg", "iframe", "object", "canvas"];
const BLOCK: &[&str] = &[
    "p", "div", "section", "article", "header", "footer", "nav", "main", "aside", "figure", "figcaption",
    "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "table", "tr", "blockquote", "pre", "dl", "dt",
    "dd", "form", "address", "hr", "fieldset", "details", "summary", "body", "html",
];

/// Collapses 3+ newlines into 2, trims the end of each line and the text.
fn tidy(s: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in s.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line);
    }
    out
}

/// Appends inline text with whitespace collapsed (no space at a line start).
fn push_inline(out: &mut String, text: &str) {
    let t = collapse_ws(text);
    let at_start = out.is_empty() || out.ends_with('\n') || out.ends_with(' ');
    out.push_str(if at_start { t.trim_start() } else { &t });
}

/// Plain text with paragraph breaks, list bullets and tab-separated cells.
fn to_text(node: NodeRef<Node>) -> String {
    fn walk(node: NodeRef<Node>, out: &mut String, pre: bool, level: usize) {
        if level > DEEPEST {
            return push_inline(out, &words(node));
        }
        match node.value() {
            Node::Text(t) => {
                if pre { out.push_str(&t[..]) } else { push_inline(out, &t[..]) }
            }
            Node::Element(e) => {
                let tag = e.name();
                if SKIP.contains(&tag) {
                    return;
                }
                match tag {
                    "br" => return out.push('\n'),
                    "hr" => return out.push_str("\n\n"),
                    "li" => out.push_str("\n- "),
                    "td" | "th" if node.prev_sibling().is_some_and(|s| s.value().is_element()) => out.push('\t'),
                    _ if BLOCK.contains(&tag) => out.push_str(if matches!(tag, "tr" | "dt" | "dd") { "\n" } else { "\n\n" }),
                    _ => {}
                }
                for c in node.children() {
                    walk(c, out, pre || tag == "pre", level + 1);
                }
                if BLOCK.contains(&tag) && tag != "li" {
                    out.push('\n');
                }
            }
            Node::Document | Node::Fragment => node.children().for_each(|c| walk(c, out, pre, level + 1)),
            _ => {}
        }
    }
    let mut out = String::new();
    walk(node, &mut out, false, 0);
    tidy(&out)
}

/// Markdown (CommonMark + tables) from an HTML tree.
fn to_markdown(node: NodeRef<Node>) -> String {
    fn children(node: NodeRef<Node>, pre: bool, level: usize) -> String {
        let mut out = String::new();
        for c in node.children() {
            walk(c, &mut out, pre, level + 1);
        }
        out
    }
    fn inline(node: NodeRef<Node>, level: usize) -> String {
        collapse_ws(&children(node, false, level)).trim().to_string()
    }
    fn walk(node: NodeRef<Node>, out: &mut String, pre: bool, level: usize) {
        if level > DEEPEST {
            return push_inline(out, &words(node));
        }
        match node.value() {
            Node::Text(t) => {
                if pre { out.push_str(&t[..]) } else { push_inline(out, &t[..]) }
            }
            Node::Document | Node::Fragment => node.children().for_each(|c| walk(c, out, pre, level + 1)),
            Node::Element(e) => {
                let tag = e.name();
                if SKIP.contains(&tag) {
                    return;
                }
                match tag {
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        let size = tag[1..].parse::<usize>().unwrap_or(1);
                        out.push_str(&format!("\n\n{} {}\n\n", "#".repeat(size), inline(node, level)));
                    }
                    "strong" | "b" => wrap(out, "**", &inline(node, level)),
                    "em" | "i" => wrap(out, "*", &inline(node, level)),
                    "del" | "s" | "strike" => wrap(out, "~~", &inline(node, level)),
                    "code" if !pre => wrap(out, "`", &collapse_ws(&children(node, true, level))),
                    "pre" => {
                        let lang = node
                            .children()
                            .filter_map(ElementRef::wrap)
                            .find(|c| c.value().name() == "code")
                            .and_then(|c| c.value().classes().find_map(|k| k.strip_prefix("language-").map(String::from)))
                            .unwrap_or_default();
                        let code = children(node, true, level);
                        out.push_str(&format!("\n\n```{}\n{}\n```\n\n", lang, code.trim_end_matches('\n')));
                    }
                    "a" => {
                        let text = inline(node, level);
                        match e.attr("href") {
                            Some(href) if !href.is_empty() => {
                                push_inline(out, "");
                                out.push_str(&format!("[{}]({})", text, href));
                            }
                            _ => push_inline(out, &text),
                        }
                    }
                    "img" => {
                        let src = e.attr("src").unwrap_or("");
                        out.push_str(&format!("![{}]({})", e.attr("alt").unwrap_or(""), src));
                    }
                    "br" => out.push_str("  \n"),
                    "hr" => out.push_str("\n\n---\n\n"),
                    "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "nav" | "aside" | "figure"
                    | "figcaption" | "form" | "address" | "details" | "summary" | "dl" => {
                        out.push_str("\n\n");
                        out.push_str(&children(node, false, level));
                        out.push_str("\n\n");
                    }
                    "dt" | "dd" => {
                        out.push('\n');
                        out.push_str(&inline(node, level));
                        out.push('\n');
                    }
                    "blockquote" => {
                        let body = tidy(&children(node, false, level));
                        let quoted: Vec<String> = body.lines().map(|l| if l.is_empty() { ">".into() } else { format!("> {}", l) }).collect();
                        out.push_str(&format!("\n\n{}\n\n", quoted.join("\n")));
                    }
                    "ul" | "ol" => {
                        let mut n = 0;
                        out.push_str("\n\n");
                        for li in node.children().filter_map(ElementRef::wrap).filter(|c| c.value().name() == "li") {
                            n += 1;
                            let bullet = if tag == "ol" { format!("{}. ", n) } else { "- ".into() };
                            let body = tidy(&children(*li, false, level));
                            let pad = " ".repeat(bullet.len());
                            for (i, line) in body.lines().enumerate() {
                                if i == 0 {
                                    out.push_str(&format!("{}{}\n", bullet, line));
                                } else if line.is_empty() {
                                    out.push('\n');
                                } else {
                                    out.push_str(&format!("{}{}\n", pad, line));
                                }
                            }
                        }
                        out.push('\n');
                    }
                    "table" => {
                        let tr = Selector::parse("tr").unwrap();
                        let cell = Selector::parse("th, td").unwrap();
                        let Some(table) = ElementRef::wrap(node) else { return };
                        let rows: Vec<Vec<String>> = table
                            .select(&tr)
                            .map(|r| r.select(&cell).map(|c| inline(*c, level).replace('|', "\\|")).collect())
                            .filter(|r: &Vec<String>| !r.is_empty())
                            .collect();
                        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
                        out.push_str("\n\n");
                        for (i, r) in rows.iter().enumerate() {
                            let mut cells = r.clone();
                            cells.resize(width, String::new());
                            out.push_str(&format!("| {} |\n", cells.join(" | ")));
                            if i == 0 {
                                out.push_str(&format!("|{}\n", " --- |".repeat(width)));
                            }
                        }
                        out.push('\n');
                    }
                    _ => {
                        let inner = children(node, pre, level);
                        out.push_str(&inner);
                    }
                }
            }
            _ => {}
        }
    }
    fn wrap(out: &mut String, mark: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        push_inline(out, "");
        out.push_str(mark);
        out.push_str(text);
        out.push_str(mark);
    }
    let mut out = String::new();
    walk(node, &mut out, false, 0);
    tidy(&out)
}

// ---- templates ----

fn environment(escape: bool) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_auto_escape_callback(move |_| if escape { AutoEscape::Html } else { AutoEscape::None });
    // the text may be of anybody, so what runs something is taken out
    env.add_filter("markdown", |s: String| minijinja::Value::from_safe_string(ammonia::clean(&markdown::plain_html(&s))));
    env.add_filter("striptags", |s: String| to_text(Html::parse_fragment(&s).tree.root()));
    // null prints nothing, and a bool is as Fogu writes it
    env.set_formatter(|out, state, value| match value.kind() {
        ValueKind::None | ValueKind::Undefined => Ok(()),
        ValueKind::Bool => out.write_str(if value.is_true() { "true" } else { "false" }).map_err(minijinja::Error::from),
        _ => minijinja::escape_formatter(out, state, value),
    });
    env
}

fn why(e: minijinja::Error) -> String {
    let mut all = format!("template: {e}");
    let mut source = std::error::Error::source(&e);
    while let Some(s) = source {
        all.push_str(&format!(": {s}"));
        source = s.source();
    }
    all
}

/// `data` is JSON. With a folder, `name` is a file of it, or `source` may use its files if there is no name.
#[no_mangle]
pub unsafe extern "C" fn fogu_html_render(source: Str, folder: Str, name: Str, data: Str, escape: i64) -> i64 {
    let (source, folder, name, data) = (text(source), text(folder), text(name), text(data));
    outcome(roomy(|| {
        let data: serde_json::Value = serde_json::from_str(&data).map_err(|e| format!("template: {e}"))?;
        let mut env = environment(escape != 0);
        if !folder.is_empty() {
            if !std::path::Path::new(&*folder).is_dir() {
                return Err(format!("template: '{folder}' is not a folder"));
            }
            env.set_loader(minijinja::path_loader(&*folder));
        }
        let data = minijinja::Value::from_serialize(&data);
        if name.is_empty() {
            env.render_named_str("template", &source, data).map_err(why)
        } else {
            env.get_template(&name).and_then(|t| t.render(data)).map_err(why)
        }
    }))
}
/// Is the template well written?
#[no_mangle]
pub unsafe extern "C" fn fogu_html_check(source: Str) -> i64 {
    let source = text(source);
    outcome(roomy(|| environment(true).template_from_named_str("template", &source).map(|_| String::new()).map_err(why)))
}
