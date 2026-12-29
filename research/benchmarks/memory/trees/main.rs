struct Node { left: Option<Box<Node>>, right: Option<Box<Node>> }

fn make(depth: i64) -> Node {
    if depth == 0 { return Node { left: None, right: None }; }
    Node { left: Some(Box::new(make(depth - 1))), right: Some(Box::new(make(depth - 1))) }
}

fn count(n: &Node) -> i64 {
    1 + n.left.as_ref().map_or(0, |l| count(l)) + n.right.as_ref().map_or(0, |r| count(r))
}

fn main() {
    let mut t = 0;
    for _ in 0..40 {
        let n = make(16);
        t += count(&n);
    }
    println!("{t}");
}
