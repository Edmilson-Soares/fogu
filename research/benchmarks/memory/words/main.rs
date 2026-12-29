use std::collections::HashMap;
use std::fmt::Write;

fn main() {
    let mut text = String::new();
    for i in 0..400_000i64 {
        write!(text, "word{} ", i * 7919 % 5000).unwrap();
    }
    let mut total = 0;
    for _ in 0..10 {
        let mut seen: HashMap<String, i64> = HashMap::new();
        for w in text.split(' ') {
            if let Some(n) = seen.get_mut(w) { *n += 1 } else { seen.insert(w.to_string(), 1); }
        }
        total += seen.len() as i64 + seen["word42"];
    }
    println!("{total}");
}
