//! Channels and `select`. The values travel as 8 bytes; 0 is the `nil` of a closed channel.

use super::memory::{drop_value, raw, raw_free, raw_zeroed, value};
use super::output::die;
use super::task::{add_timer, give_up, remove_timer, several, wait, wake, Op, Timer};
use super::text::Str;
use std::cell::Cell;
use std::ptr::null_mut;
use std::sync::atomic::{fence, AtomicBool, AtomicI64, Ordering::*};

/// In the queue of a channel, from the stack of the task or the `select` that waits.
pub(super) struct Waiter {
    pub op: *mut Op,
    pub index: i64,
    pub value: i64,
    pub next: *mut Waiter,
}

impl Waiter {
    pub const NONE: Waiter = Waiter { op: null_mut(), index: 0, value: 0, next: null_mut() };
}

pub(super) struct Channel {
    items: *mut i64,
    capacity: i64,
    first: i64,
    count: i64,
    references: AtomicI64,
    /// While several cores run, who uses the rest has this. Nobody waits, or ends a program, for long with it.
    busy: AtomicBool,
    pub closed: bool,
    pub receivers: *mut Waiter,
    senders: *mut Waiter,
    /// What `fogu:sync` counts with it: permits, or tasks that are not done.
    pub number: i64,
    /// The largest one, if what waits gives it back.
    pub most: i64,
}

impl Channel {
    pub fn lock(&self) {
        let mut tries = 0u32;
        while several() && self.busy.swap(true, Acquire) {
            tries += 1;
            if tries % 128 == 0 {
                std::thread::yield_now();
            }
            std::hint::spin_loop();
        }
    }

    pub fn unlock(&self) {
        if several() {
            self.busy.store(false, Release);
        }
    }

    unsafe fn push(&mut self, v: i64) {
        *self.items.add(((self.first + self.count) % self.capacity) as usize) = v;
        self.count += 1;
    }

    unsafe fn pop(&mut self) -> i64 {
        let v = *self.items.add(self.first as usize);
        self.first = (self.first + 1) % self.capacity;
        self.count -= 1;
        v
    }
}

pub(super) unsafe fn channel<'a>(h: i64) -> &'a mut Channel {
    &mut *(h as *mut Channel)
}

fn closed() -> ! {
    die("send on a closed channel")
}

/// The first one that still waits; the caller has to wake it.
pub(super) unsafe fn take(queue: *mut *mut Waiter) -> Option<*mut Waiter> {
    while !(*queue).is_null() {
        let w = *queue;
        *queue = (*w).next;
        if Op::claim((*w).op) {
            return Some(w);
        }
    }
    None
}

pub(super) unsafe fn add(mut queue: *mut *mut Waiter, w: *mut Waiter) {
    (*w).next = null_mut();
    while !(*queue).is_null() {
        queue = &raw mut (**queue).next;
    }
    *queue = w;
}

