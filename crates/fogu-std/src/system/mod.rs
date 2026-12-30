//! What a program asks of the system: files, folders, the environment and other programs.

pub mod io;
pub mod log;
// WebAssembly has no other programs and no signals: `src/frontend/wasm.rs` refuses what needs them
#[cfg(not(target_family = "wasm"))]
pub mod process;
#[cfg(not(target_family = "wasm"))]
pub mod shell;
#[cfg(not(target_family = "wasm"))]
pub mod signal;
#[cfg(not(target_family = "wasm"))]
pub mod ssh;
pub mod zip;

use std::ffi::OsString;
#[cfg(unix)]
use std::os::unix::ffi::OsStringExt;
#[cfg(target_os = "wasi")]
use std::os::wasi::ffi::OsStringExt;
use std::io::Error;

/// Why it failed, in the words of the system: without the number, which no one reads.
pub fn reason(e: &Error) -> String {
    let text = e.to_string();
    let text = text.rfind(" (os error ").map_or(text.as_str(), |n| &text[..n]);
    text.trim_end_matches(['.', '\r', '\n']).to_string()
}

/// The `code` of an error of the system: the same on every platform, and "" for one that has none.
pub fn code(e: &Error) -> &'static str {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => "NOT_FOUND",
        PermissionDenied => "PERMISSION_DENIED",
        AlreadyExists => "ALREADY_EXISTS",
        NotADirectory => "NOT_A_FOLDER",
        IsADirectory => "IS_A_FOLDER",
        DirectoryNotEmpty => "NOT_EMPTY",
        StorageFull => "NO_SPACE",
        ReadOnlyFilesystem => "READ_ONLY",
        CrossesDevices => "OTHER_DEVICE",
        TimedOut => "TIMED_OUT",
        ConnectionRefused => "CONNECTION_REFUSED",
        ConnectionReset => "CONNECTION_RESET",
        ConnectionAborted => "CONNECTION_ABORTED",
        BrokenPipe => "BROKEN_PIPE",
        AddrInUse => "ADDRESS_IN_USE",
        AddrNotAvailable => "ADDRESS_NOT_AVAILABLE",
        HostUnreachable | NetworkUnreachable => "UNREACHABLE",
        _ => "",
    }
}

/// A name of the program for the system. On Windows the names are UTF-16 there.
pub fn name(text: &[u8]) -> OsString {
    #[cfg(any(unix, target_os = "wasi"))]
    return OsStringExt::from_vec(text.to_vec());
    #[cfg(not(any(unix, target_os = "wasi")))]
    String::from_utf8_lossy(text).into_owned().into()
}

/// And back: on Windows with `/`.
pub fn path_text(path: impl Into<OsString>) -> Vec<u8> {
    #[cfg(any(unix, target_os = "wasi"))]
    return OsStringExt::into_vec(path.into());
    #[cfg(not(any(unix, target_os = "wasi")))]
    path.into().to_string_lossy().replace('\\', "/").into_bytes()
}
