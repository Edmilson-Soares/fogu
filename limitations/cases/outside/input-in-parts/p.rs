use std::{fs::File, io::{BufRead, BufReader, Read}, process::{Command, Stdio}};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let from: Box<dyn Read> = if a[1] == "file" {
        Box::new(File::open(&a[2]).unwrap())
    } else {
        Box::new(Command::new("cat").arg(&a[2]).stdout(Stdio::piped()).spawn().unwrap().stdout.unwrap())
    };
    let (mut from, mut line, mut n) = (BufReader::new(from), String::new(), 0);
    while from.read_line(&mut line).unwrap() > 0 {
        n += 1;
        line.clear();
    }
    println!("{n}");
}
