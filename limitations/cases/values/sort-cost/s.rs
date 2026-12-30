fn main() {
    let mut x = 1i64;
    let l: Vec<i64> = (0..2000000).map(|_| { x = (x * 1103515245 + 12345) % 2147483648; x }).collect();
    let mut s = std::hint::black_box(&l).clone();
    s.sort();
    println!("{} {} {}", s[0], s[1000000], s[1999999]);
}
