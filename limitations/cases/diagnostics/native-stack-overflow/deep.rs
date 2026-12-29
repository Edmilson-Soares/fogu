#[allow(unconditional_recursion)]
fn deep(n: i64) -> i64 { if n == -1 { 0 } else { deep(n + 1) + n % 7 * deep(n + 2) } }
fn main() {
    println!("before");
    println!("{}", deep(std::env::args().count() as i64));
}
