//! `fogu:test`.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::output::{die, Stream};
use crate::runtime::text::{bytes, Str};

#[no_mangle]
pub unsafe extern "C" fn fogu_test_fail(message: Str) {
    die(bytes(message))
}

/// What `fogu test` asks of the tests of a file: the variable `FOGU_TEST_<name>`, or "".
#[no_mangle]
pub unsafe extern "C" fn fogu_test_setting(name: Str) -> Str {
    per_thread! { static TEXT: Buffer = Buffer::new(); }
    let text = TEXT.get();
    let name = format!("FOGU_TEST_{}", String::from_utf8_lossy(bytes(name)));
    text.set(std::env::var(name).unwrap_or_default());
    text.pointer()
}

/// Where `fogu test` is in a file: a line of its own, after what the tests wrote, which goes out first.
/// It may come after the beginning of a line, so it starts with a mark that `fogu test` looks for.
#[no_mangle]
pub unsafe extern "C" fn fogu_test_event(text: Str) {
    Stream::Out.flush();
    Stream::Error.flush();
    Stream::Out.write([b"\x01fogu-test ", bytes(text), b"\n"].concat());
    Stream::Out.flush();
}

/// The program is compiled and starts: for `fogu test`, the time limit is for what comes after this.
pub fn begin() {
    if std::env::var_os("FOGU_TEST_EVENTS").is_some() {
        unsafe { fogu_test_event(c"begin".as_ptr().cast()) }
    }
}
