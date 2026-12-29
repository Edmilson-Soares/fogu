// What Rust can do by hand: a value that reports itself, kept where every end of the program passes.
use std::{sync::Mutex, thread, process};
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());
fn end(code: i32) -> ! {
    for e in PENDING.lock().unwrap().drain(..) { eprintln!("error in a task: {e}"); }
    process::exit(code)
}
fn main() {
    thread::spawn(|| PENDING.lock().unwrap().push("the record was not saved".into())).join().unwrap();
    end(0)
}
