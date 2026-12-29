//! Calls to the system that stop a thread until they end, such as reading a file. Other threads make them, so
//! that the rest of the tasks go on. The threads start when they are needed, and end when they have had nothing to
//! do for a while: a program that has no other tasks makes its calls by itself, and has no more threads.

use super::task;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

type Job = Box<dyn FnOnce() + Send>;

/// Each kind of work has its own threads: names that do not answer do not keep the files waiting.
pub struct Pool {
    /// More calls than these at the same time wait for a thread.
    most: usize,
    state: Mutex<State>,
    work: Condvar,
    ended: Condvar,
}

struct State {
    queue: VecDeque<Job>,
    threads: usize,
    /// How many threads wait for work.
    idle: usize,
    last: u64,
    /// The calls with `Effect::Changes` that did not end.
    changing: Vec<u64>,
}

pub static FILES: Pool = Pool::new(16);
pub static NAMES: Pool = Pool::new(64);
/// Each one waits for a program.
pub static PROGRAMS: Pool = Pool::new(256);

/// The functions of C that the program declares with `extern blocking fn`.
static FOREIGN: Pool = Pool::new(64);

/// What a thread without work waits before it ends.
const PATIENCE: Duration = Duration::from_secs(10);

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Effect {
    Reads,
    /// It leaves something in the system: the program does not end in the middle of it.
    Changes,
}

impl Pool {
    const fn new(most: usize) -> Pool {
        let state = State { queue: VecDeque::new(), threads: 0, idle: 0, last: 0, changing: Vec::new() };
        Pool { most, state: Mutex::new(state), work: Condvar::new(), ended: Condvar::new() }
    }

    /// The result of `job`, while the other tasks go on. What it needs is in `arguments`, which are copied if
    /// another thread makes the call: the program may end before it.
    pub fn run<R: Send + 'static>(&'static self, effect: Effect, arguments: &[&[u8]], job: fn(&[&[u8]]) -> R) -> R {
        if !unsafe { task::has_others() } {
            return job(arguments);
        }
        let arguments: Vec<Vec<u8>> = arguments.iter().map(|a| a.to_vec()).collect();
        self.call(effect, move || job(&arguments.iter().map(|a| a.as_slice()).collect::<Vec<_>>()))
    }

    /// The same for a job that has what it needs.
    pub fn call<R: Send + 'static>(&'static self, effect: Effect, job: impl FnOnce() -> R + Send + 'static) -> R {
        let Some(waker) = (unsafe { task::outside() }) else { return job() };
        let mut state = locked(&self.state);
        if state.idle <= state.queue.len() && state.threads < self.most {
            let thread = std::thread::Builder::new().name("fogu worker".into());
            state.threads += usize::from(thread.spawn(|| self.work()).is_ok());
        }
        if state.threads == 0 {
            drop(state);
            return job(); // the system gives no threads
        }
        state.last += 1;
        let number = state.last;
        if effect == Effect::Changes {
            state.changing.push(number);
        }
        let result = Arc::new(Mutex::new(None));
        let place = result.clone();
        state.queue.push_back(Box::new(move || {
            let found = job();
            *locked(&place) = Some(found);
            if effect == Effect::Changes {
                locked(&self.state).changing.retain(|n| *n != number);
                self.ended.notify_all();
            }
            waker.wake();
        }));
        drop(state);
        self.work.notify_one();
        unsafe { task::wait_outside() };
        let found = locked(&result).take();
        found.expect("the task goes on after the result is there")
    }

    fn work(&self) {
        let mut state = locked(&self.state);
        loop {
            if let Some(job) = state.queue.pop_front() {
                drop(state);
                job();
                state = locked(&self.state);
                continue;
            }
            state.idle += 1;
            let (next, waited) = self.work.wait_timeout(state, PATIENCE).unwrap_or_else(|e| e.into_inner());
            state = next;
            state.idle -= 1;
            if waited.timed_out() && state.queue.is_empty() {
                state.threads -= 1;
                return;
            }
        }
    }
}

/// `extern blocking fn`: `call` with these places, of which the first one gets the result, in another thread. With no
/// other task there is nobody to wait for it, and it is called here. The program may end before the function: the places
/// and the texts (a bit of `texts` for each place that has one) are copies. The memory of the pointers is of the program.
///
/// Safety: `places` has `count` of them, and `call` takes that many.
#[no_mangle]
pub unsafe extern "C" fn fogu_c_apart(call: extern "C" fn(*mut u64), places: *mut u64, count: i64, texts: i64) {
    if !task::has_others() {
        return call(places);
    }
    let given = std::slice::from_raw_parts(places, count as usize);
    let texts: Vec<Option<std::ffi::CString>> = given
        .iter()
        .enumerate()
        .map(|(i, p)| {
            // with 32 bits, only half of the place was written
            let text = *p as usize as *const std::ffi::c_char;
            (texts >> i & 1 == 1 && !text.is_null()).then(|| std::ffi::CStr::from_ptr(text).to_owned())
        })
        .collect();
    let mut copy = given.to_vec();
    let result = FOREIGN.call(Effect::Reads, move || {
        for (place, text) in copy.iter_mut().zip(&texts) {
            if let Some(text) = text {
                *place = text.as_ptr() as usize as u64;
            }
        }
        call(copy.as_mut_ptr());
        copy[0]
    });
    *places = result;
}

/// Before the program ends: what it was writing is written.
pub fn finish() {
    let mut state = locked(&FILES.state);
    let last = state.last;
    while state.changing.iter().any(|n| *n <= last) {
        state = FILES.ended.wait(state).unwrap_or_else(|e| e.into_inner());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without tasks the caller makes the call: no threads start.
    #[test]
    fn alone() {
        let here = std::thread::current().id();
        assert_eq!(FILES.run(Effect::Changes, &[b"a", b"bc"], |a| a.concat()), b"abc");
        assert!(NAMES.call(Effect::Reads, move || std::thread::current().id() == here));
        assert_eq!(locked(&FILES.state).threads + locked(&NAMES.state).threads, 0);
        finish();
    }
}
