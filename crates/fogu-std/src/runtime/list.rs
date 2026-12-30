//! Lists and arrays, with elements of 8 bytes.

use super::memory::{drop_value, raw_free, raw_resize, size, value};
use super::output::die_in;
use super::text::{bytes, Str};
use std::mem::offset_of;
use std::ptr::null_mut;

/// The generated code reads the three fields: see `__fogu_list_at` in `src/codegen/helpers.rs`.
#[repr(C)]
struct List {
    length: i64,
    capacity: i64,
    items: *mut i64,
}
const _: () = assert!(offset_of!(List, length) == 0 && offset_of!(List, capacity) == 8 && offset_of!(List, items) == 16);

unsafe fn reserve(l: *mut List, capacity: i64) {
    (*l).items = raw_resize((*l).items, size(capacity));
    (*l).capacity = capacity;
}

#[no_mangle]
pub unsafe extern "C" fn fogu_list_new(capacity: i64) -> i64 {
    let l: *mut List = value(size_of::<List>()).cast();
    l.write(List { length: 0, capacity: 0, items: null_mut() });
    if capacity > 0 {
        reserve(l, capacity);
    }
    l as i64
}

/// A new place at the end: its address.
#[no_mangle]
pub unsafe extern "C" fn fogu_list_grow(h: i64) -> i64 {
    let l = h as *mut List;
    if (*l).length == (*l).capacity {
        reserve(l, if (*l).capacity > 0 { (*l).capacity * 2 } else { 4 });
    }
    let place = (*l).items.add((*l).length as usize);
    (*l).length += 1;
    *place = 0;
    place as i64
}

#[cold]
fn out_of_bounds(i: i64, length: i64, place: Str) -> ! {
    die_in(place, format!("index {i} out of bounds (length {length})"))
}

