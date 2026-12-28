//! Lists and arrays, with elements of 8 bytes.

use super::memory::{drop_value, raw_free, raw_resize, value};
use super::output::die;
use std::ptr::null_mut;

/// The generated code reads the three fields: see `__fogu_list_at` in `src/codegen/helpers.rs`.
#[repr(C)]
struct List {
    length: i64,
    capacity: i64,
    items: *mut i64,
}

unsafe fn reserve(l: *mut List, capacity: i64) {
    (*l).items = raw_resize((*l).items, capacity as usize);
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
fn out_of_bounds(i: i64, length: i64) -> ! {
    die(format!("index {i} out of bounds (length {length})"))
}

/// Negative indices count from the end.
#[no_mangle]
pub unsafe extern "C" fn fogu_list_at(h: i64, i: i64) -> i64 {
    let l = h as *const List;
    let length = (*l).length;
    let k = if i < 0 { i + length } else { i };
    if k as u64 >= length as u64 {
        out_of_bounds(i, length);
    }
    (*l).items.add(k as usize) as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_list_pop(h: i64) -> i64 {
    let l = h as *mut List;
    if (*l).length == 0 {
        die("pop from an empty list");
    }
    (*l).length -= 1;
    (*l).items.add((*l).length as usize) as i64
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
