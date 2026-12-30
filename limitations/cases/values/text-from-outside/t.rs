fn main() {
    let a = std::env::args_os().nth(1).unwrap();
    let s = a.to_string_lossy(); // or args(), which ends the program
    let n = s.chars().next().map_or(0, char::len_utf8);
    let all: String = s.chars().collect();
    println!("{} {} {} {}", s.chars().count() == all.chars().count(), s.is_empty() == (s == ""), s[..n].to_string() + &s[n..] == s, all == s);
}
