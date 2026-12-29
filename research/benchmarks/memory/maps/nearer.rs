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
    let mut m: Map<i64> = Map::default();
    let mut x = 42i64;
    for _ in 0..2_000_000 {
        x = (x * 1103515245 + 12345) % 2147483648;
        *m.entry(x % 500_000).or_insert(0) += 1;
    }
    let found: i64 = (0..1_000_000).filter_map(|k| m.get(&k)).sum();
    println!("{} {found}", m.len());
}
