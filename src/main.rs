use std::process::ExitCode;

fn main() -> ExitCode {
    fogu::driver::cli::run(std::env::args().skip(1).collect())
}
