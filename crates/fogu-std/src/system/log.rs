//! `fogu:log`: lines about what a program does. Any core may write: a lock keeps each line whole.

use super::{name, reason};
use crate::base::json::quote;
use crate::base::time;
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::output::{die, Stream};
use crate::runtime::text::{bytes, Str};
use std::fs::{self, File, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

const LEVELS: [&str; 6] = ["trace", "debug", "info", "warn", "error", "off"];
const COLORS: [&str; 5] = ["\x1b[2m", "\x1b[36m", "\x1b[32m", "\x1b[33m", "\x1b[31m"];
/// Not known yet: it comes from the environment.
const UNSET: usize = usize::MAX;

enum Output {
    Stream(Stream),
    File(File),
}

struct Settings {
    /// `None`: what the environment says.
    json: Option<bool>,
    time: bool,
    output: Output,
}

static LEVEL: AtomicUsize = AtomicUsize::new(UNSET);
static SETTINGS: Mutex<Settings> = Mutex::new(Settings { json: None, time: true, output: Output::Stream(Stream::Error) });

per_thread! {
    static PROBLEM: Buffer = Buffer::new();
    /// Of the line that comes next.
    static FIELDS: Vec<(String, String)> = Vec::new();
}

fn settings() -> MutexGuard<'static, Settings> {
    SETTINGS.lock().unwrap_or_else(PoisonError::into_inner)
}

unsafe fn words(s: Str) -> String {
    String::from_utf8_lossy(bytes(s)).into_owned()
}

