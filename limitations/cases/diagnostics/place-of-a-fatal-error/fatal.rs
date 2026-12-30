// overflow is checked also with -O, as in Fogu
use std::collections::HashMap;
fn main() {
    let what = std::env::args().nth(1).unwrap();
    let n = what.len();
    let l = [1, 2, 3];
    let m = HashMap::from([("a", 1)]);
    match what.as_str() {
        "overflow" => println!("{}", (i64::MAX - 7).strict_add(n as i64)),
        "zero" => println!("{}", n / (n - 4)),
        "index" => println!("{}", l[n]),
        "key" => println!("{}", m[what.as_str()]),
        "text" => println!("{}", what.parse::<i64>().unwrap()),
        _ => {}
    }
}
