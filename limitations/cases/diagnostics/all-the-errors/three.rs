fn one(x: i64) -> i64 { x + missing_one }
fn two(x: i64) -> i64 { x + missing_two }
fn three<T: std::ops::Add<Output = T>>(x: T) -> T { x + missing_three }
fn main() { println!("{}", one(1) + two(2)); }
