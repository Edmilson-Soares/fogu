//! The result of a task, for who launched it with `const t = fg f()`.
//!
//! Two sides use the block of a handle: the task, which ends, and its owner, which receives, abandons or
//! discards. Each one leaves it once, and the second to leave does what is left to do. So each error is
//! reported at most once, and each result is freed exactly once.

use super::channel::{Busy, Queue, Waiter};
use super::memory::{drop_value, value};
use super::output::Stream;
use super::task::{schedule, wake, Op};
use super::text::{bytes, fogu_err_set, fogu_str_drop, Str};
use std::collections::BTreeMap;
use std::ptr::null;
use std::sync::{Mutex, MutexGuard, TryLockError};

/// The handles in `Completed` with an error, in the order that their tasks ended: a program that ends in the
/// middle, by `exit` or a fatal error, has not reached the end of the scope that would report them.
static PENDING: Mutex<(u64, BTreeMap<u64, i64>)> = Mutex::new((0, BTreeMap::new()));

fn pending() -> MutexGuard<'static, (u64, BTreeMap<u64, i64>)> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// In one piece: other cores may be writing too.
unsafe fn report(t: &Handle) {
    Stream::Error.write([b"error in ", bytes(t.origin), b": ", bytes(t.error), b"\n"].concat());
}

