use std::collections::HashMap;

fn main() {
    let mut m: HashMap<i64, i64> = HashMap::new();
    let mut x = 42i64;
    for _ in 0..2_000_000 {
        x = (x * 1103515245 + 12345) % 2147483648;
        *m.entry(x % 500_000).or_insert(0) += 1;
    }
    let found: i64 = (0..1_000_000).filter_map(|k| m.get(&k)).sum();
    println!("{} {found}", m.len());
}
