//! `fogu:sync` between cores, without the compiler: a number without atomics that only who has the lock touches, also
//! while it lets others run; the same with a semaphore of one; and a group whose end lets the first task read it.
//! It is a test of its own because the cores never stop. `scripts/tsan.sh` runs it with a race detector.

use fogu_std::runtime::{channel::*, sync::*, task::*};
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicI64, Ordering::*};

const TASKS: i64 = 8;
const EACH: i64 = 300;

struct Numbers(UnsafeCell<[i64; 2]>);
unsafe impl Sync for Numbers {}
static NUMBERS: Numbers = Numbers(UnsafeCell::new([0; 2]));
/// The two locks and the group.
static SHARED: [AtomicI64; 3] = [const { AtomicI64::new(0) }; 3];

unsafe fn pause() {
    let s = fogu_select_new(1);
    fogu_select_timeout(s, 0, 50_000);
    fogu_select_wait(s, 0);
    fogu_select_free(s);
}

extern "C" fn task(number: i64) {
    unsafe {
        let shared = |i: usize| SHARED[i].load(Relaxed);
        for i in 0..EACH {
            let which = ((number + i) % 2) as usize;
            let lock = shared(which);
            // some try first, as `tryLock` does
            if i % 5 != 0 || fogu_sync_take(lock, 0) == 0 {
                fogu_sync_take(lock, 1);
            }
            let n = (NUMBERS.0.get() as *mut i64).add(which);
            let was = n.read_volatile();
            if i % 40 == 0 {
                pause(); // the others run, and none comes in
            }
            n.write_volatile(was + 1);
            assert_eq!(fogu_sync_give(lock), 1);
        }
        assert_eq!(fogu_sync_add(shared(2), -1), 1);
    }
}

#[test]
fn between_cores() {
    std::env::set_var("FOGU_CORES", "4");
    unsafe {
        for (i, most) in [1, 1, 0].into_iter().enumerate() {
            let c = fogu_chan_new(0);
            fogu_sync_start(c, most);
            SHARED[i].store(c, Relaxed);
        }
        let group = SHARED[2].load(Relaxed);
        for round in 1..=3 {
            assert_eq!(fogu_sync_add(group, TASKS), 1);
            for number in 0..TASKS {
                fogu_spawn_free(task, number);
            }
            fogu_sync_wait(group);
            // the group ended: nobody else has them now
            let [a, b] = *NUMBERS.0.get();
            assert_eq!(a + b, round * TASKS * EACH);
        }
        assert_eq!((fogu_sync_count(group), fogu_sync_add(group, -1)), (0, 0));
        assert_eq!(fogu_sync_give(SHARED[0].load(Relaxed)), 0, "nobody had it");
        discard(true);
    }
}