/// The program ends here: the errors of the tasks that ended and that nobody received. Another core has the lock only
/// for a moment; it is not waited for without end, because a fatal error may be inside it.
pub fn report_pending() {
    let mut tries = 0;
    let mut all = loop {
        match PENDING.try_lock() {
            Ok(all) => break all,
            Err(TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(TryLockError::WouldBlock) if tries == 100 => return,
            Err(TryLockError::WouldBlock) => {}
        }
        tries += 1;
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    for h in std::mem::take(&mut all.1).into_values() {
        // who frees the handle takes it out first, and learns there that it was reported
        unsafe { report(handle(h)) };
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Running,
    /// It ended, and the owner still has the handle.
    Completed,
    /// It runs, and nobody will receive it.
    Abandoned,
    /// The same, and its error is not reported: `const _ = fg f()`.
    Discarded,
}

#[repr(C)]
pub struct Handle {
    /// The compiler writes and reads it here, at the address of the handle: it is not in the stack of the task.
    value: i64,
    error: Str,
    state: State,
    /// Frees what is in `value`, given its address.
    free: Option<extern "C" fn(i64)>,
    /// The function and the place of the `fg`; a constant of the program.
    origin: Str,
    /// For `state` and `owner`.
    pub busy: Busy,
    /// The owner, while it waits. In a `select`, once for each case with this handle.
    pub owner: Queue,
    /// Its number in `PENDING`, or 0.
    pending: u64,
}

pub unsafe fn handle<'a>(h: i64) -> &'a mut Handle {
    &mut *(h as *mut Handle)
}

impl Handle {
    /// With `busy`.
    pub fn ended(&self) -> bool {
        self.state == State::Completed
    }

    /// Its error now has who takes care of it. True: the end of the program has already reported it, while other
    /// cores went on for a moment.
    fn settled(&mut self) -> bool {
        self.pending != 0 && pending().1.remove(&std::mem::take(&mut self.pending)).is_none()
    }
}

/// The two sides have left it.
unsafe fn end(h: i64, told: bool) {
    let t = handle(h);
    let reported = t.settled();
    if !t.error.is_null() {
        if told && !reported {
            report(t);
        }
        fogu_str_drop(t.error);
    }
    if let Some(free) = t.free {
        free(h);
    }
    drop_value(h as *mut Handle);
}

#[no_mangle]
pub unsafe extern "C" fn fogu_task_new(free: i64, origin: Str) -> i64 {
    // the address of a function, or 0: an i64 also where addresses are shorter, as the compiler passes it
    let free = (free != 0).then(|| std::mem::transmute::<usize, extern "C" fn(i64)>(free as usize));
    let t: *mut Handle = value(size_of::<Handle>()).cast();
    t.write(Handle { value: 0, error: null(), state: State::Running, free, origin, busy: Busy::NEW, owner: Queue::EMPTY, pending: 0 });
    t as i64
}

/// The task has written its value, and does not use the handle after this.
#[no_mangle]
pub unsafe extern "C" fn fogu_task_end(h: i64, error: Str) {
    let t = handle(h);
    t.error = error;
    t.busy.lock();
    let before = t.state;
    if before == State::Running {
        t.state = State::Completed;
        if !error.is_null() {
            let mut all = pending();
            all.0 += 1;
            t.pending = all.0;
            all.1.insert(t.pending, h);
        }
        while let Some(w) = t.owner.take() {
            wake((*w).op, (*w).index);
        }
        // the owner takes this lock before it frees the block
        return t.busy.unlock();
    }
    t.busy.unlock();
    end(h, before == State::Abandoned);
}

/// The owner waits for the end of the task. The value is then in the handle and the error is the pending one, as
/// after a call; both now belong to the owner, which calls `fogu_task_free`.
#[no_mangle]
pub unsafe extern "C" fn fogu_task_wait(h: i64) {
    let t = handle(h);
    t.busy.lock();
    if !t.ended() {
        let mut op = Op::new();
        let mut w = Waiter::of(&raw mut op);
        t.owner.add(&raw mut w);
        t.busy.unlock();
        schedule();
        t.busy.lock();
    }
    t.busy.unlock();
    t.settled();
    fogu_err_set(t.error);
}

/// The block of a result that was received.
#[no_mangle]
pub unsafe extern "C" fn fogu_task_free(h: i64) {
    drop_value(h as *mut Handle);
}

unsafe fn leave(h: i64, to: State) {
    if h == 0 {
        return; // it was moved
    }
    let t = handle(h);
    t.busy.lock();
    if t.state == State::Running {
        t.state = to;
        return t.busy.unlock();
    }
    t.busy.unlock();
    end(h, to == State::Abandoned);
}

/// The handle leaves its scope and nobody received it.
#[no_mangle]
pub unsafe extern "C" fn fogu_task_abandon(h: i64) {
    leave(h, State::Abandoned);
}

/// `const _ = fg f()`.
#[no_mangle]
pub unsafe extern "C" fn fogu_task_discard(h: i64) {
    leave(h, State::Discarded);
}

#[cfg(test)]
mod tests {
    use super::super::text::{fogu_err_take, fogu_str_copy};
    use super::*;
    use std::sync::atomic::{AtomicI64, Ordering::*};

    extern "C" fn free(at: i64) {
        FREED.fetch_add(unsafe { *(at as *const i64) }, SeqCst);
    }
    static FREED: AtomicI64 = AtomicI64::new(0);

    unsafe fn message() -> Str {
        fogu_str_copy(c"failed".as_ptr().cast())
    }

    unsafe fn new() -> i64 {
        fogu_task_new(free as *const () as i64, c"task 'f'".as_ptr().cast())
    }

    unsafe fn ends(h: i64, v: i64, error: Str) {
        *(h as *mut i64) = v;
        fogu_task_end(h, error);
    }

    /// Every transition of docs/TASK_RESULTS.md, on one core: what is freed, once, and by whom.
    #[test]
    fn transitions() {
        unsafe {
            let live = || (*super::super::task::core()).live;
            let before = live();
            for error in [false, true] {
                let e = || if error { message() } else { null() };
                // it ends, and the owner receives: the value is not freed here
                let h = new();
                assert_eq!(handle(h).state, State::Running);
                ends(h, 1, e());
                assert_eq!(handle(h).state, State::Completed);
                fogu_task_wait(h);
                let received = fogu_err_take();
                assert_eq!(received.is_null(), !error);
                assert_eq!(*(h as *const i64), 1);
                fogu_task_free(h);
                fogu_str_drop(received);
                assert_eq!((FREED.load(SeqCst), live()), (0, before));
                for leave in [fogu_task_abandon, fogu_task_discard] {
                    // the owner leaves last
                    let h = new();
                    ends(h, 10, e());
                    leave(h);
                    assert_eq!((FREED.swap(0, SeqCst), live()), (10, before));
                    // and first
                    let h = new();
                    leave(h);
                    assert_ne!(handle(h).state, State::Running);
                    assert_eq!(FREED.load(SeqCst), 0);
                    ends(h, 20, e());
                    assert_eq!((FREED.swap(0, SeqCst), live()), (20, before));
                }
            }
            // the end of the program reports the error, and then the owner leaves: only the first reports it
            for told in [false, true] {
                let h = new();
                ends(h, 0, message());
                if told {
                    report_pending();
                }
                assert_eq!(handle(h).settled(), told);
                fogu_task_abandon(h);
                assert_eq!(live(), before);
            }
            // a handle that was moved
            fogu_task_abandon(0);
            fogu_task_discard(0);
            // a result that has nothing to free
            let h = fogu_task_new(0, c"task 'f'".as_ptr().cast());
            ends(h, 7, null());
            fogu_task_abandon(h);
            assert_eq!((FREED.load(SeqCst), live()), (0, before));
        }
    }
}
