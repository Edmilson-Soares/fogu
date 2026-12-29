fn flush(lines: &mut Vec<String>) -> String {
    *lines = vec![lines[0].clone()];
    "two".to_string()
}
fn main() {
    let mut lines = vec!["one".to_string()];
    lines.push(flush(&mut lines));
    println!("[{}]", lines.join(","));
}