pub(super) unsafe fn remove(mut queue: *mut *mut Waiter, w: *mut Waiter) {
    while !(*queue).is_null() {
        if *queue == w {
            *queue = (*w).next;
            return;
        }
        queue = &raw mut (**queue).next;
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_new(capacity: i64) -> i64 {
    if !(0..=1 << 24).contains(&capacity) {
        die("invalid channel capacity");
    }
    let c: *mut Channel = value(size_of::<Channel>()).cast();
    let items = if capacity > 0 { raw(capacity as usize * 8).cast() } else { null_mut() };
    c.write(Channel { items, capacity, first: 0, count: 0, references: AtomicI64::new(1), busy: AtomicBool::new(false), closed: false, receivers: null_mut(), senders: null_mut(), number: 0, most: 0 });
    c as i64
}

/// Changes a number of references, and gives the new one.
fn count(references: &AtomicI64, by: i64) -> i64 {
    if !several() {
        let n = references.load(Relaxed) + by;
        references.store(n, Relaxed);
        return n;
    }
    let n = references.fetch_add(by, Release) + by;
    if n == 0 {
        fence(Acquire); // what the other cores did with it is before its end
    }
    n
}

/// The references to a function that is a value.
#[no_mangle]
pub unsafe extern "C" fn fogu_count(at: i64, by: i64) -> i64 {
    count(&*(at as *const AtomicI64), by)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_retain(c: i64) -> i64 {
    if c != 0 {
        count(&channel(c).references, 1);
    }
    c
}

/// 1 if it was the last reference: the caller frees what was left in the channel.
#[no_mangle]
pub unsafe extern "C" fn fogu_chan_release(c: i64) -> i64 {
    if c == 0 {
        return 0;
    }
    i64::from(count(&channel(c).references, -1) == 0)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_drain(h: i64) -> i64 {
    let c = channel(h);
    if c.count > 0 { c.pop() } else { 0 }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_free(h: i64) {
    raw_free(channel(h).items);
    drop_value(h as *mut Channel);
}

/// The channel is open.
unsafe fn try_send(h: i64, v: i64) -> bool {
    let c = channel(h);
    if let Some(w) = take(&raw mut c.receivers) {
        (*(*w).op).received = v;
        wake((*w).op, (*w).index);
        return true;
    }
    if c.count < c.capacity {
        c.push(v);
        return true;
    }
    false
}

unsafe fn try_receive(h: i64) -> Option<i64> {
    let c = channel(h);
    if c.count > 0 {
        let v = c.pop();
        if let Some(w) = take(&raw mut c.senders) {
            c.push((*w).value);
            wake((*w).op, (*w).index);
        }
        return Some(v);
    }
    if let Some(w) = take(&raw mut c.senders) {
        let v = (*w).value;
        wake((*w).op, (*w).index);
        return Some(v);
    }
    c.closed.then_some(0)
}

pub(super) enum Sent {
    Yes,
    Closed,
    /// Nobody will ever receive it (`task::wait`).
    Stuck,
}

pub(super) unsafe fn send(h: i64, v: i64) -> Sent {
    let c = channel(h);
    c.lock();
    if c.closed {
        c.unlock();
        return Sent::Closed;
    }
    if try_send(h, v) {
        c.unlock();
        return Sent::Yes;
    }
    let mut op = Op::new();
    let op = &raw mut op;
    let mut w = Waiter { op, value: v, ..Waiter::NONE };
    add(&raw mut c.senders, &raw mut w);
    c.unlock();
    if !wait(op) {
        c.lock();
        remove(&raw mut c.senders, &raw mut w);
        c.unlock();
        return Sent::Stuck;
    }
    if (*op).closed { Sent::Closed } else { Sent::Yes }
}

/// `None` if nobody will ever send (`task::wait`).
pub(super) unsafe fn receive(h: i64) -> Option<i64> {
    let c = channel(h);
    c.lock();
    if let Some(v) = try_receive(h) {
        c.unlock();
        return Some(v);
    }
    let mut op = Op::new();
    let op = &raw mut op;
    let mut w = Waiter { op, ..Waiter::NONE };
    add(&raw mut c.receivers, &raw mut w);
    c.unlock();
    if !wait(op) {
        c.lock();
        remove(&raw mut c.receivers, &raw mut w);
        c.unlock();
        return None;
    }
    Some((*op).received)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_send(h: i64, v: i64) {
    match send(h, v) {
        Sent::Yes => {}
        Sent::Closed => closed(),
        Sent::Stuck => give_up(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_receive(h: i64) -> i64 {
    receive(h).unwrap_or_else(|| give_up())
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_close(h: i64) {
    let c = channel(h);
    c.lock();
    if c.closed {
        return c.unlock();
    }
    c.closed = true;
    while let Some(w) = take(&raw mut c.receivers) {
        wake((*w).op, (*w).index);
    }
    while let Some(w) = take(&raw mut c.senders) {
        (*(*w).op).closed = true;
        wake((*w).op, (*w).index);
    }
    c.unlock();
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_len(h: i64) -> i64 {
    let c = channel(h);
    c.lock();
    let count = c.count;
    c.unlock();
    count
}

// ---- select: the cases are added in order, and then it waits ----

enum Kind {
    Receive,
    Send,
    /// Nanoseconds.
    Timeout,
}

struct Case {
    kind: Kind,
    channel: i64,
    value: i64,
    waiter: Waiter,
    timer: Timer,
}

struct Select {
    count: i64,
    received: i64,
}

unsafe fn case(h: i64, i: i64) -> *mut Case {
    (h as *mut Select).add(1).cast::<Case>().add(i as usize)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_select_new(count: i64) -> i64 {
    let size = size_of::<Select>() + count as usize * size_of::<Case>();
    let s: *mut Select = raw_zeroed(size).cast();
    (*s).count = count;
    s as i64
}

unsafe fn set_case(s: i64, i: i64, kind: Kind, channel: i64, value: i64) {
    case(s, i).write(Case { kind, channel, value, waiter: Waiter::NONE, timer: Timer::NONE });
}
#[no_mangle]
pub unsafe extern "C" fn fogu_select_receive(s: i64, i: i64, c: i64) {
    set_case(s, i, Kind::Receive, c, 0);
}
#[no_mangle]
pub unsafe extern "C" fn fogu_select_send(s: i64, i: i64, c: i64, v: i64) {
    set_case(s, i, Kind::Send, c, v);
}
#[no_mangle]
pub unsafe extern "C" fn fogu_select_timeout(s: i64, i: i64, ns: i64) {
    set_case(s, i, Kind::Timeout, 0, ns);
}

/// The channels of a `select`, always in the same order, so that two of them never wait for each other.
unsafe fn locked(h: i64, count: i64) -> Vec<i64> {
    if !several() {
        return Vec::new();
    }
    let mut all: Vec<i64> = (0..count).map(|i| (*case(h, i)).channel).filter(|c| *c != 0).collect();
    all.sort_unstable();
    all.dedup();
    all.iter().for_each(|c| channel(*c).lock());
    all
}

unsafe fn unlock(all: Vec<i64>) {
    all.iter().for_each(|c| channel(*c).unlock());
}

/// The index of the case that went ahead, or -1 for `default`.
#[no_mangle]
pub unsafe extern "C" fn fogu_select_wait(h: i64, has_default: i64) -> i64 {
    let s = h as *mut Select;
    let count = (*s).count;
    let channels = locked(h, count);
    // sending to a closed channel is an error even if another case is ready
    for i in 0..count {
        let c = case(h, i);
        if matches!((*c).kind, Kind::Send) && channel((*c).channel).closed {
            unlock(channels);
            closed();
        }
    }
    // the first case to try rotates: a closed channel, always ready, does not starve the others
    thread_local! { static TURN: Cell<u64> = const { Cell::new(0) }; }
    let first = TURN.get();
    TURN.set(first.wrapping_add(1));
    for k in 0..count as u64 {
        let i = (first.wrapping_add(k) % count as u64) as i64;
        let c = case(h, i);
        let done = match (*c).kind {
            Kind::Receive => match try_receive((*c).channel) {
                Some(v) => {
                    (*s).received = v;
                    true
                }
                None => false,
            },
            Kind::Send => try_send((*c).channel, (*c).value),
            Kind::Timeout => (*c).value <= 0,
        };
        if done {
            unlock(channels);
            return i;
        }
    }
    if has_default != 0 {
        unlock(channels);
        return -1;
    }
    let mut op = Op::new();
    let op = &raw mut op;
    for i in 0..count {
        let c = case(h, i);
        (*c).waiter = Waiter { op, index: i, value: (*c).value, next: null_mut() };
        match (*c).kind {
            Kind::Receive => add(&raw mut channel((*c).channel).receivers, &raw mut (*c).waiter),
            Kind::Send => add(&raw mut channel((*c).channel).senders, &raw mut (*c).waiter),
            Kind::Timeout => add_timer(&raw mut (*c).timer, (*c).value, op, i),
        }
    }
    unlock(channels);
    let chosen = wait(op);
    let channels = locked(h, count);
    for i in 0..count {
        let c = case(h, i);
        match (*c).kind {
            Kind::Receive => remove(&raw mut channel((*c).channel).receivers, &raw mut (*c).waiter),
            Kind::Send => remove(&raw mut channel((*c).channel).senders, &raw mut (*c).waiter),
            Kind::Timeout => remove_timer(&raw mut (*c).timer),
        }
    }
    unlock(channels);
    if !chosen {
        give_up();
    }
    if (*op).closed {
        closed();
    }
    (*s).received = (*op).received;
    (*op).chosen
}

#[no_mangle]
pub unsafe extern "C" fn fogu_select_received(s: i64) -> i64 {
    (*(s as *const Select)).received
}
#[no_mangle]
pub unsafe extern "C" fn fogu_select_free(s: i64) {
    raw_free(s as *mut Select);
}

// text channels: the same value, seen as a pointer
#[no_mangle]
pub unsafe extern "C" fn fogu_chan_send_s(c: i64, v: Str) {
    fogu_chan_send(c, v as i64);
}
#[no_mangle]
pub unsafe extern "C" fn fogu_chan_receive_s(c: i64) -> Str {
    fogu_chan_receive(c) as Str
}
#[no_mangle]
pub unsafe extern "C" fn fogu_chan_drain_s(c: i64) -> Str {
    fogu_chan_drain(c) as Str
}
#[no_mangle]
pub unsafe extern "C" fn fogu_select_send_s(s: i64, i: i64, c: i64, v: Str) {
    fogu_select_send(s, i, c, v as i64);
}
#[no_mangle]
pub unsafe extern "C" fn fogu_select_received_s(s: i64) -> Str {
    fogu_select_received(s) as Str
}
