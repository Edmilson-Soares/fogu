//! Does the race detector see the tasks of Fogu? `scripts/tsan.sh` runs this with FOGU_RACE=
//! `cores`: two tasks on different cores write the same number with nothing between them: it has to be reported;
//! `locked`: the same, with a lock; `turns`: two tasks of the first core, which take turns: neither may be reported.
//! Without the variable it does nothing.

use fogu_std::runtime::{channel::*, task::*};
use std::sync::atomic::{AtomicI64, Ordering::*};
use std::sync::Mutex;

static mut NUMBER: i64 = 0;
static LOCK: Mutex<()> = Mutex::new(());
static STARTED: AtomicI64 = AtomicI64::new(0);
static ENDED: AtomicI64 = AtomicI64::new(0);
static THREADS: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());

unsafe fn pause() {
    let s = fogu_select_new(1);
    fogu_select_timeout(s, 0, 1_000_000);
    fogu_select_wait(s, 0);
    fogu_select_free(s);
}

unsafe fn add() {
    let n = &raw mut NUMBER;
    n.write_volatile(n.read_volatile() + 1);
}

/// `kind`: 0 without a lock, 1 with it, 2 on one core.
extern "C" fn task(kind: i64) {
    unsafe {
        THREADS.lock().unwrap().push(std::thread::current().id());
        // Relaxed: both are there, and that puts nothing in order
        STARTED.fetch_add(1, Relaxed);
        while STARTED.load(Relaxed) < 2 {
            if kind == 2 { pause() } else { std::hint::spin_loop() }
        }
        for i in 0..200 {
            let lock = (kind == 1).then(|| LOCK.lock().unwrap());
            add();
            drop(lock);
            if i % 20 == 0 {
                pause(); // the stack changes in the middle
            }
        }
        ENDED.fetch_add(1, SeqCst);
    }
}

#[test]
fn on_purpose() {
    let Ok(what) = std::env::var("FOGU_RACE") else { return };
    let kind = ["cores", "locked", "turns"].iter().position(|w| *w == what).unwrap() as i64;
    std::env::set_var("FOGU_CORES", "4");
    unsafe {
        for _ in 0..2 {
            if kind == 2 { fogu_spawn(task, kind) } else { fogu_spawn_free(task, kind) }
        }
        while ENDED.load(SeqCst) < 2 {
            pause();
        }
        let threads = THREADS.lock().unwrap();
        assert_eq!(threads[0] != threads[1], kind != 2, "the tasks are not where this test needs them");
        println!("ran {what}");
        discard(true);
    }
}
