struct Node { v: i64, next: Option<Box<Node>> }
struct Stack { head: Option<Box<Node>> }
impl Stack {
    fn push(&mut self, v: i64) {
        let next = self.head.take();
        self.head = Some(Box::new(Node { v, next }));
    }
}
fn main() {
    let mut s = Stack { head: None };
    for i in 0..3 { s.push(i); }
    let mut first = s.head.take();
    println!("{}", first.as_ref().unwrap().v);
    while let Some(mut n) = first { first = n.next.take(); }
}
