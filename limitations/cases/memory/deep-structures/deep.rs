#[allow(dead_code)]
struct Node { v: i64, kids: Vec<Node> }
fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut top = Node { v: 0, kids: vec![] };
    for i in 0..n { top = Node { v: i, kids: vec![top] }; }
    println!("{}", top.v);
}
