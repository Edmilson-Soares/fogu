//! Maps: the entries in the order they were added, and an index by hash on top.
//!
//! An entry that is removed leaves a hole in the columns, so that the others do not move each time. The holes go
//! when they are as many as the entries, or when the columns have to grow. The program does not see them: a
//! position is always that of an entry, and `Holes` finds it without changing the map, which several cores may read.

use super::memory::{drop_value, raw_free, raw_resize, raw_zeroed, value};
use super::output::{die, die_in, out_of_memory};
use super::text::{fogu_str_drop, bytes, shown, string, Str};
use std::ptr::null_mut;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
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

/// Up to this many places in use, a search goes through the keys: it takes less than a hash, and there is no index.
const SEARCHED: i64 = 8;

/// The entries of the index that are looked at together: half a line of the cache. With one at a time, about one search
/// in four needed a second look, which the processor did not expect.
const GROUP: usize = 8;
const LINE: usize = 64;
type Group = [u32; GROUP];

/// Which entries of the group are `wanted` in the bits of `mask`: bit `i` for entry `i`.
#[inline(always)]
fn matches(group: &Group, mask: u32, wanted: u32) -> u32 {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use std::arch::x86_64::*;
        let (mask, wanted) = (_mm_set1_epi32(mask as i32), _mm_set1_epi32(wanted as i32));
        let four = |i: usize| _mm_cmpeq_epi32(_mm_and_si128(_mm_loadu_si128(group.as_ptr().add(i * 4).cast()), mask), wanted);
        _mm_movemask_epi8(_mm_packs_epi16(_mm_packs_epi32(four(0), four(1)), _mm_setzero_si128())) as u32
    }
    #[cfg(not(target_arch = "x86_64"))]
    group.iter().enumerate().fold(0, |all, (i, entry)| all | u32::from(entry & mask == wanted) << i)
}

struct Map {
    /// The places of the columns that are in use, with the holes.
    length: i64,
    capacity: i64,
    /// The key and the value of each place, together: who finds one needs the other.
    places: *mut [i64; 2],
    /// At most half of it is in use. Position + 1 in the low bits, as many as `slots` needs, and bits of the hash above them (`tag`). 0 is free, and
    /// all the low bits (`last`) is an entry that was removed from a full group: a search does not stop there.
    index: *mut Group,
    /// The block of memory where `index` is, at a multiple of 64.
    block: *mut u8,
    /// How many entries of the index are of removed ones.
    gone: i64,
    /// A power of two, or 0 while the map never had more than `SEARCHED` places in use.
    slots: i64,
    /// The keys are text, copied by the map.
    text: bool,
    /// The keys are numbers from 0 that are close to each other: the entry of a key is at the place `key` of the
    /// index, and has only the position + 1. There is no hash, and one key can be as far as the index goes.
    direct: bool,
    removed: i64,
    /// The place that the last search found. `if m.has(k) { m[k] += 1 }` looks for the same key three times.
    near: AtomicUsize,
    holes: Option<Box<Holes>>,
    /// The first two of `seeds`.
    seed: [u64; 2],
}

/// Numbers that only this process knows: who chooses the names of a JSON or a CSV could otherwise choose names that
/// fall in the same place, and each search would see them all.
fn seeds() -> &'static [u64; 4] {
    static SEEDS: OnceLock<[u64; 4]> = OnceLock::new();
    SEEDS.get_or_init(|| {
        let seed = RandomState::new();
        [seed.hash_one(0u64), seed.hash_one(1u64) | 1, seed.hash_one(2u64) | 1, seed.hash_one(3u64)]
    })
}

impl Map {
    unsafe fn hash_of(&self, key: i64) -> u64 {
        if self.text { Text::new(key).hash(self) } else { Number(key).hash(self) }
    }

    /// The bits of an entry that have the position.
    #[inline(always)]
    fn last(&self) -> u32 {
        (self.slots - 1) as u32
    }

    /// The bits of the hash that an entry keeps: another key of the same group is seen to be another without reading
    /// it. The top ones, as the low ones chose the group.
    #[inline(always)]
    fn tag(&self, hash: u64) -> u32 {
        (hash >> 32) as u32 & !self.last()
    }

