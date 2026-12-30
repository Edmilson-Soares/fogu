use std::fmt::Write;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// A hash as short as the one of Fôgu: a product of 128 bits, folded.
#[derive(Default)]
struct Folded(u64);
impl Hasher for Folded {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            self.write_u64(u64::from_le_bytes(word));
        }
    }
    fn write_u8(&mut self, n: u8) { self.write_u64(n.into()) }
    fn write_i64(&mut self, n: i64) { self.write_u64(n as u64) }
    fn write_u64(&mut self, n: u64) {
        let p = u128::from(self.0 ^ n ^ 0x9e37_79b9_7f4a_7c15) * 0xa076_1d64_78bd_642f;
        self.0 = p as u64 ^ (p >> 64) as u64;
    }
}
type Map<K> = HashMap<K, i64, BuildHasherDefault<Folded>>;

fn main() {
    let mut text = String::new();
    for i in 0..400_000i64 {
        write!(text, "word{} ", i * 7919 % 5000).unwrap();
    }
    let mut total = 0;
    for _ in 0..10 {
        let mut seen: Map<String> = Map::default();
        for w in text.split(' ') {
            if let Some(n) = seen.get_mut(w) { *n += 1 } else { seen.insert(w.to_string(), 1); }
        }
        total += seen.len() as i64 + seen["word42"];
    }
    println!("{total}");
}
