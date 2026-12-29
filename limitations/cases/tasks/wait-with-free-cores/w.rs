use std::{sync::mpsc, thread, time::Duration};
fn compute(k: i64) -> i64 {
    let mut s = k;
    for i in 0..80_000_000 { s = (s * 31 + i) % 1000003 }
    s
}
fn main() {
    let mut late = 0;
    for i in 0..10 {
        let (out, t) = mpsc::channel();
        thread::spawn(move || out.send(compute(i)));
        match t.recv_timeout(Duration::from_millis(50)) {
            Ok(_) => late += 1,
            Err(_) => { t.recv().unwrap(); }
        }
    }
    println!("{late}");
}
