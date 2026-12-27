//! Maps: the entries in the order they were added, and an index by hash on top.
//!
//! An entry that is removed leaves a hole in the columns, so that the others do not move each time. The holes go
//! when they are as many as the entries, or when the columns have to grow. The program does not see them: a
//! position is always that of an entry, and `Holes` finds it without changing the map, which several cores may read.

use super::memory::{drop_value, raw_free, raw_resize, raw_zeroed, value};
use super::output::die;
use super::text::{fogu_str_copy, fogu_str_drop, bytes, shown, Str};
use std::hash::{BuildHasher, RandomState};
use std::sync::OnceLock;

/// Which places of the columns have no entry, and how many entries there are up to each one (a Fenwick tree).
struct Holes {
    count: usize,
    dead: Vec<bool>,
    /// `tree[i]`: the entries in the `i & -i` places that end at `i`, from 1.
    tree: Vec<u32>,
}

impl Holes {
    /// For `capacity` places, of which the first `used` have an entry.
    fn new(used: usize, capacity: usize) -> Holes {
        let mut tree: Vec<u32> = (0..=capacity).map(|i| u32::from(i > 0 && i <= used)).collect();
        for i in 1..=capacity {
            let above = i + (i & i.wrapping_neg());
            if above <= capacity {
                tree[above] += tree[i];
            }
        }
        Holes { count: 0, dead: vec![false; capacity], tree }
    }

    fn change(&mut self, place: usize, by: i32) {
        let mut i = place + 1;
        while i < self.tree.len() {
            self.tree[i] = self.tree[i].wrapping_add_signed(by);
            i += i & i.wrapping_neg();
        }
    }

    /// The place of the entry that has `n` others before it.
    fn place(&self, n: usize) -> usize {
        let (mut at, mut left) = (0, n as u32);
        let mut step = (self.tree.len() - 1).checked_ilog2().map_or(0, |b| 1 << b);
        while step > 0 {
            if at + step < self.tree.len() && self.tree[at + step] <= left {
                at += step;
                left -= self.tree[at];
            }
            step /= 2;
        }
        at
    }
}

struct Map {
    /// The places of the columns that are in use, with the holes.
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
    holes: Option<Box<Holes>>,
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

