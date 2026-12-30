use std::{sync::mpsc, thread};
fn main() {
    let (out, c) = mpsc::sync_channel(0);
    thread::spawn(move || { for i in 0..3 { out.send(i).unwrap() } });
    for v in c { println!("{v}") }
    println!("end");
}
