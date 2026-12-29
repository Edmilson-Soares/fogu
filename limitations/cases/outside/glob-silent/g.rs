use std::{fs, io, path::Path};
fn walk(p: &Path) -> io::Result<()> {
    for e in fs::read_dir(p)? {
        let p = e?.path();
        if p.is_dir() { walk(&p)? } else { println!("{}", p.display()) }
    }
    Ok(())
}
fn main() {
    if let Err(e) = walk(Path::new("data")) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