    /// Takes the entry at `p` out of the index.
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
    }

    fn entries(&self) -> i64 {
        self.length - self.holes.as_ref().map_or(0, |h| h.count as i64)
    }

    fn is_dead(&self, p: usize) -> bool {
        self.holes.as_ref().is_some_and(|h| h.dead[p])
    }

    /// Closes the holes: the columns have only entries, in the same order. A map that was much larger gives its
    /// memory back, or each closing would go through all of it again.
    unsafe fn close(&mut self) {
        let Some(holes) = self.holes.take() else { return };
        let mut moved = vec![0i64; self.length as usize + 1];
        let mut to = 0;
        for p in 0..self.length as usize {
            if !holes.dead[p] {
                *self.keys.add(to) = *self.keys.add(p);
                *self.values.add(to) = *self.values.add(p);
                to += 1;
                moved[p + 1] = to as i64;
            }
        }
        self.length = to as i64;
        if self.length * 8 < self.capacity && self.capacity > 16 {
            self.capacity = (self.length * 2).max(4);
            self.keys = raw_resize(self.keys, self.capacity as usize);
            self.values = raw_resize(self.values, self.capacity as usize);
            return self.rebuild(((self.capacity * 2) as u64).next_power_of_two() as i64);
        }
        for entry in std::slice::from_raw_parts_mut(self.index, self.slots as usize) {
            *entry = moved[*entry as usize];
        }
    }

    unsafe fn rebuild(&mut self, slots: i64) {
        raw_free(self.index);
        self.index = raw_zeroed(slots as usize * 8).cast();
        self.slots = slots;
        for p in (0..self.length).filter(|p| !self.is_dead(*p as usize)).collect::<Vec<_>>() {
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
    m.write(Map { length: 0, capacity: 0, keys: none, values: none, index: none, slots: 0, text: text != 0, removed: 0, holes: None });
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
        m.close();
        // with little room after closing the holes, the next one would come too soon
        if m.length * 4 >= m.capacity * 3 {
            m.capacity = if m.capacity > 0 { m.capacity * 2 } else { 4 };
            m.keys = raw_resize(m.keys, m.capacity as usize);
            m.values = raw_resize(m.values, m.capacity as usize);
        }
    }
    let p = m.length;
    m.length += 1;
    *m.keys.add(p as usize) = if m.text { fogu_str_copy(key as Str) as i64 } else { key };
    *m.values.add(p as usize) = 0;
    if let Some(holes) = &mut m.holes {
        holes.change(p as usize, 1);
    }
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
    if p as i64 + 1 == m.length && m.holes.is_none() {
        m.length -= 1;
    } else {
        let (used, capacity) = (m.length as usize, m.capacity as usize);
        let holes = m.holes.get_or_insert_with(|| Box::new(Holes::new(used, capacity)));
        holes.dead[p] = true;
        holes.count += 1;
        holes.change(p, -1);
        if holes.count * 2 > used {
            m.close();
        }
    }
    &raw mut m.removed as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_map_len(h: i64) -> i64 {
    map(h).entries()
}

unsafe fn entry(h: i64, i: i64) -> (&'static mut Map, usize) {
    let m = map(h);
    if i < 0 || i >= m.entries() {
        die("the map changed during iteration");
    }
    let place = m.holes.as_ref().map_or(i as usize, |holes| holes.place(i as usize));
    (m, place)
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

/// The keys of a map of text and the places of the values, while no one changes it. Without the holes.
pub unsafe fn entries(h: i64) -> Entries {
    let m = map(h);
    Entries { map: h, at: 0, left: m.entries() as usize }
}

pub struct Entries {
    map: i64,
    at: usize,
    left: usize,
}

impl Iterator for Entries {
    type Item = (Str, *mut i64);

    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 {
            return None;
        }
        let m = unsafe { map(self.map) };
        while m.is_dead(self.at) {
            self.at += 1;
        }
        let place = self.at;
        self.at += 1;
        self.left -= 1;
        Some(unsafe { (*m.keys.add(place) as Str, m.values.add(place)) })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl ExactSizeIterator for Entries {}

#[no_mangle]
pub unsafe extern "C" fn fogu_map_free(h: i64) {
    let m = map(h);
    if m.text {
        for p in (0..m.length as usize).filter(|p| !m.is_dead(*p)) {
            fogu_str_drop(*m.keys.add(p) as Str);
        }
    }
    drop(m.holes.take());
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
                    assert_eq!(fogu_map_len(h), kept.len() as i64);
                    for (i, key) in kept.iter().enumerate() {
                        assert_eq!(*(fogu_map_key_addr(h, i as i64) as *const i64), *key);
                        assert_eq!(*(fogu_map_value_addr(h, i as i64) as *const i64), key * 2);
                    }
                    for key in 0..300 {
                        let found = fogu_map_find(h, key);
                        assert_eq!(found != 0, kept.contains(&key));
                        assert!(found == 0 || *(found as *const i64) == key * 2);
                    }
                }
            }
        }
    }

    /// Emptied from the first, from the last and from both, and used again: with each removal going through the
    /// others this would take many minutes. The memory follows the size.
    #[test]
    fn a_large_map_is_emptied() {
        const N: i64 = 200_000;
        unsafe {
            let h = fogu_map_new(0);
            for round in 0..3 {
                for key in 0..N {
                    *(fogu_map_put(h, key) as *mut i64) = key;
                }
                for n in 0..N - 10 {
                    let key = [n, N - 1 - n, if n % 2 == 0 { n / 2 } else { N - 1 - n / 2 }][round];
                    assert_eq!(*(fogu_map_remove(h, key) as *const i64), key);
                }
                assert_eq!(fogu_map_len(h), 10);
                // few entries, where there were many: also without going through all the places each time
                for n in 0..N {
                    fogu_map_put(h, -1 - n);
                    fogu_map_remove(h, -1 - n);
                    fogu_map_put(h, N + n);
                    assert!(fogu_map_remove(h, N + n - 5) != 0 || n < 5);
                }
                while fogu_map_len(h) > 0 {
                    fogu_map_remove(h, *(fogu_map_key_addr(h, 0) as *const i64));
                }
            }
            assert!(map(h).capacity < 1000 && map(h).slots < 4000, "{} {}", map(h).capacity, map(h).slots);
            fogu_map_free(h);
        }
    }

    /// The keys that are text are freed once each.
    #[test]
    fn keys_that_are_text() {
        unsafe {
            let live = || (*crate::runtime::task::core()).live;
            let before = live();
            let h = fogu_map_new(1);
            let names: Vec<_> = (0..500).map(|i| std::ffi::CString::new(format!("name {i}")).unwrap()).collect();
            for n in &names {
                fogu_map_put(h, n.as_ptr() as i64);
            }
            for n in names.iter().step_by(3) {
                assert!(fogu_map_remove(h, n.as_ptr() as i64) != 0);
            }
            let left: Vec<_> = names.iter().enumerate().filter(|(i, _)| i % 3 != 0).map(|(_, n)| n.as_bytes()).collect();
            assert_eq!(fogu_map_len(h), left.len() as i64);
            let seen: Vec<_> = entries(h).map(|(key, _)| bytes(key).to_vec()).collect();
            assert_eq!(entries(h).len(), left.len());
            assert_eq!(seen, left);
            for (i, n) in left.iter().enumerate() {
                assert_eq!(bytes(*(fogu_map_key_addr(h, i as i64) as *const Str)), *n);
            }
            fogu_map_free(h);
            assert_eq!(live(), before);
        }
    }
}
