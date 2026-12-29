struct Account { total: usize, name: String }
impl Account {
    fn add(&mut self, n: usize) { self.total += n; }
    fn count(&mut self) { self.add(self.name.len()); }
}
fn main() {
    let mut a = Account { total: 0, name: "abc".to_string() };
    a.count();
    println!("{}", a.total);

    let mut l = vec![vec![1], vec![2]];
    let r = &l[0];
    if l.len() > 5 { println!("{}", r.len()); } else { l.push(vec![3]); }
    println!("{}", l.len());

    let t = vec![1, 2, 3];
    let w = if t.len() > 1 { let k = t; k } else { vec![0] };
    println!("{}", w.len());
}
