fn main() {
    let l = [1, 2, 3];
    let i: usize = std::env::args().count() + 2;
    println!("{}", l[i]);
}
