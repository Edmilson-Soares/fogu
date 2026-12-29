use std::{sync::Mutex, thread};
fn main() {
    let m = Mutex::new(());
    let mine = m.lock().unwrap();
    thread::scope(|s| { s.spawn(|| drop(mine)); });     // the guard cannot go to another thread
}
