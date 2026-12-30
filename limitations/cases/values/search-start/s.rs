use std::hint::black_box;
fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let text = "abcdefgh".repeat(n / 8);
    let found = (0..n / 4).filter(|_| black_box(&text).contains(black_box("abc"))).count();
    println!("{found}");
}
