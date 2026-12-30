//! Printing. The output goes through the streams of the C library, which a program shares with the C
//! functions that it declares: what both write keeps its order.

use super::number::{self, Digits};
use super::task;
use super::text::{bytes, encode, string, Str};
use super::worker;
use libc::FILE;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};

#[cfg(windows)]
extern "C" {
    fn __acrt_iob_func(index: u32) -> *mut FILE;
    fn _errno() -> *mut libc::c_int;
}
#[cfg(not(windows))]
extern "C" {
    #[cfg_attr(target_vendor = "apple", link_name = "__stdoutp")]
    static mut stdout: *mut FILE;
    #[cfg_attr(target_vendor = "apple", link_name = "__stderrp")]
    static mut stderr: *mut FILE;
}

/// Did what the program wrote last, to either stream, end a line? (What the C functions write is not seen.)
static AT_LINE_START: AtomicBool = AtomicBool::new(true);

/// The `errno` of the first write of the output that failed: a full disk, for example. 0 if none did.
static LOST: AtomicI32 = AtomicI32::new(0);

fn output_failed() {
    // the error of the C library, which on Windows is not the last one of the system
    #[cfg(windows)]
    let code = unsafe { *_errno() };
    #[cfg(not(windows))]
    let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    let code = if code == 0 { libc::EIO } else { code };
    let _ = LOST.compare_exchange(0, code, Relaxed, Relaxed);
}

/// To a stream of the process: the C library may keep the text and write it later.
fn put(stream: Stream, text: &[u8]) {
    let written = unsafe { libc::fwrite(text.as_ptr().cast(), 1, text.len(), stream.file()) };
    if written < text.len() && matches!(stream, Stream::Out) {
        output_failed();
    }
    wrote(text);
}

/// What the program printed did not reach its place. An output that was closed before the program began, or that a
/// program of windows does not have, is of who started it: nothing was lost.
fn lost_output() -> Option<String> {
    let code = LOST.load(Relaxed);
    let why = unsafe { std::ffi::CStr::from_ptr(libc::strerror(code)) }.to_string_lossy();
    (code != 0 && code != libc::EBADF).then(|| format!("the output could not be written: {why}"))
}

/// The end of a program that did its work: all that it printed is written, or it ends with an error.
pub fn finish_output() {
    Stream::Out.flush();
    if let Some(why) = lost_output() {
        die(why);
    }
}

fn wrote(text: &[u8]) {
    if let Some(&last) = text.last() {
        AT_LINE_START.store(last == b'\n', Relaxed);
    }
}

/// What is printed goes to the line of the core, also if there is only one.
static TO_TEXT: AtomicBool = AtomicBool::new(false);

/// What is printed until `fogu_print_text` goes into a text: `${list}`.
#[no_mangle]
pub unsafe extern "C" fn fogu_print_to_text() {
    TO_TEXT.store(true, Relaxed);
    let c = task::core();
    (*c).text = (*c).line.len();
}

#[no_mangle]
pub unsafe extern "C" fn fogu_print_text() -> Str {
    TO_TEXT.store(false, Relaxed);
    let c = task::core();
    let made = string([&(&(*c).line)[(*c).text..]]);
    (*c).line.truncate((*c).text);
    made
}

#[derive(Clone, Copy)]
pub enum Stream {
    Out,
    Error,
}

impl Stream {
    fn file(self) -> *mut FILE {
        #[cfg(windows)]
        return unsafe { __acrt_iob_func(if matches!(self, Stream::Out) { 1 } else { 2 }) };
        #[cfg(not(windows))]
        match self {
            Stream::Out => unsafe { stdout },
            Stream::Error => unsafe { stderr },
        }
    }

    pub fn write(self, text: impl AsRef<[u8]>) {
        let text = text.as_ref();
        if (task::several() || TO_TEXT.load(Relaxed)) && matches!(self, Stream::Out) {
            // each core has its own line, so that those of two tasks do not mix
            return unsafe { (*task::core()).line.extend_from_slice(text) };
        }
        put(self, text);
    }

