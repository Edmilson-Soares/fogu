extern "C" { fn no_such_function(x: i32) -> i32; }
fn main() { println!("{}", unsafe { no_such_function(1) }); }
