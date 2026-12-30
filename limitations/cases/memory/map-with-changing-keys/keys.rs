use std::collections::HashMap;
fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut m = HashMap::new();
    for i in 0..n {
        m.insert(format!("key {i}"), format!("value {i}"));
        if i >= 100 { m.remove(&format!("key {}", i - 100)); }
    }
    println!("{}", m.len());
}