    /// What this core wrote goes to the stream of the process.
    pub fn end_line() {
        if task::several() {
            let line = unsafe { &mut (*task::core()).line };
            put(Stream::Out, line);
            line.clear();
        }
    }

    pub fn flush(self) {
        if matches!(self, Stream::Out) {
            Stream::end_line();
        }
        if unsafe { libc::fflush(self.file()) } != 0 && matches!(self, Stream::Out) {
            output_failed();
        }
    }
}

#[no_mangle]
pub extern "C" fn fogu_flush() {
    Stream::Out.flush();
}

/// Ends the program with an error.
pub fn die(message: impl AsRef<[u8]>) -> ! {
    worker::finish();
    fogu_flush();
    super::handle::report_pending();
    // in a task, under `fogu test`: the error goes with the event
    if !crate::base::test::dying(Some(message.as_ref())) {
        // under `fogu test`, the message has a line of its own after what the test wrote
        let apart: &[u8] = if crate::base::test::followed() && !AT_LINE_START.load(Relaxed) { b"\n" } else { b"" };
        let line = [apart, b"error: ", message.as_ref(), b"\n"].concat();
        Stream::Error.write(line);
    }
    if task::several() {
        // the other cores are still running: nothing is torn down under them
        unsafe { libc::_exit(1) }
    }
    unsafe { libc::exit(1) }
}

#[cold]
pub fn out_of_memory() -> ! {
    die("out of memory")
}

/// The same, with the place in the source if there is one: the library, and what is in an `any`, have none.
#[cold]
pub fn die_in(place: Str, message: impl AsRef<[u8]>) -> ! {
    let place = if place.is_null() { b"" } else { unsafe { bytes(place) } };
    if place.is_empty() {
        die(message)
    }
    die([message.as_ref(), b"\n  at ", place].concat())
}

/// 0 division by zero, 1 overflow, 2 negative exponent
#[no_mangle]
pub extern "C" fn fogu_panic(code: i64, place: Str) {
    die_in(place, match code {
        0 => "division by zero",
        1 => "integer overflow",
        3 => "negative number of places in a shift",
        _ => "negative integer exponent in '**' (use float)",
    })
}

#[no_mangle]
pub unsafe extern "C" fn fogu_die_error(message: Str) {
    die(if message.is_null() { b"nil" } else { bytes(message) })
}

/// An error that nobody handled: with the place where it was made or, for one of the library, the `?` that
/// ended the program.
#[no_mangle]
pub unsafe extern "C" fn fogu_die_at(e: Str, asked: Str) {
    let made = super::text::error_place(e);
    let place = bytes(if made.is_null() { asked } else { made });
    die([bytes(e), b"\n  at ", place].concat())
}

#[no_mangle]
pub extern "C" fn fogu_print_int(v: i64) {
    Stream::Out.write(Digits::of(v));
}
#[no_mangle]
pub extern "C" fn fogu_print_uint(v: i64) {
    Stream::Out.write(Digits::of(v as u64));
}
#[no_mangle]
pub extern "C" fn fogu_print_float(v: f64) {
    Stream::Out.write(number::float(v));
}
#[no_mangle]
pub extern "C" fn fogu_print_bool(v: i64) {
    Stream::Out.write(if v != 0 { "true" } else { "false" });
}
#[no_mangle]
pub unsafe extern "C" fn fogu_print_str(s: Str) {
    Stream::Out.write(bytes(s));
}
#[no_mangle]
pub extern "C" fn fogu_print_char(c: i64) {
    Stream::Out.write(encode(c, &mut [0; 4]));
}
#[no_mangle]
pub extern "C" fn fogu_print_duration(ns: i64) {
    Stream::Out.write(number::duration(ns));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_print_error(e: Str) {
    if e.is_null() {
        return Stream::Out.write("nil");
    }
    Stream::Out.write("error: ");
    Stream::Out.write(bytes(e));
}
#[no_mangle]
pub extern "C" fn fogu_print_space() {
    Stream::Out.write(" ");
}
#[no_mangle]
pub extern "C" fn fogu_print_newline() {
    Stream::Out.write("\n");
    // the handler of a stack overflow cannot use the streams: each line goes out at once
    if task::started() {
        fogu_flush();
    }
}