/// Negative indices count from the end.
#[no_mangle]
pub unsafe extern "C" fn fogu_list_at(h: i64, i: i64, place: Str) -> i64 {
    let l = h as *const List;
    let length = (*l).length;
    let k = if i < 0 { i + length } else { i };
    if k as u64 >= length as u64 {
        out_of_bounds(i, length, place);
    }
    (*l).items.add(k as usize) as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_list_pop(h: i64, place: Str) -> i64 {
    let l = h as *mut List;
    if (*l).length == 0 {
        die_in(place, "pop from an empty list");
    }
    (*l).length -= 1;
    (*l).items.add((*l).length as usize) as i64
}

/// The memory of a list without elements, which is freed with it: `new`, if there is one.
pub unsafe fn block(h: i64, new: Option<*mut u8>) -> *mut u8 {
    let l = h as *mut List;
    if let Some(block) = new {
        (*l).items = block.cast();
    }
    (*l).items.cast()
}

/// The elements, while no one changes the list.
pub unsafe fn items<'a>(h: i64) -> &'a [i64] {
    let l = h as *const List;
    if (*l).length == 0 { &[] } else { std::slice::from_raw_parts((*l).items, (*l).length as usize) }
}

/// A new element at `i`, before those that are there.
pub unsafe fn insert(h: i64, i: usize, v: i64) {
    fogu_list_grow(h);
    let l = h as *mut List;
    let place = (*l).items.add(i);
    place.add(1).copy_from(place, (*l).length as usize - 1 - i);
    *place = v;
}

/// Takes the element at `i` out.
pub unsafe fn remove(h: i64, i: usize) -> i64 {
    let l = h as *mut List;
    (*l).length -= 1;
    let place = (*l).items.add(i);
    let v = *place;
    place.copy_from(place.add(1), (*l).length as usize - i);
    v
}

/// From this length on, numbers are put in order by their digits, and not by comparing them.
const BY_DIGITS: usize = 1024;

/// Orders keys whose order is that of an unsigned number, 11 bits at a time from the lowest. The digits that are the
/// same in all of them take no pass: small numbers take two or three.
fn by_digits(keys: &mut Vec<u64>) {
    const BITS: usize = 11;
    const PASSES: usize = 64usize.div_ceil(BITS);
    let digit = |key: u64, pass: usize| (key >> (pass * BITS)) as usize & ((1 << BITS) - 1);
    let mut counts = vec![[0usize; 1 << BITS]; PASSES];
    for &key in keys.iter() {
        for (pass, count) in counts.iter_mut().enumerate() {
            count[digit(key, pass)] += 1;
        }
    }
    let mut other = vec![0u64; keys.len()];
    for (pass, count) in counts.iter_mut().enumerate() {
        if count[digit(keys[0], pass)] == keys.len() {
            continue;
        }
        let mut before = 0;
        for c in count.iter_mut() {
            before += std::mem::replace(c, before);
        }
        for &key in keys.iter() {
            let place = &mut count[digit(key, pass)];
            other[*place] = key;
            *place += 1;
        }
        std::mem::swap(keys, &mut other);
    }
}

fn sort_numbers(all: &mut [i64], key: impl Fn(i64) -> u64, back: impl Fn(u64) -> i64) {
    if all.len() < BY_DIGITS || all.is_sorted_by_key(|v| key(*v)) {
        return all.sort_unstable_by_key(|v| key(*v));
    }
    let mut keys: Vec<u64> = all.iter().map(|v| key(*v)).collect();
    by_digits(&mut keys);
    all.iter_mut().zip(keys).for_each(|(v, key)| *v = back(key));
}

/// `kind`: 0 numbers with a sign, 1 without one, 2 floats, 3 text. Equal numbers and equal texts are the same, but for
/// 0.0 and -0.0, which keep their order, and so do the NaN, at the end. (The names of the prelude begin with `fogu_text_`.)
#[no_mangle]
pub unsafe extern "C" fn fogu_text_sort(h: i64, kind: i64) {
    let l = h as *mut List;
    if (*l).length < 2 {
        return;
    }
    let all = std::slice::from_raw_parts_mut((*l).items, (*l).length as usize);
    const SIGN: u64 = 1 << 63;
    match kind {
        0 => sort_numbers(all, |v| v as u64 ^ SIGN, |key| (key ^ SIGN) as i64),
        1 => sort_numbers(all, |v| v as u64, |key| key as i64),
        2 => {
            let float = |v: i64| f64::from_bits(v as u64);
            if all.iter().any(|v| float(*v) == 0.0 || float(*v).is_nan()) {
                all.sort_by(|a, b| float(*a).partial_cmp(&float(*b)).unwrap_or_else(|| float(*a).is_nan().cmp(&float(*b).is_nan())));
            } else {
                // the bits of a negative one go down as it goes up
                let key = |v: i64| if v < 0 { !(v as u64) } else { v as u64 | SIGN };
                sort_numbers(all, key, |key| if key & SIGN == 0 { !key as i64 } else { (key ^ SIGN) as i64 });
            }
        }
        _ => all.sort_by(|a, b| bytes(*a as Str).cmp(bytes(*b as Str))),
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_list_len(h: i64) -> i64 {
    (*(h as *const List)).length
}

#[no_mangle]
pub unsafe extern "C" fn fogu_list_free(h: i64) {
    let l = h as *mut List;
    raw_free((*l).items);
    drop_value(l);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against the sort of Rust, below and above the size where the digits are used.
    #[test]
    fn sorts_as_rust_does() {
        unsafe {
            let mut x = 7u64;
            let mut next = || {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                x ^ x >> 31
            };
            for n in [2usize, 3, 17, 1023, 1024, 5000] {
                for shape in 0..6 {
                    let values: Vec<i64> = (0..n)
                        .map(|i| match shape {
                            0 => next() as i64,
                            1 => (next() % 100) as i64 - 50,
                            2 => i as i64,
                            3 => 5,
                            4 => ((next() % 2001) as f64 / 8.0 - 125.0).to_bits() as i64,
                            _ => [f64::NAN, -0.0, 0.0, f64::INFINITY, f64::MIN_POSITIVE, -1e300, -f64::INFINITY, 3.5][next() as usize % 8].to_bits() as i64,
                        })
                        .collect();
                    for kind in 0..3 {
                        let h = fogu_list_new(0);
                        values.iter().for_each(|v| *(fogu_list_grow(h) as *mut i64) = *v);
                        fogu_text_sort(h, kind);
                        let mut wanted = values.clone();
                        match kind {
                            0 => wanted.sort(),
                            1 => wanted.sort_by_key(|v| *v as u64),
                            _ => {
                                let float = |v: &i64| f64::from_bits(*v as u64);
                                let (mut good, nan): (Vec<i64>, Vec<i64>) = values.iter().partition(|v| !float(v).is_nan());
                                good.sort_by(|a, b| float(a).partial_cmp(&float(b)).unwrap());
                                good.extend(nan);
                                wanted = good;
                            }
                        }
                        assert_eq!(items(h), wanted, "{n} values, shape {shape}, kind {kind}");
                        fogu_list_free(h);
                    }
                }
            }
        }
    }
}
