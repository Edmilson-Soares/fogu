use std::io::Write;
fn main() {
    let mut out = std::io::stdout();
    if let Err(e) = writeln!(out, "text").and_then(|_| out.flush()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
