use std::{fs, io::Write};
fn main() -> std::io::Result<()> {
    let real = fs::canonicalize("app.conf")?; // the file, not the link
    let part = real.with_extension("tmp");
    let mut f = fs::File::create(&part)?;
    f.write_all(b"new")?;
    f.sync_all()?;
    fs::rename(&part, &real)
}
