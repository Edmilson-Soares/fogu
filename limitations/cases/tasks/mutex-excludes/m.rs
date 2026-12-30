use std::{sync::Mutex, thread};
fn main() {
    let m = Mutex::new(0);
    thread::scope(|s| for _ in 0..4 { s.spawn(|| for _ in 0..20000 { *m.lock().unwrap() += 1 }); });
    println!("{}", m.into_inner().unwrap());
}
