fn main() {
    let o = std::process::Command::new("printf").arg("one\\0two\\0").output().unwrap();
    println!("{}", o.stdout.len());
}