    #[inline(always)]
    fn group(&self, hash: u64) -> usize {
        hash as usize & self.groups()
    }

    /// One less than the groups.
    #[inline(always)]
    fn groups(&self) -> usize {
        self.slots as usize / GROUP - 1
    }

    unsafe fn key(&self, p: usize) -> i64 {
        (*self.places.add(p))[0]
    }

    unsafe fn value(&self, p: usize) -> *mut i64 {
        self.places.add(p).cast::<i64>().add(1)
    }

    unsafe fn position(&self, key: i64) -> Option<usize> {
        match if self.text { find(self, &Text::new(key)) } else { find_number(self, key) } {
            0 => None,
            address => Some((address as usize - self.places as usize) / size_of::<[i64; 2]>()),
        }
    }

    #[inline(never)]
    unsafe fn scan<K: Key>(&self, key: &K) -> Option<usize> {
        let found = (0..self.length as usize).find(|&p| !self.is_dead(p) && key.is(self.key(p)));
        if let Some(p) = found {
            self.near.store(p, Relaxed);
        }
        found
    }

    /// Few instructions: the processor begins the next searches while this one waits for the memory.
    #[inline(always)]
    unsafe fn look<K: Key>(&self, key: &K) -> Option<usize> {
        if self.slots == 0 {
            return self.scan(key);
        }
        let last = self.last();
        let hash = key.hash(self);
        let tag = self.tag(hash);
        let mut at = self.group(hash);
        loop {
            let group = &*self.index.add(at);
            let mut found = matches(group, !last, tag);
            while found != 0 {
                let p = (group[found.trailing_zeros() as usize] & last) as usize;
                // a free one and a removed one may have the tag 0
                if p != 0 && p != last as usize && key.is(self.key(p - 1)) {
                    self.near.store(p - 1, Relaxed);
                    return Some(p - 1);
                }
                found &= found - 1;
            }
            if matches(group, !0, 0) != 0 {
                return None;
            }
            at = (at + 1) & self.groups();
        }
    }

    /// Of a key below `slots`, when the index is `direct`.
    #[inline(always)]
    unsafe fn direct_entry(&self, key: i64) -> *mut u32 {
        self.index.cast::<u32>().add(key as usize)
    }

    unsafe fn link(&mut self, p: i64) {
        if self.direct {
            *self.direct_entry(self.key(p as usize)) = (p + 1) as u32;
            return;
        }
        let last = self.last();
        let hash = self.hash_of(self.key(p as usize));
        let mut at = self.group(hash);
        loop {
            let group = &mut *self.index.add(at);
            let free = matches(group, !0, 0) | matches(group, !0, last);
            if free != 0 {
                let entry = &mut group[free.trailing_zeros() as usize];
                self.gone -= i64::from(*entry == last);
                *entry = (p + 1) as u32 | self.tag(hash);
                return;
            }
            at = (at + 1) & self.groups();
        }
    }

    /// Takes the entry at `p` out of the index.
    unsafe fn unlink(&mut self, p: i64) {
        if self.slots == 0 {
            return;
        }
        if self.direct {
            *self.direct_entry(self.key(p as usize)) = 0;
            return;
        }
        let last = self.last();
        let mut at = self.group(self.hash_of(self.key(p as usize)));
        loop {
            let group = &mut *self.index.add(at);
            let found = matches(group, last, (p + 1) as u32);
            if found != 0 {
                // what did not fit in a full group is in the next ones
                let full = matches(group, !0, 0) == 0;
                group[found.trailing_zeros() as usize] = if full { last } else { 0 };
                self.gone += i64::from(full);
                return;
            }
            at = (at + 1) & self.groups();
        }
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
        let mut moved = vec![0u64; self.length as usize + 1];
        let mut to = 0;
        for p in 0..self.length as usize {
            if !holes.dead[p] {
                *self.places.add(to) = *self.places.add(p);
                to += 1;
                moved[p + 1] = to as u64;
            }
        }
        self.length = to as i64;
        if self.length * 8 < self.capacity && self.capacity > 16 {
            self.capacity = (self.length * 2).max(4);
            self.places = raw_resize(self.places, self.capacity as usize);
            return self.rebuild(((self.capacity * 2) as u64).next_power_of_two() as i64);
        }
        if self.slots == 0 {
            return;
        }
        if self.gone > 0 || self.direct {
            return self.rebuild(self.slots);
        }
        let last = self.last();
        for group in std::slice::from_raw_parts_mut(self.index, self.groups() + 1) {
            for entry in group {
                *entry = moved[(*entry & last) as usize] as u32 | *entry & !last;
            }
        }
    }

