//! Channels and `select`. The values travel as 8 bytes; 0 is the `nil` of a closed channel.

use super::handle::handle;
use super::memory::{drop_value, raw, raw_free, raw_zeroed, value};
use super::output::{die, Stream};
use super::task::{add_timer, nothing_ready, remove_timer, schedule, several, wake, Op, Timer};
use super::text::{bytes, Str};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::ptr::null_mut;
#[cfg(not(fogu_tsan))]
use std::sync::atomic::fence;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::*};
use std::sync::Mutex;

/// In the queue of a channel, from the stack of the task or the `select` that waits.
pub struct Waiter {
    pub op: *mut Op,
    pub index: i64,
    value: i64,
    queued: bool,
    /// It waits for nothing else: it is not in a `select`.
    only: bool,
    prior: *mut Waiter,
    next: *mut Waiter,
}

impl Waiter {
    const NONE: Waiter = Waiter { op: null_mut(), index: 0, value: 0, queued: false, only: false, prior: null_mut(), next: null_mut() };

    pub fn of(op: *mut Op) -> Waiter {
        Waiter { op, ..Waiter::NONE }
    }
}

/// Those who wait, in order. Many tasks may wait for one channel: nothing here goes through them all.
pub struct Queue {
    first: *mut Waiter,
    last: *mut Waiter,
}

impl Queue {
    pub const EMPTY: Queue = Queue { first: null_mut(), last: null_mut() };

    pub unsafe fn add(&mut self, w: *mut Waiter) {
        (*w).queued = true;
        (*w).prior = self.last;
        (*w).next = null_mut();
        if self.last.is_null() {
            self.first = w;
        } else {
            (*self.last).next = w;
        }
        self.last = w;
    }

    /// It may have left already, with `take`.
    pub unsafe fn remove(&mut self, w: *mut Waiter) {
        if !(*w).queued {
            return;
        }
        (*w).queued = false;
        if (*w).prior.is_null() {
            self.first = (*w).next;
        } else {
            (*(*w).prior).next = (*w).next;
        }
        if (*w).next.is_null() {
            self.last = (*w).prior;
        } else {
            (*(*w).next).prior = (*w).prior;
        }
    }

    pub unsafe fn len(&self) -> i64 {
        let (mut n, mut w) = (0, self.first);
        while !w.is_null() {
            n += 1;
            w = (*w).next;
        }
        n
    }

    /// The first one that still waits; the caller has to wake it.
    pub unsafe fn take(&mut self) -> Option<*mut Waiter> {
        while !self.first.is_null() {
            let w = self.first;
            self.remove(w);
            if Op::claim((*w).op) {
                return Some(w);
            }
        }
        None
    }
}

/// While several cores run, who uses a channel or the handle of a task has this. Nobody waits, or ends a
/// program, for long with it.
pub struct Busy(AtomicBool);

impl Busy {
    pub const NEW: Busy = Busy(AtomicBool::new(false));

    pub fn lock(&self) {
        let mut tries = 0u32;
        while several() && self.0.swap(true, Acquire) {
            tries += 1;
            if tries % 128 == 0 {
                std::thread::yield_now();
            }
            std::hint::spin_loop();
        }
    }

    pub fn unlock(&self) {
        if several() {
            self.0.store(false, Release);
        }
    }
}

pub struct Channel {
    items: *mut i64,
    capacity: i64,
    first: i64,
    count: i64,
    references: AtomicI64,
    /// For the rest.
    busy: Busy,
    closed: bool,
    pub receivers: Queue,
    senders: Queue,
    /// For `fogu:sync`: how many permits are left, or how many tasks a group waits for, and how many permits there are.
    pub number: i64,
    pub most: i64,
}

impl Channel {
    pub fn lock(&self) {
        self.busy.lock();
    }