fn level() -> usize {
    let level = LEVEL.load(Ordering::Relaxed);
    if level != UNSET {
        return level;
    }
    let wanted = std::env::var("FOGU_LOG").unwrap_or_default().to_lowercase();
    let level = LEVELS.iter().position(|l| *l == wanted).unwrap_or(2);
    // unless another core has set it meanwhile
    LEVEL.compare_exchange(UNSET, level, Ordering::Relaxed, Ordering::Relaxed).map_or_else(|set| set, |_| level)
}
#[no_mangle]
pub extern "C" fn fogu_log_level() -> i64 {
    level() as i64
}
#[no_mangle]
pub unsafe extern "C" fn fogu_log_set_level(wanted: Str) {
    let wanted = words(wanted);
    match LEVELS.iter().position(|l| *l == wanted) {
        Some(level) => LEVEL.store(level, Ordering::Relaxed),
        None => die(format!("log: unknown level '{wanted}' ({})", LEVELS.join(" "))),
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_log_format(format: Str) {
    settings().json = Some(match bytes(format) {
        b"text" => false,
        b"json" => true,
        _ => die(format!("log: unknown format '{}' (text json)", words(format))),
    });
}

#[no_mangle]
pub extern "C" fn fogu_log_time(show: i64) {
    settings().time = show != 0;
}

fn open(path: &[u8]) -> io::Result<File> {
    let path = PathBuf::from(name(path));
    if let Some(folder) = path.parent().filter(|f| !f.as_os_str().is_empty()) {
        fs::create_dir_all(folder)?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}
/// 1, or 0 and a problem.
#[no_mangle]
pub unsafe extern "C" fn fogu_log_output(to: Str) -> i64 {
    let output = match bytes(to) {
        b"stderr" => Output::Stream(Stream::Error),
        b"stdout" => Output::Stream(Stream::Out),
        path => match open(path) {
            Ok(file) => Output::File(file),
            Err(e) => {
                PROBLEM.get().set(format!("{}: {}", words(to), reason(&e)));
                return 0;
            }
        },
    };
    settings().output = output;
    1
}
#[no_mangle]
pub unsafe extern "C" fn fogu_log_problem() -> Str {
    PROBLEM.get().pointer()
}

#[no_mangle]
pub unsafe extern "C" fn fogu_log_field(name: Str, value: Str) {
    FIELDS.get().push((words(name), words(value)));
}

/// Control characters, other ends of line, and marks that change the order in which the text is seen.
fn hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// What comes from outside cannot start a line of its own, nor give orders to the terminal.
pub(crate) fn plain(out: &mut Buffer, text: &str) {
    for c in text.chars() {
        match c {
            '\n' => out.add("\\n"),
            '\r' => out.add("\\r"),
            '\t' => out.add("\\t"),
            c if hidden(c) => out.add(format!("\\u{:04x}", c as u32)),
            c => out.add(c.encode_utf8(&mut [0; 4])),
        }
    }
}

/// As JSON, where the same characters are written in the same way.
fn quoted(out: &mut Buffer, text: &str) {
    let mut quoted = Buffer::new();
    quote(&mut quoted, text.as_bytes());
    plain(out, &String::from_utf8_lossy(&quoted.0));
}

/// A name or a value: in quotes, if without them it would not be clear where it ends.
fn word(out: &mut Buffer, text: &str) {
    if !text.is_empty() && !text.contains(|c: char| c.is_whitespace() || hidden(c) || matches!(c, '=' | '"')) {
        return out.add(text);
    }
    quoted(out, text);
}

fn text_line(level: usize, message: &str, fields: &[(String, String)], now: Option<&Buffer>, colors: bool) -> Buffer {
    let mut out = Buffer::new();
    let (color, end) = if colors { (COLORS[level], "\x1b[0m") } else { ("", "") };
    if let Some(now) = now {
        out.add(&now.0);
        out.add(" ");
    }
    out.add(format!("{color}{:<5}{end} ", LEVELS[level].to_uppercase()));
    plain(&mut out, message);
    for (name, value) in fields {
        out.add(" ");
        word(&mut out, name);
        out.add("=");
        word(&mut out, value);
    }
    out.add("\n");
    out
}

fn json_line(level: usize, message: &str, fields: &[(String, String)], now: Option<&Buffer>) -> Buffer {
    let mut out = Buffer::new();
    out.add("{");
    if let Some(now) = now {
        out.add("\"time\":");
        quote(&mut out, &now.0);
        out.add(",");
    }
    out.add(format!("\"level\":\"{}\",\"msg\":", LEVELS[level]));
    quoted(&mut out, message);
    for (name, value) in fields {
        out.add(",");
        // a field does not take the place of what is in every line
        let taken = matches!(name.as_str(), "time" | "level" | "msg");
        quoted(&mut out, &format!("{}{name}", if taken { "fields." } else { "" }));
        out.add(":");
        quoted(&mut out, value);
    }
    out.add("}\n");
    out
}

/// A line with the fields that `fogu_log_field` gave.
#[no_mangle]
pub unsafe extern "C" fn fogu_log_write(level: i64, message: Str) {
    let level = level as usize;
    let message = words(message);
    let mut fields = std::mem::take(FIELDS.get());
    fields.sort();
    let mut settings = settings();
    let json = *settings.json.get_or_insert_with(|| std::env::var("FOGU_LOG_FORMAT").is_ok_and(|f| f == "json"));
    let now = settings.time.then(|| {
        let mut now = Buffer::new();
        time::format(&mut now, time::fogu_time_now(), 0, b"%FT%T.%3fZ");
        now
    });
    let line = if json {
        json_line(level, &message, &fields, now.as_ref())
    } else {
        let terminal = match &settings.output {
            Output::Stream(Stream::Out) => io::stdout().is_terminal(),
            Output::Stream(Stream::Error) => io::stderr().is_terminal(),
            Output::File(_) => false,
        };
        // the old console of Windows would show the codes
        let colors = cfg!(not(windows)) && terminal && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
        text_line(level, &message, &fields, now.as_ref(), colors)
    };
    match &mut settings.output {
        Output::Stream(stream) => {
            stream.write(&line.0);
            stream.flush();
        }
        // a program does not stop because its log could not be written, but who runs it is told, once
        Output::File(file) => {
            static TOLD: AtomicBool = AtomicBool::new(false);
            if let Err(why) = file.write_all(&line.0) {
                if !TOLD.swap(true, Ordering::Relaxed) {
                    Stream::Error.write(format!("fogu:log: lines are being lost, the file could not be written: {why}\n"));
                    Stream::Error.flush();
                }
            }
        }
    }
}
