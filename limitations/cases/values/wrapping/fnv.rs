fn main() {
    let mut h: u64 = 14695981039346656037;
    for b in "a".bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(1099511628211);
    }
    println!("{h}");
}
