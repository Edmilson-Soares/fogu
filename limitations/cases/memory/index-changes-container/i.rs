fn swap(l: &mut Vec<Vec<i64>>) -> usize {
    l[0] = vec![7, 7, 7];
    2
}
fn main() {
    let mut l = vec![vec![1, 2, 3]];
    println!("{}", l[0][swap(&mut l)]);
}
