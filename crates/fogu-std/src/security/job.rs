//! Work that is slow on purpose, such as the hash of a password, in a thread of its own: the task asks
//! from time to time whether it is done, and the others go on.

use super::give;
use crate::per_thread;
use std::sync::{Condvar, Mutex, PoisonError};
use std::thread::{available_parallelism, Builder, JoinHandle};

type Done = Result<Vec<u8>, String>;

enum Job {
    Ready(Done),
    Running(JoinHandle<Done>),
}

per_thread! { static JOBS: Vec<Option<Job>> = Vec::new(); }

/// Each one may need much memory: only as many as the cores run at the same time.
static RUNNING: Mutex<usize> = Mutex::new(0);
static ENDED: Condvar = Condvar::new();

fn in_turn(work: impl FnOnce() -> Done) -> Done {
    let cores = available_parallelism().map_or(1, usize::from);
    let running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    *ENDED.wait_while(running, |n| *n >= cores).unwrap_or_else(PoisonError::into_inner) += 1;
    let done = work();
    *RUNNING.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
    ENDED.notify_one();
    done
}

/// The number of the job.
pub unsafe fn start(work: impl FnOnce() -> Done + Send + 'static) -> i64 {
    add(match Builder::new().spawn(move || in_turn(work)) {
        Ok(thread) => Job::Running(thread),
        Err(why) => Job::Ready(Err(format!("crypto: cannot start a thread: {why}"))),
    })
}

/// For what is quick, or already wrong.
pub unsafe fn ready(done: Done) -> i64 {
    add(Job::Ready(done))
}

unsafe fn add(job: Job) -> i64 {
    let jobs = JOBS.get();
    let free = jobs.iter().position(Option::is_none).unwrap_or_else(|| {
        jobs.push(None);
        jobs.len() - 1
    });
    jobs[free] = Some(job);
    free as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_job_done(id: i64) -> i64 {
    i64::from(!matches!(&JOBS.get()[id as usize], Some(Job::Running(thread)) if !thread.is_finished()))
}

/// What it made, as new bytes, or 0 if it failed. Once for each job.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_job_take(id: i64) -> i64 {
    give(match JOBS.get()[id as usize].take() {
        Some(Job::Ready(done)) => done,
        Some(Job::Running(thread)) => thread.join().unwrap_or_else(|_| Err("crypto: the work was interrupted".into())),
        None => unreachable!("a job is taken once"),
    })
}