    /// An index of `slots` places, or of fewer if the keys allow a direct one.
    unsafe fn rebuild(&mut self, slots: i64) {
        let mut slots = slots.max(SEARCHED * 4);
        let used = (0..self.length as usize).filter(|p| !self.is_dead(*p));
        // a key below 0 is a very large one here
        let largest = if self.text { u64::MAX } else { used.map(|p| self.key(p) as u64).max().unwrap_or(0) };
        self.direct = largest < slots as u64;
        if self.direct {
            slots = (largest + 1).next_power_of_two().max(SEARCHED as u64 * 4) as i64;
        }
        if slots > 1 << 32 {
            out_of_memory();
        }
        raw_free(self.block);
        self.block = raw_zeroed(slots as usize * 4 + LINE);
        self.index = self.block.add(self.block.align_offset(LINE)).cast();
        self.gone = 0;
        self.slots = slots;
        for p in 0..self.length {
            if !self.is_dead(p as usize) {
                self.link(p);
            }
        }
    }
}

#[inline(always)]
fn mix(x: u64, y: u64) -> u64 {
    let p = u128::from(x) * u128::from(y);
    p as u64 ^ (p >> 64) as u64
}

/// What is looked for.
trait Key {
    unsafe fn hash(&self, m: &Map) -> u64;
    /// Is it this one, of the map?
    unsafe fn is(&self, key: i64) -> bool;
}

struct Number(i64);
impl Key for Number {
    #[inline(always)]
    unsafe fn hash(&self, m: &Map) -> u64 {
        mix(self.0 as u64 ^ m.seed[0], m.seed[1])
    }
    #[inline(always)]
    unsafe fn is(&self, key: i64) -> bool {
        self.0 == key
    }
}

/// The first 16 bytes, with zeros after the end, and all of them. The keys of a map have 16 bytes or more (`own`), also
/// the short ones: most keys are compared as two numbers.
struct Text<'a> {
    first: [u64; 2],
    all: &'a [u8],
}
const FIRST: usize = 16;

impl Text<'_> {
    #[inline(always)]
    unsafe fn new(key: i64) -> Self {
        #[cfg(target_arch = "x86_64")]
        if let Some((first, n)) = short(key as *const u8) {
            return Text { first, all: std::slice::from_raw_parts(key as *const u8, n) };
        }
        let all = bytes(key as Str);
        Text { first: start(all), all }
    }

    /// A copy for the map.
    unsafe fn own(&self) -> i64 {
        if self.all.len() >= FIRST {
            return string([self.all]) as i64;
        }
        let key: *mut [u64; 2] = value(FIRST).cast();
        key.write_unaligned(self.first.map(u64::to_le));
        key as i64
    }
}

/// The first 16 bytes and the length of a text of fewer than that. All of them are read at once, with what comes after the
/// end in the same page: the length and the jump that depends on it took as long as the search itself.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn short(text: *const u8) -> Option<([u64; 2], usize)> {
    use std::arch::x86_64::*;
    static KEPT: [u8; 32] = {
        let mut kept = [0; 32];
        let mut i = 0;
        while i < 16 {
            kept[i] = 0xff;
            i += 1;
        }
        kept
    };
    const PAGE: usize = 4096;
    if text as usize % PAGE > PAGE - FIRST {
        return None;
    }
    let read: __m128i;
    // Not a read of Rust, which could not go past the end. Memory is there or not by whole pages.
    std::arch::asm!("movdqu {}, [{}]", out(xmm_reg) read, in(reg) text, options(pure, readonly, nostack, preserves_flags));
    let ends = _mm_movemask_epi8(_mm_cmpeq_epi8(read, _mm_setzero_si128())) as u32;
    if ends == 0 {
        return None;
    }
    let n = ends.trailing_zeros() as usize;
    let first = _mm_and_si128(read, _mm_loadu_si128(KEPT.as_ptr().add(FIRST - n).cast()));
    Some((std::mem::transmute::<__m128i, [u64; 2]>(first), n))
}

