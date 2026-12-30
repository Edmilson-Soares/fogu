fn main() {
    let mut items = [("b", 1.2), ("a", 1.9), ("c", 1.5), ("d", 1.1)];
    items.sort_by(|x: &(&str, f64), y| x.1.total_cmp(&y.1));
    println!("{}", items.map(|i| i.0).join(" "));
}
