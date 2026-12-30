use std::{fs, io::Write};
fn save(text: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create("disk/data.tmp")?;
    f.write_all(text)?;
    f.sync_all()?;
    fs::rename("disk/data.tmp", "disk/data")
}
fn main() {
    if save("new ".repeat(100000).as_bytes()).is_err() {
        let _ = fs::remove_file("disk/data.tmp");
        println!("error");
    }
    println!("{} {}", fs::read_to_string("disk/data").unwrap(), fs::read_dir("disk").unwrap().count());
}
