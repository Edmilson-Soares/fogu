use std::sync::Mutex;
fn load() -> Result<i32, &'static str> { Err("no data") }
fn update(m: &Mutex<i32>) -> Result<i32, &'static str> {
    let mut held = m.lock().unwrap();
    *held = load()?;
    Ok(*held)
}
fn main() {
    let m = Mutex::new(0);
    if let Err(e) = update(&m) { println!("{e}"); }
    println!("locked: {}", m.try_lock().is_err());
}
