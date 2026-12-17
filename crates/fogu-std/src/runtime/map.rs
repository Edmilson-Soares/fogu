//! Maps: the entries in the order they were added, and an index by hash on top.

use super::memory::{drop_value, raw_free, raw_resize, raw_zeroed, value};
use super::output::die;
use super::text::{fogu_str_copy, fogu_str_drop, bytes, shown, Str};
use std::hash::{BuildHasher, RandomState};
use std::sync::OnceLock;

struct Map {
    length: i64,
    capacity: i64,
    keys: *mut i64,
    values: *mut i64,
    /// Position + 1; 0 is free.
    index: *mut i64,
    /// A power of two, or 0.
    slots: i64,
    /// The keys are text, copied by the map.
    text: bool,
    removed: i64,
}

impl Map {
    /// With a key that only this process knows: who chooses the names of a JSON or a CSV could
    /// otherwise choose names that fall in the same place, and each search would see them all.
    unsafe fn hash(&self, key: i64) -> u64 {
        static SEED: OnceLock<(RandomState, u64, u64)> = OnceLock::new();
        let &(ref text, a, b) = SEED.get_or_init(|| {
            let seed = RandomState::new();
            let (a, b) = (seed.hash_one(0u64), seed.hash_one(1u64));
            (seed, a, b | 1)
        });
        if self.text {
            return text.hash_one(bytes(key as Str));
        }
        // SipHash, which texts use, makes a map of numbers take twice the time
        let mix = |x: u64, y: u64| {
            let p = u128::from(x) * u128::from(y);
            p as u64 ^ (p >> 64) as u64
        };
        mix(mix(key as u64 ^ a, b) ^ b, a | 1)
    }

    unsafe fn same(&self, a: i64, b: i64) -> bool {
        if self.text { libc::strcmp(a as Str, b as Str) == 0 } else { a == b }
    }

    unsafe fn position(&self, key: i64) -> Option<usize> {
        if self.slots == 0 {
            return None;
        }
        let last = self.slots as u64 - 1;
        let mut i = self.hash(key) & last;
        loop {
            let p = *self.index.add(i as usize) - 1;
            if p < 0 {
                return None;
            }
            if self.same(*self.keys.add(p as usize), key) {
                return Some(p as usize);
            }
            i = (i + 1) & last;
        }
    }

    unsafe fn link(&mut self, p: i64) {
        let last = self.slots as u64 - 1;
        let mut i = self.hash(*self.keys.add(p as usize)) & last;
        while *self.index.add(i as usize) != 0 {
            i = (i + 1) & last;
        }
        *self.index.add(i as usize) = p + 1;
    }

    /// Takes the entry at `p` out of the index; those after it move one place back in the columns.
    unsafe fn unlink(&mut self, p: i64) {
        let last = self.slots as u64 - 1;
        let index = std::slice::from_raw_parts_mut(self.index, self.slots as usize);
        let mut free = self.hash(*self.keys.add(p as usize)) & last;
        while index[free as usize] != p + 1 {
            free = (free + 1) & last;
        }
        // a search stops at a free place: what had gone past this one comes back to it
        let mut i = free;
        loop {
            i = (i + 1) & last;
            let entry = index[i as usize];
            if entry == 0 {
                break;
            }
            let wanted = self.hash(*self.keys.add(entry as usize - 1)) & last;
            if i.wrapping_sub(wanted) & last >= i.wrapping_sub(free) & last {
                index[free as usize] = entry;
                free = i;
            }
        }
        index[free as usize] = 0;
        if p + 1 == self.length {
            return; // the last one: no other changes its position
        }
        for entry in index {
            *entry -= i64::from(*entry > p + 1);
        }
    }

    unsafe fn rebuild(&mut self, slots: i64) {
        raw_free(self.index);
        self.index = raw_zeroed(slots as usize * 8).cast();
        self.slots = slots;
        for p in 0..self.length {
            self.link(p);
        }
    }
}

