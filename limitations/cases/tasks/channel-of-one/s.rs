use std::{sync::mpsc, thread};
fn first() -> i32 {
    let (out, c) = mpsc::sync_channel(0);
    thread::spawn(move || { for i in 0..3 { if out.send(i).is_err() { return } } });
    c.recv().unwrap()
}
fn main() {
    let n = if std::env::args().count() == 2 { 2000 } else { 22000 };
    println!("{}", (0..n).map(|_| first()).sum::<i32>());
}
