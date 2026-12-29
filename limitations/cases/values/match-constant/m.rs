const RED: i64 = 1;
const GREEN: i64 = 2;
fn name(x: i64) -> &'static str {
    match x {
        RED => "red",
        GREEN => "green",
        _ => "other",
    }
}
fn main() {
    println!("{} {} {}", name(1), name(2), name(3));
}
