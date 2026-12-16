//! What a program asks of the system: files, folders, the environment and other programs.

pub mod io;
pub mod log;
pub mod process;
pub mod signal;

use std::ffi::OsString;
use std::io::Error;

/// Why it failed, in the words of the system: without the number, which no one reads.
pub fn reason(e: &Error) -> String {
    let text = e.to_string();
    let text = text.rfind(" (os error ").map_or(text.as_str(), |n| &text[..n]);
    text.trim_end_matches(['.', '\r', '\n']).to_string()
}

/// A name of the program for the system. On Windows the names are UTF-16 there.
pub fn name(text: &[u8]) -> OsString {
    #[cfg(unix)]
    return std::os::unix::ffi::OsStringExt::from_vec(text.to_vec());
    #[cfg(not(unix))]
    String::from_utf8_lossy(text).into_owned().into()
}

/// And back: on Windows with `/`.
pub fn path_text(path: impl Into<OsString>) -> Vec<u8> {
    #[cfg(unix)]
    return std::os::unix::ffi::OsStringExt::into_vec(path.into());
    #[cfg(not(unix))]
    path.into().to_string_lossy().replace('\\', "/").into_bytes()
}
