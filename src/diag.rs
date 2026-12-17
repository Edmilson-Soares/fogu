//! Spans and diagnostics (error messages with location).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Span { start, end }
    }

    /// Smallest span covering `self` and `other`.
    pub fn to(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub message: String,
    pub span: Span,
    pub note: Option<String>,
    /// A related place in the same file; its line replaces `{line}` in the note.
    pub related: Option<Span>,
}

impl Diagnostic {
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        Diagnostic {
            message: message.into(),
            span,
            note: None,
            related: None,
        }
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// A note that mentions the line of another place: `{line}` in `note`.
    pub fn with_note_at(mut self, note: impl Into<String>, at: Span) -> Self {
        self.related = Some(at);
        self.with_note(note)
    }

    /// Formats the error with line/column and the source line underlined.
    pub fn render(&self, file: &str, src: &str) -> String {
        self.render_as("error", file, src)
    }

    /// The same as a warning, which does not stop the compiler.
    pub fn render_warning(&self, file: &str, src: &str) -> String {
        self.render_as("warning", file, src)
    }

    fn render_as(&self, kind: &str, file: &str, src: &str) -> String {
        let start = self.span.start.min(src.len());
        let line_start = src[..start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = src[start..].find('\n').map_or(src.len(), |i| start + i);
        let line_no = src[..start].matches('\n').count() + 1;
        let col = src[line_start..start].chars().count() + 1;
        let end = self.span.end.clamp(start, line_end);
        let width = src[start..end].chars().count().max(1);
        let gutter = line_no.to_string();
        let pad = " ".repeat(gutter.len());

        let mut out = format!("{kind}: {}\n", self.message);
        out += &format!("{pad}--> {file}:{line_no}:{col}\n");
        out += &format!("{pad} |\n");
        out += &format!("{gutter} | {}\n", &src[line_start..line_end]);
        out += &format!("{pad} | {}{}\n", " ".repeat(col - 1), "^".repeat(width));
        if let Some(note) = &self.note {
            let note = match self.related {
                Some(at) => {
                    let line = src[..at.start.min(src.len())].matches('\n').count() + 1;
                    note.replace("{line}", &line.to_string())
                }
                None => note.clone(),
            };
            out += &format!("{pad} = note: {note}\n");
        }
        out
    }
}

pub fn render_all(diags: &[Diagnostic], file: &str, src: &str) -> String {
    let mut out = String::new();
    for d in diags {
        out += &d.render(file, src);
        out.push('\n');
    }
    out += &format!(
        "aborting due to {} error{}\n",
        diags.len(),
        if diags.len() == 1 { "" } else { "s" }
    );
    out
}