/// The first 16 bytes of a text, with zeros where it has fewer.
#[inline(always)]
fn start(s: &[u8]) -> [u64; 2] {
    let word = |at: usize| u64::from_le_bytes(s[at..at + 8].try_into().unwrap());
    let half = |at: usize| u64::from(u32::from_le_bytes(s[at..at + 4].try_into().unwrap()));
    match s.len() {
        n if n >= FIRST => [word(0), word(8)],
        8 => [word(0), 0],
        n @ 9.. => [word(0), word(n - 8) >> (8 * (FIRST - n))],
        n @ 4.. => [half(0) | half(n - 4) << (8 * (n - 4)), 0],
        n => [s.iter().rev().fold(0, |all, b| all << 8 | u64::from(*b)) & !(!0 << (8 * n)), 0],
    }
}

impl Key for Text<'_> {
    /// 16 bytes at a time, each half with a number that is not known outside. SipHash took half of the time of a program
    /// that counts words.
    #[inline(always)]
    unsafe fn hash(&self, _: &Map) -> u64 {
        let (seed, n) = (seeds(), self.all.len());
        let mut hash = mix(self.first[0] ^ seed[1], self.first[1] ^ seed[3] ^ n as u64);
        if n > FIRST {
            let mut rest = &self.all[FIRST..];
            while rest.len() > FIRST {
                let [x, y] = start(rest);
                hash = mix(x ^ seed[1], y ^ seed[3] ^ hash);
                rest = &rest[FIRST..];
            }
            let [x, y] = start(rest);
            hash = mix(mix(x ^ seed[1], y ^ seed[3] ^ hash) ^ seed[0], seed[2]);
        }
        hash
    }

    #[inline(always)]
    unsafe fn is(&self, key: i64) -> bool {
        let first = (key as *const [u64; 2]).read_unaligned().map(u64::from_le);
        first == self.first && (self.all.len() < FIRST || libc::strcmp((key as Str).add(FIRST), self.all.as_ptr().add(FIRST).cast()) == 0)
    }
}

