//! `fogu:sync`: what waits, waits in a channel without values, which has the lock, the queue and the
//! references. First come, first served: what is given back goes straight to the first one that waits.

use super::channel::{channel, fogu_chan_receive, fogu_chan_send, Waiter};
use super::number::overflow;
use super::output::die;
use super::task::{schedule, wake, Op};
use super::text::{bytes, Str};

#[no_mangle]
pub unsafe extern "C" fn fogu_sync_fail(message: Str) {
    die(bytes(message))
}

/// A new channel has `most` permits.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_start(h: i64, most: i64) {
    let c = channel(h);
    c.number = most;
    c.most = most;
}
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_size(h: i64) -> i64 {
    channel(h).most
}
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_count(h: i64) -> i64 {
    let c = channel(h);
    c.lock();
    let n = c.number;
    c.unlock();
    n
}

/// The channel is locked, and stays unlocked: until another task calls `wake` for this one.
unsafe fn wait_here(h: i64) {
    let c = channel(h);
    let mut op = Op::new();
    let mut w = Waiter::of(&raw mut op);
    c.receivers.add(&raw mut w);
    c.unlock();
    schedule();
}

/// Takes a permit. Without one, it waits, or gives 0 if `waits` is 0.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_take(h: i64, waits: i64) -> i64 {
    let c = channel(h);
    c.lock();
    if c.number > 0 {
        c.number -= 1;
    } else if waits != 0 {
        wait_here(h);
        return 1;
    } else {
        c.unlock();
        return 0;
    }
    c.unlock();
    1
}

/// Gives a permit back, unless it has all of them: then it gives 0.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_give(h: i64) -> i64 {
    let c = channel(h);
    c.lock();
    let done = if let Some(w) = c.receivers.take() {
        wake((*w).op, 0);
        true
    } else {
        let room = c.number < c.most;
        c.number += i64::from(room);
        room
    };
    c.unlock();
    done.into()
}

// A `sync.Worker` is a lock too: who calls it has it until the answer is there. When it is closed, `most` is 0.

/// The turn of a call, in the order in which they came; 0 if the worker is closed, also while this one waits.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_worker_begin(h: i64) -> i64 {
    let c = channel(h);
    c.lock();
    if c.most > 0 && c.number > 0 {
        c.number -= 1;
    } else if c.most > 0 {
        wait_here(h);
        c.lock();
    }
    let open = c.most > 0;
    c.unlock();
    open.into()
}

/// The call that runs ends as if nothing had happened; those that wait, and the next ones, get 0.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_worker_close(h: i64) {
    let c = channel(h);
    c.lock();
    c.most = 0;
    while let Some(w) = c.receivers.take() {
        wake((*w).op, 0);
    }
    c.unlock();
}

/// How many calls wait for their turn.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_worker_waiting(h: i64) -> i64 {
    let c = channel(h);
    c.lock();
    let n = c.receivers.len();
    c.unlock();
    n
}

/// Changes the number, which is never negative: then it gives 0. At zero, those that wait go on.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_add(h: i64, by: i64) -> i64 {
    let c = channel(h);
    c.lock();
    let next = c.number.checked_add(by).filter(|n| *n >= 0);
    c.number = next.unwrap_or(c.number);
    if next == Some(0) {
        while let Some(w) = c.receivers.take() {
            wake((*w).op, 0);
        }
    }
    c.unlock();
    next.is_some().into()
}

/// Until the number is zero.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_wait(h: i64) {
    let c = channel(h);
    c.lock();
    if c.number > 0 {
        wait_here(h);
    } else {
        c.unlock();
    }
}

/// Adds to the `int` that the channel holds, in a cell as every value that can be copied, and gives the new one.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_change(h: i64, by: i64) -> i64 {
    let value = fogu_chan_receive(h);
    let cell = value as *mut i64;
    let next = (*cell).checked_add(by);
    *cell = next.unwrap_or(*cell);
    fogu_chan_send(h, value);
    next.unwrap_or_else(|| overflow(std::ptr::null()))
}
