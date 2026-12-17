//! Maps: the entries in the order they were added, and an index by hash on top.

use super::memory::{drop_value, raw_free, raw_resize, raw_zeroed, value};
use super::output::die;
use super::text::{fogu_str_copy, fogu_str_drop, bytes, shown, Str};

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
    unsafe fn hash(&self, key: i64) -> u64 {
        if self.text {
            let mut h = 1469598103934665603u64;
            let mut s = key as *const u8;
            while *s != 0 {
                h = (h ^ u64::from(*s)).wrapping_mul(1099511628211);
                s = s.add(1);
            }
            return h;
        }
        let h = key as u64;
        let h = (h ^ (h >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^ (h >> 33)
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
    if m.text {
        fogu_str_drop(*m.keys.add(p) as Str);
    }
    let after = m.length as usize - p - 1;
    for column in [m.keys, m.values] {
        column.add(p).copy_from(column.add(p + 1), after);
    }
    m.length -= 1;
    m.rebuild(m.slots);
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