unsafe fn map<'a>(h: i64) -> &'a mut Map {
    &mut *(h as *mut Map)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_map_new(text: i64) -> i64 {
    let m: *mut Map = value(size_of::<Map>()).cast();
    let seed = [seeds()[0], seeds()[1]];
    m.write(Map { length: 0, capacity: 0, places: null_mut(), index: null_mut(), block: null_mut(), gone: 0, slots: 0, text: text != 0, direct: false, removed: 0, near: AtomicUsize::new(0), holes: None, seed });
    m as i64
}

/// The address of the value of the key, or 0.
#[no_mangle]
pub unsafe extern "C" fn fogu_map_find(h: i64, key: i64) -> i64 {
    let m = map(h);
    if m.text { find(m, &Text::new(key)) } else { find_number(m, key) }
}

// A function for each kind of key: the one of numbers has no call inside, and needs no registers to be kept.
#[inline(always)]
unsafe fn find<K: Key>(m: &Map, key: &K) -> i64 {
    m.look(key).map_or(0, |p| m.value(p) as i64)
}
#[inline(never)]
unsafe fn find_number(m: &Map, key: i64) -> i64 {
    if m.direct {
        if key as u64 >= m.slots as u64 {
            return 0;
        }
        let p = *m.direct_entry(key) as usize;
        if p == 0 {
            return 0;
        }
        m.near.store(p - 1, Relaxed);
        return m.value(p - 1) as i64;
    }
    find(m, &Number(key))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_map_at(h: i64, key: i64, place: Str) -> i64 {
    let m = map(h);
    match find_again(m, key) {
        0 => missing(m.text, key, place),
        address => address,
    }
}

/// For `m[key]`, which often comes after a search of the same key.
#[inline(always)]
unsafe fn find_again(m: &Map, key: i64) -> i64 {
    // several cores may read the map: what is here is only where to look first
    let near = m.near.load(Relaxed);
    let near = Some(near).filter(|p| *p < m.length as usize && !m.is_dead(*p));
    if m.text {
        let key = Text::new(key);
        return match near.filter(|p| key.is(m.key(*p))) {
            Some(p) => m.value(p) as i64,
            None => find(m, &key),
        };
    }
    match near.filter(|p| m.key(*p) == key) {
        Some(p) => m.value(p) as i64,
        None => find_number(m, key),
    }
}

#[cold]
unsafe fn missing(text: bool, key: i64, place: Str) -> ! {
    if text {
        die_in(place, [b"key '", shown(bytes(key as Str), 100), b"' not found"].concat());
    }
    die_in(place, format!("key {key} not found"));
}

/// The address of the value of the key, which is added if it is not there.
#[no_mangle]
pub unsafe extern "C" fn fogu_map_put(h: i64, key: i64) -> i64 {
    let m = map(h);
    match find_again(m, key) {
        0 => add(m, key),
        address => address,
    }
}

#[inline(never)]
unsafe fn add(m: &mut Map, key: i64) -> i64 {
    if m.length == m.capacity {
        m.close();
        // with little room after closing the holes, the next one would come too soon
        if m.length * 4 >= m.capacity * 3 {
            m.capacity = if m.capacity > 0 { m.capacity * 2 } else { 4 };
            m.places = raw_resize(m.places, m.capacity as usize);
        }
    }
    let p = m.length;
    m.length += 1;
    *m.places.add(p as usize) = [if m.text { Text::new(key).own() } else { key }, 0];
    m.near.store(p as usize, Relaxed);
    if let Some(holes) = &mut m.holes {
        holes.change(p as usize, 1);
    }
    if m.slots == 0 && m.length <= SEARCHED {
        // no index yet
    } else if m.direct {
        if (key as u64) < m.slots as u64 {
            m.link(p);
        } else {
            m.rebuild((m.length as u64 * 2).next_power_of_two().max(m.slots as u64) as i64);
        }
    } else if (m.length + m.gone) * 2 >= m.slots {
        m.rebuild(if m.length * 4 >= m.slots { m.slots * 2 } else { m.slots });
    } else {
        m.link(p);
    }
    m.value(p as usize) as i64
}

/// Removes the key: the address of a copy of its value, or 0.
#[no_mangle]
pub unsafe extern "C" fn fogu_map_remove(h: i64, key: i64) -> i64 {
    let m = map(h);
    let Some(p) = m.position(key) else { return 0 };
    m.removed = *m.value(p);
    m.unlink(p as i64);
    if m.text {
        fogu_str_drop(m.key(p) as Str);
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
    m.places.add(i) as i64
}
#[no_mangle]
pub unsafe extern "C" fn fogu_map_value_addr(h: i64, i: i64) -> i64 {
    let (m, i) = entry(h, i);
    m.value(i) as i64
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
        Some(unsafe { (m.key(place) as Str, m.value(place)) })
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
            fogu_str_drop(m.key(p) as Str);
        }
    }
    drop(m.holes.take());
    raw_free(m.places);
    raw_free(m.block);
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
            keys.iter().for_each(|&k| *places.entry(m.hash_of(k) & 0xfff).or_insert(0) += 1);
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

    /// Keys that are close to each other, and then others that are not: the index changes its kind with entries inside.
    #[test]
    fn close_keys_and_far_ones() {
        let far = [-1, i64::MIN, i64::MAX, 1 << 31, 1 << 32, 70_000];
        for others in 0..=far.len() {
            unsafe {
                let h = fogu_map_new(0);
                let mut all = std::collections::BTreeMap::new();
                for key in (0..500).rev().chain(far[..others].iter().copied()).chain(500..3000) {
                    assert_eq!(fogu_map_find(h, key), 0);
                    *(fogu_map_put(h, key) as *mut i64) = key ^ 5;
                    all.insert(key, key ^ 5);
                    if key % 7 == 3 {
                        // going down, the first ones are not there yet
                        let near = if key < 500 { key + 3 } else { key - 3 };
                        let removed = fogu_map_remove(h, near) as *const i64;
                        assert_eq!((!removed.is_null()).then(|| *removed), all.remove(&near));
                        assert_eq!(fogu_map_remove(h, near), 0);
                    }
                }
                assert_eq!(map(h).direct, others == 0);
                assert_eq!(fogu_map_len(h), all.len() as i64);
                for key in (-10..3100).chain(far) {
                    let found = fogu_map_find(h, key) as *const i64;
                    assert_eq!((!found.is_null()).then(|| *found), all.get(&key).copied(), "{key}, {others} others");
                }
                fogu_map_free(h);
            }
        }
    }

    /// Of every length, and at every distance from the end of a page: read at once or not, it is the same key.
    #[test]
    fn short_texts() {
        let mut page = vec![b'~'; 3 * 4096];
        let from = page.as_ptr().align_offset(4096) + 4096;
        for n in 0..40 {
            for at in from - 45..from + 3 {
                for (i, b) in page[at..at + n].iter_mut().enumerate() {
                    *b = b'a' + i as u8 % 26;
                }
                page[at + n] = 0;
                let mut whole: Vec<u8> = (0..n).map(|i| b'a' + i as u8 % 26).collect();
                let found = unsafe { Text::new(page.as_ptr().add(at) as i64) };
                assert_eq!(found.all, whole);
                whole.resize(n.max(16), 0);
                let word = |i: usize| u64::from_le_bytes(whole[i..i + 8].try_into().unwrap());
                assert_eq!(found.first, [word(0), word(8)]);
                page[at..=at + n].fill(b'~');
            }
        }
    }

    /// Few keys, around the size where the index begins, against a list: each step looks at all of them.
    #[test]
    fn small_maps() {
        unsafe {
            for limit in [3u64, 8, 9, 12] {
                let names: Vec<_> = (0..limit).map(|i| std::ffi::CString::new(if i == 0 { String::new() } else { format!("k{i}") }).unwrap()).collect();
                let (h, t) = (fogu_map_new(0), fogu_map_new(1));
                let mut kept: Vec<i64> = Vec::new();
                let mut x = limit;
                for _ in 0..5_000 {
                    x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    let key = ((x >> 33) % limit) as i64;
                    let name = names[key as usize].as_ptr() as i64;
                    let at = kept.iter().position(|&k| k == key);
                    if x >> 63 == 0 {
                        *(fogu_map_put(h, key) as *mut i64) = key;
                        *(fogu_map_put(t, name) as *mut i64) = key;
                        if at.is_none() {
                            kept.push(key);
                        }
                    } else {
                        assert_eq!(fogu_map_remove(h, key) != 0, at.is_some());
                        assert_eq!(fogu_map_remove(t, name) != 0, at.is_some());
                        at.map(|at| kept.remove(at));
                    }
                    for m in [h, t] {
                        assert_eq!(fogu_map_len(m), kept.len() as i64);
                        for (i, key) in kept.iter().enumerate() {
                            assert_eq!(*(fogu_map_value_addr(m, i as i64) as *const i64), *key);
                        }
                    }
                    for key in 0..limit as i64 {
                        assert_eq!(fogu_map_find(h, key) != 0, kept.contains(&key));
                        assert_eq!(fogu_map_find(t, names[key as usize].as_ptr() as i64) != 0, kept.contains(&key));
                    }
                }
                // places without an entry count too: 8 keys may come to have an index
                assert!(limit > 3 || map(h).slots == 0);
                assert!(limit < 9 || map(h).slots > 0);
                fogu_map_free(h);
                fogu_map_free(t);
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