    pub fn unlock(&self) {
        self.busy.unlock();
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

pub unsafe fn channel<'a>(h: i64) -> &'a mut Channel {
    &mut *(h as *mut Channel)
}

fn closed() -> ! {
    die("send on a closed channel")
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_new(capacity: i64) -> i64 {
    if !(0..=1 << 24).contains(&capacity) {
        die("invalid channel capacity");
    }
    let c: *mut Channel = value(size_of::<Channel>()).cast();
    let items = if capacity > 0 { raw(capacity as usize * 8).cast() } else { null_mut() };
    c.write(Channel { items, capacity, first: 0, count: 0, references: AtomicI64::new(1), busy: Busy::NEW, closed: false, receivers: Queue::EMPTY, senders: Queue::EMPTY, number: 0, most: 0 });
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
        // what the other cores did with it is before its end
        #[cfg(not(fogu_tsan))]
        fence(Acquire);
        // The race detector does not follow fences. This read is enough here: with several cores the counter only
        // changes by `fetch_add(Release)`, so the zero that was just written belongs to the release sequence of each
        // of them, and nobody changes it after. The read can only see that zero, and so it comes after them all.
        #[cfg(fogu_tsan)]
        references.load(Acquire);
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
    let ch = channel(c);
    // with the lock, so that a task that starts to wait to send sees this reference, or this sees the task
    ch.lock();
    let left = count(&ch.references, -1);
    let stuck = if left > 0 { stuck(c) } else { Vec::new() };
    ch.unlock();
    report(stuck);
    i64::from(left == 0)
}

/// `main` is leaving what it has: who still waits then ends with the program, and is not told.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// Has `main` ended?
pub fn leaving() -> bool {
    LEAVING.load(Relaxed)
}

#[no_mangle]
pub extern "C" fn fogu_main_leaves() {
    LEAVING.store(true, Relaxed);
}

/// With the lock: where the tasks that wait to send for ever were launched. All the references to the channel are of
/// tasks that wait to send to it, and for nothing else: nobody is left to receive, or to close it.
/// It looks at a few tasks, so that a channel where thousands wait costs the same.
unsafe fn stuck(h: i64) -> Vec<Str> {
    const MOST: i64 = 64;
    let c = channel(h);
    let references = c.references.load(Relaxed);
    if c.senders.first.is_null() || references > MOST || c.closed || LEAVING.load(Relaxed) {
        return Vec::new();
    }
    let (mut places, mut found, mut w) = (Vec::new(), 0, c.senders.first);
    while !w.is_null() && places.len() < MOST as usize {
        if (*w).only {
            // and the one that `<-` has while it waits
            let (place, launched) = Op::launched_with((*w).op, h);
            found += launched + 1;
            places.push(place);
        }
        w = (*w).next;
    }
    if found == references { places } else { Vec::new() }
}

/// Once for each place.
unsafe fn report(places: Vec<Str>) {
    static TOLD: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());
    for place in places.into_iter().filter(|p| !p.is_null()) {
        if TOLD.lock().unwrap_or_else(|e| e.into_inner()).insert(place as usize) {
            let text = b": it sends to a channel that no other task has, and nobody can receive the value\n";
            Stream::Error.write([b"fogu: the task launched at ", bytes(place), b" waits for ever", &text[..]].concat());
        }
    }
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

unsafe fn try_send(h: i64, v: i64) -> bool {
    let c = channel(h);
    if c.closed {
        closed();
    }
    if let Some(w) = c.receivers.take() {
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
        if let Some(w) = c.senders.take() {
            c.push((*w).value);
            wake((*w).op, (*w).index);
        }
        return Some(v);
    }
    if let Some(w) = c.senders.take() {
        let v = (*w).value;
        wake((*w).op, (*w).index);
        return Some(v);
    }
    c.closed.then_some(0)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_send(h: i64, v: i64) {
    channel(h).lock();
    if try_send(h, v) {
        return channel(h).unlock();
    }
    let mut op = Op::new();
    let op = &raw mut op;
    let mut w = Waiter { op, value: v, only: true, ..Waiter::NONE };
    channel(h).senders.add(&raw mut w);
    let stuck = stuck(h);
    channel(h).unlock();
    report(stuck);
    schedule();
    if (*op).closed {
        closed();
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_receive(h: i64) -> i64 {
    channel(h).lock();
    if let Some(v) = try_receive(h) {
        channel(h).unlock();
        return v;
    }
    let mut op = Op::new();
    let op = &raw mut op;
    let mut w = Waiter::of(op);
    channel(h).receivers.add(&raw mut w);
    channel(h).unlock();
    schedule();
    (*op).received
}

#[no_mangle]
pub unsafe extern "C" fn fogu_chan_close(h: i64) {
    let c = channel(h);
    c.lock();
    if c.closed {
        return c.unlock();
    }
    c.closed = true;
    while let Some(w) = c.receivers.take() {
        wake((*w).op, (*w).index);
    }
    while let Some(w) = c.senders.take() {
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
    /// The end of a task. The case itself receives the result: here it stays where it is.
    Task,
}

struct Case {
    kind: Kind,
    /// Or the handle.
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
#[no_mangle]
pub unsafe extern "C" fn fogu_select_task(s: i64, i: i64, t: i64) {
    set_case(s, i, Kind::Task, t, 0);
}

/// What a `select` waits for, always in the same order, so that two of them never wait for each other.
unsafe fn locked(h: i64, count: i64) -> Vec<*const Busy> {
    if !several() {
        return Vec::new();
    }
    let busy = |c: *mut Case| match (*c).kind {
        Kind::Receive | Kind::Send => Some(&raw const channel((*c).channel).busy),
        Kind::Task => Some(&raw const handle((*c).channel).busy),
        Kind::Timeout => None,
    };
    let mut all: Vec<*const Busy> = (0..count).filter_map(|i| busy(case(h, i))).collect();
    all.sort_unstable();
    all.dedup();
    all.iter().for_each(|b| (**b).lock());
    all
}

unsafe fn unlock(all: Vec<*const Busy>) {
    all.iter().for_each(|b| (**b).unlock());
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
            Kind::Task => handle((*c).channel).ended(),
        };
        if done {
            unlock(channels);
            return i;
        }
    }
    if has_default != 0 {
        unlock(channels);
        nothing_ready();
        return -1;
    }
    let mut op = Op::new();
    let op = &raw mut op;
    for i in 0..count {
        let c = case(h, i);
        (*c).waiter = Waiter { op, index: i, value: (*c).value, ..Waiter::NONE };
        match (*c).kind {
            Kind::Receive => channel((*c).channel).receivers.add(&raw mut (*c).waiter),
            Kind::Send => channel((*c).channel).senders.add(&raw mut (*c).waiter),
            Kind::Task => handle((*c).channel).owner.add(&raw mut (*c).waiter),
            Kind::Timeout => add_timer(&raw mut (*c).timer, (*c).value, op, i),
        }
    }
    unlock(channels);
    schedule();
    let channels = locked(h, count);
    for i in 0..count {
        let c = case(h, i);
        match (*c).kind {
            Kind::Receive => channel((*c).channel).receivers.remove(&raw mut (*c).waiter),
            Kind::Send => channel((*c).channel).senders.remove(&raw mut (*c).waiter),
            Kind::Task => handle((*c).channel).owner.remove(&raw mut (*c).waiter),
            Kind::Timeout => remove_timer(&raw mut (*c).timer),
        }
    }
    unlock(channels);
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
