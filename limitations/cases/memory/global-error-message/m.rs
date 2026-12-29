use std::sync::Mutex;
static LAST: Mutex<Option<String>> = Mutex::new(None);
fn retry() { *LAST.lock().unwrap() = None; }
fn main() {
    *LAST.lock().unwrap() = Some(format!("first problem {}", 1));
    let message = LAST.lock().unwrap().clone().unwrap(); // a view would keep the lock
    retry();
    println!("{message}");
}