unsafe fn map<'a>(h: i64) -> &'a mut Map {
    &mut *(h as *mut Map)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_map_new(text: i64) -> i64 {
    let m: *mut Map = value(size_of::<Map>()).cast();
    let none = std::ptr::null_mut();
    m.write(Map { length: 0, capacity: 0, keys: none, values: none, index: none, slots: 0, text: text != 0, removed: 0 });
    m as i64
}

/// The address of the value of the key, or 0.
#[no_mangle]
pub unsafe extern "C" fn fogu_map_find(h: i64, key: i64) -> i64 {
    let m = map(h);
    m.position(key).map_or(0, |p| m.values.add(p) as i64)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_map_at(h: i64, key: i64) -> i64 {
    let address = fogu_map_find(h, key);
    if address == 0 {
        if map(h).text {
            die([b"key '", shown(bytes(key as Str), 100), b"' not found"].concat());
        }
        die(format!("key {key} not found"));
    }
    address
}

/// The address of the value of the key, which is added if it is not there.
#[no_mangle]
pub unsafe extern "C" fn fogu_map_put(h: i64, key: i64) -> i64 {
    let m = map(h);
    if let Some(p) = m.position(key) {
        return m.values.add(p) as i64;
    }
    if m.length == m.capacity {
        m.capacity = if m.capacity > 0 { m.capacity * 2 } else { 4 };
        m.keys = raw_resize(m.keys, m.capacity as usize);
        m.values = raw_resize(m.values, m.capacity as usize);
    }
    let p = m.length;
    m.length += 1;
    *m.keys.add(p as usize) = if m.text { fogu_str_copy(key as Str) as i64 } else { key };
    *m.values.add(p as usize) = 0;
    if m.length * 2 >= m.slots {
        m.rebuild(if m.slots > 0 { m.slots * 2 } else { 8 });
    } else {
        m.link(p);
    }
    m.values.add(p as usize) as i64
}

/// Removes the key: the address of a copy of its value, or 0.
#[no_mangle]
pub unsafe extern "C" fn fogu_map_remove(h: i64, key: i64) -> i64 {
    let m = map(h);
    let Some(p) = m.position(key) else { return 0 };
    m.removed = *m.values.add(p);
    m.unlink(p as i64);
    if m.text {
        fogu_str_drop(*m.keys.add(p) as Str);
    }
    let after = m.length as usize - p - 1;
    for column in [m.keys, m.values] {
        column.add(p).copy_from(column.add(p + 1), after);
    }
    m.length -= 1;
    &raw mut m.removed as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_map_len(h: i64) -> i64 {
    map(h).length
}

unsafe fn entry(h: i64, i: i64) -> (&'static mut Map, usize) {
    let m = map(h);
    if i < 0 || i >= m.length {
        die("the map changed during iteration");
    }
    (m, i as usize)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_map_key_addr(h: i64, i: i64) -> i64 {
    let (m, i) = entry(h, i);
    m.keys.add(i) as i64
}
#[no_mangle]
pub unsafe extern "C" fn fogu_map_value_addr(h: i64, i: i64) -> i64 {
    let (m, i) = entry(h, i);
    m.values.add(i) as i64
}

/// The keys of a map of text and the places of the values, while no one changes it.
pub unsafe fn entries(h: i64) -> impl ExactSizeIterator<Item = (Str, *mut i64)> {
    let m = map(h);
    (0..m.length as usize).map(|i| unsafe { (*m.keys.add(i) as Str, m.values.add(i)) })
}

#[no_mangle]
pub unsafe extern "C" fn fogu_map_free(h: i64) {
    let m = map(h);
    if m.text {
        for p in 0..m.length as usize {
            fogu_str_drop(*m.keys.add(p) as Str);
        }
    }
    raw_free(m.keys);
    raw_free(m.values);
    raw_free(m.index);
    drop_value(h as *mut Map);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers and texts that the hash without a key (FNV-1a, and a product for numbers) put in the
    /// same place: with a key, they spread as any others.
    #[test]
    fn chosen_keys_spread() {
        unsafe fn longest(m: &Map, keys: &[i64]) -> usize {
            let mut places = std::collections::HashMap::new();
            keys.iter().for_each(|&k| *places.entry(m.hash(k) & 0xfff).or_insert(0) += 1);
            places.into_values().max().unwrap()
        }
        let old = |s: &str| s.bytes().fold(1469598103934665603u64, |h, b| (h ^ u64::from(b)).wrapping_mul(1099511628211));
        let names: Vec<_> = (0..).map(|i| format!("k{i}\0")).filter(|s| old(&s[..s.len() - 1]) & 0xfff == 0).take(1000).collect();
        let number = |i: &i64| {
            let h = *i as u64;
            let h = (h ^ (h >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
            (h ^ (h >> 33)) & 0xfff == 0
        };
        let numbers: Vec<_> = (0..).filter(number).take(1000).collect();
        let texts: Vec<_> = names.iter().map(|s| s.as_ptr() as i64).collect();
        unsafe {
            assert!(longest(map(fogu_map_new(1)), &texts) < 20);
            assert!(longest(map(fogu_map_new(0)), &numbers) < 20);
        }
    }

    /// Against a list: what is there, what is not, and the order, after many removals.
    #[test]
    fn removed_keys_leave_the_others() {
        unsafe {
            let h = fogu_map_new(0);
            let mut kept: Vec<i64> = Vec::new();
            let mut x = 1u64;
            for step in 0..20_000 {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let key = (x >> 33) as i64 % 300;
                if step / 1000 % 2 == 0 {
                    *(fogu_map_put(h, key) as *mut i64) = key * 2;
                    if !kept.contains(&key) {
                        kept.push(key);
                    }
                } else {
                    let removed = fogu_map_remove(h, key);
                    let at = kept.iter().position(|&k| k == key);
                    assert_eq!(removed != 0, at.is_some());
                    if let Some(at) = at {
                        assert_eq!(*(removed as *const i64), key * 2);
                        kept.remove(at);
                    }
                }
                if step % 37 == 0 {
                    let m = map(h);
                    assert_eq!(std::slice::from_raw_parts(m.keys, m.length as usize), kept);
                    for key in 0..300 {
                        let found = fogu_map_find(h, key);
                        assert_eq!(found != 0, kept.contains(&key));
                        assert!(found == 0 || *(found as *const i64) == key * 2);
                    }
                }
            }
        }
    }
}
