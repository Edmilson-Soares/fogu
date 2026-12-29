use std::collections::HashMap;
fn main() {
    let a: Vec<i64> = std::env::args().skip(1).map(|a| a.parse().unwrap()).collect();
    let mut m = HashMap::new();
    for i in 0..a[0] {
        m.insert(i, i);
    }
    let mut sum = 0i64;
    for _ in 0..a[1] {
        for (_, v) in std::hint::black_box(&m) {
            sum += v;
        }
    }
    println!("{sum}");
}
