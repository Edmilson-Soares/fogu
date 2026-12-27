//! Results of tasks between cores, without the compiler: the owner receives, abandons and discards while the task
//! ends on another core. It is a test of its own because the cores never stop.

use fogu_std::runtime::{channel::*, handle::*, memory::*, task::*, text::*};
use std::sync::atomic::{AtomicI64, Ordering::*};

const EACH: i64 = 3000;

static FREED: AtomicI64 = AtomicI64::new(0);
static ENDED: AtomicI64 = AtomicI64::new(0);

/// The result is a block of memory, whose first field is a number.
extern "C" fn free(at: i64) {
    unsafe {
        let block = *(at as *const i64);
        FREED.fetch_add(*(block as *const i64), SeqCst);
        fogu_struct_drop(block);
    }
}

/// Its pack has the handle, the number and how much it computes before it ends.
extern "C" fn task(pack: i64) {
    unsafe {
        let [handle, n, work] = *(pack as *const [i64; 3]);
        fogu_struct_drop(pack);
        (0..work).for_each(|i| {
            std::hint::black_box(i);
        });
        let block = fogu_struct_new(1);
        *(block as *mut i64) = n;
        *(handle as *mut i64) = block;
        fogu_task_end(handle, std::ptr::null());
        ENDED.fetch_add(1, SeqCst);
    }
}

unsafe fn launch(n: i64, work: i64) -> i64 {
    let handle = fogu_task_new(free as *const () as i64, c"task 'f'".as_ptr());
    let pack = fogu_struct_new(3);
    *(pack as *mut [i64; 3]) = [handle, n, work];
    fogu_spawn_free(task, pack);
    handle
}

unsafe fn receive(handle: i64) -> i64 {
    fogu_task_wait(handle);
    assert!(fogu_err_take().is_null());
    let block = *(handle as *const i64);
    fogu_task_free(handle);
    let n = *(block as *const i64);
    fogu_struct_drop(block);
    n
}

unsafe fn pause(ms: i64) {
    let s = fogu_select_new(1);
    fogu_select_timeout(s, 0, ms * 1_000_000);
    fogu_select_wait(s, 0);
    fogu_select_free(s);
}

#[test]
fn between_cores() {
    std::env::set_var("FOGU_CORES", "4");
    unsafe {
        let mut left = 0;
        for i in 0..EACH {
            // so that the owner sometimes comes first, and sometimes last
            let work = i % 50 * 40;
            assert_eq!(receive(launch(i, work)), i);
            let (a, b) = (launch(i, work), launch(i, work));
            (0..i % 70 * 30).for_each(|i| {
                std::hint::black_box(i);
            });
            fogu_task_abandon(a);
            fogu_task_discard(b);
            left += 2 * i;

            // two tasks and a time: the one that is not chosen is received after
            let (a, b) = (launch(i, work), launch(i + 1, work));
            let s = fogu_select_new(3);
            fogu_select_task(s, 0, a);
            fogu_select_timeout(s, 1, if i % 3 == 0 { 1000 } else { 1_000_000_000 });
            fogu_select_task(s, 2, b);
            let chosen = fogu_select_wait(s, 0);
            fogu_select_free(s);
            let first = if chosen == 2 { (receive(b), receive(a)) } else { (receive(a), receive(b)) };
            assert_eq!(first.0 + first.1, 2 * i + 1);
        }
        while ENDED.load(SeqCst) < 5 * EACH {
            pause(1);
        }
        pause(50); // for the last ones to leave their cores
        // each result that was not received was freed, once
        assert_eq!(FREED.load(SeqCst), left);
        let end = discard(true);
        assert_eq!((end.tasks, end.live, end.running), (0, 0, false));
    }
}
