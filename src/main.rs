use std::process::ExitCode;

fn main() -> ExitCode {
    fogu::driver::cli::run(std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect())
}
