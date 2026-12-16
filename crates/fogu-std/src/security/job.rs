//! Work that is slow on purpose, such as the hash of a password, in threads of its own: the task asks
//! from time to time whether it is done, and the others go on.

use super::give;
use crate::per_thread;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::{available_parallelism, Builder};

type Done = Result<Vec<u8>, String>;
type Slot = OnceLock<Mutex<Option<Done>>>;

struct Work {
    run: Box<dyn FnOnce() -> Done + Send>,
    /// Bytes.
    memory: u64,
    slot: Arc<Slot>,
}

/// The threads are as many as the cores, and the rest waits here: many requests at the same time take
/// neither threads nor memory without end.
struct Pool {
    waiting: VecDeque<Work>,
    threads: usize,
    idle: usize,
    memory: u64,
}

static POOL: Mutex<Pool> = Mutex::new(Pool { waiting: VecDeque::new(), threads: 0, idle: 0, memory: 0 });
static CHANGED: Condvar = Condvar::new();

/// What all the works may take together, and so each one. In 32 bits there is not much more.
const MOST_MEMORY: u64 = if usize::BITS < 64 { 256 << 20 } else { 2 << 30 };
static MEMORY: AtomicU64 = AtomicU64::new(MOST_MEMORY);

pub fn most_memory() -> u64 {
    MEMORY.load(Relaxed)
}
/// False if it cannot be that.
pub fn set_most_memory(bytes: u64) -> bool {
    let valid = (1..=MOST_MEMORY).contains(&bytes);
    if valid {
        MEMORY.store(bytes, Relaxed);
    }
    valid
}

fn pool() -> MutexGuard<'static, Pool> {
    POOL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Gives the memory back, however the work ends.
struct Taken(u64);

impl Drop for Taken {
    fn drop(&mut self) {
        pool().memory -= self.0;
        CHANGED.notify_all();
    }
}

impl Work {
    fn finish(self, taken: Taken) {
        let done = catch_unwind(AssertUnwindSafe(self.run)).unwrap_or_else(|_| Err("crypto: the work was interrupted".into()));
        drop(taken);
        let _ = self.slot.set(Mutex::new(Some(done)));
    }
}

fn worker() {
    let mut pool = pool();
    loop {
        // alone, it runs even if the limit is lower than when it was asked for
        let free = pool.memory;
        match pool.waiting.front() {
            Some(work) if free == 0 || free + work.memory <= most_memory() => {
                let work = pool.waiting.pop_front().expect("the one above");
                pool.memory += work.memory;
                drop(pool);
                let taken = Taken(work.memory);
                work.finish(taken);
                pool = self::pool();
            }
            _ => {
                pool.idle += 1;
                pool = CHANGED.wait(pool).unwrap_or_else(PoisonError::into_inner);
                pool.idle -= 1;
            }
        }
    }
}

per_thread! { static JOBS: Vec<Option<Arc<Slot>>> = Vec::new(); }

/// The number of the job. `memory` is what it needs, in bytes.
pub unsafe fn start(memory: u64, run: impl FnOnce() -> Done + Send + 'static) -> i64 {
    let slot = Arc::new(Slot::new());
    let mut pool = pool();
    pool.waiting.push_back(Work { run: Box::new(run), memory, slot: slot.clone() });
    if pool.idle < pool.waiting.len() && pool.threads < available_parallelism().map_or(1, usize::from) {
        match Builder::new().spawn(worker) {
            Ok(_) => pool.threads += 1,
            // the system gives no thread: the program waits for this one, but goes on
            Err(_) if pool.threads == 0 => {
                let work = pool.waiting.pop_back().expect("the one above");
                pool.memory += memory;
                drop(pool);
                work.finish(Taken(memory));
                return add(slot);
            }
            Err(_) => {}
        }
    }
    drop(pool);
    CHANGED.notify_all();
    add(slot)
}

/// For what is quick, or already wrong.
pub unsafe fn ready(done: Done) -> i64 {
    add(Arc::new(Slot::from(Mutex::new(Some(done)))))
}

unsafe fn add(slot: Arc<Slot>) -> i64 {
    let jobs = JOBS.get();
    let free = jobs.iter().position(Option::is_none).unwrap_or_else(|| {
        jobs.push(None);
        jobs.len() - 1
    });
    jobs[free] = Some(slot);
    free as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_job_done(id: i64) -> i64 {
    i64::from(JOBS.get()[id as usize].as_ref().is_some_and(|slot| slot.get().is_some()))
}

/// What it made, as new bytes, or 0 if it failed. Once for each job that is done.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_job_take(id: i64) -> i64 {
    let slot = JOBS.get()[id as usize].take().expect("a job is taken once");
    let done = slot.get().and_then(|done| done.lock().unwrap_or_else(PoisonError::into_inner).take());
    give(done.expect("the job is done"))
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe fn wait(id: i64) -> Done {
        while fogu_crypto_job_done(id) == 0 {
            std::thread::yield_now();
        }
        let slot = JOBS.get()[id as usize].take().unwrap();
        let done = slot.get().unwrap().lock().unwrap().take();
        done.unwrap()
    }

    /// Many more than the threads, with more memory than there is, and some that break.
    #[test]
    fn all_of_them_end() {
        static NOW: AtomicU64 = AtomicU64::new(0);
        const EACH: u64 = MOST_MEMORY / 2;
        let ids: Vec<i64> = (0..200u8)
            .map(|n| unsafe {
                start(EACH, move || {
                    assert!(NOW.fetch_add(1, Relaxed) < 2, "more memory than the limit");
                    std::thread::yield_now();
                    NOW.fetch_sub(1, Relaxed);
                    assert!(n % 50 != 7);
                    Ok(vec![n])
                })
            })
            .collect();
        for (n, id) in ids.into_iter().enumerate() {
            let done = unsafe { wait(id) };
            assert_eq!(done.is_err(), n % 50 == 7);
            assert!(done.is_err() || done == Ok(vec![n as u8]));
        }
        assert!(pool().threads <= available_parallelism().unwrap().get());
        assert_eq!(pool().memory, 0);
    }
}
