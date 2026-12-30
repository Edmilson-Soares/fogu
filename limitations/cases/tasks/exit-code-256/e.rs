use std::process::ExitCode;
fn main() -> ExitCode {
    let failures = 256;
    ExitCode::from(u8::try_from(failures).unwrap_or(u8::MAX))      // the type has only what the system keeps
}
