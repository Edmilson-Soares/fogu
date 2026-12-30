// the new text goes to a file beside, which then takes the name of the old one
use std::io::Write;
fn replace(path: &str) -> std::io::Result<()> {
    let part = format!("{path}.tmp");
    let done = (|| {
        let mut f = std::fs::File::create(&part)?;
        f.write_all(b"fn main() {\n    print(1)\n}\n")?;
        f.sync_all()?;
        std::fs::rename(&part, path)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}
fn main() {
    if replace(&std::env::args().nth(1).unwrap()).is_err() {
        std::process::exit(1);
    }
}
