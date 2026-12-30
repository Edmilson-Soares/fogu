fn main() {
    let mut l: Vec<i64> = Vec::new();
    let mut x = 42i64;
    for _ in 0..3_000_000 {
        x = (x * 1103515245 + 12345) % 2147483648;
        l.push(x);
    }
    l.sort_unstable();
    let sum: i64 = l.iter().step_by(1000).sum();
    println!("{sum} {}", l[0]);
}
