fn save(n: i32) -> Result<(), String> {
    if n == 0 { Err("record 0 was not saved".into()) } else { Ok(()) }
}
fn main() {
    // the usual form: the loop stops at the first error
    match (0..3).try_for_each(save) {
        Err(e) => println!("failed: {e}"),
        Ok(()) => println!("all saved"),
    }
}
