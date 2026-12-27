//! Channels between cores, without the compiler: values that change owner, `select`, limits of time, closing, the last
//! reference, a long text that several cores read, and calls that another thread makes. It is a test of its own
//! because the cores never stop. `scripts/tsan.sh` runs it with a race detector.

use fogu_std::runtime::{channel::*, memory::*, task::*, text::*, worker::*};
use std::sync::atomic::{AtomicI64, Ordering::*};

const EACH: i64 = 400;
const SENDERS: i64 = 4;
const RECEIVERS: i64 = 4;

static SUM: AtomicI64 = AtomicI64::new(0);
static SENDING: AtomicI64 = AtomicI64::new(0);
static ENDED: AtomicI64 = AtomicI64::new(0);
static FREED: AtomicI64 = AtomicI64::new(0);

unsafe fn launch(task: extern "C" fn(i64), values: [i64; 3]) {
    let pack = fogu_struct_new(3);
    *(pack as *mut [i64; 3]) = values;
    fogu_spawn_free(task, pack);
}

unsafe fn unpack(pack: i64) -> [i64; 3] {
    let values = *(pack as *const [i64; 3]);
    fogu_struct_drop(pack);
    values
}

/// What is left is freed by whoever has the last reference.
unsafe fn release(c: i64) {
    if fogu_chan_release(c) == 1 {
        fogu_chan_free(c);
        FREED.fetch_add(1, Relaxed);
    }
}

/// Memory that only its owner touches: written here, read and freed by who receives it.
unsafe fn block(n: i64) -> i64 {
    let b = fogu_struct_new(4);
    *(b as *mut [i64; 4]) = [n, n + 1, n + 2, n + 3];
    b
}

unsafe fn take(b: i64) {
    let [n, x, y, z] = *(b as *const [i64; 4]);
    assert_eq!([x, y, z], [n + 1, n + 2, n + 3]);
    *(b as *mut i64) = -1;
    fogu_struct_drop(b);
    SUM.fetch_add(n, Relaxed);
}

extern "C" fn sender(pack: i64) {
    unsafe {
        let [a, b, number] = unpack(pack);
        for i in 0..EACH {
            let v = block(number * EACH + i);
            if i % 3 == 0 {
                // whichever has room first
                let s = fogu_select_new(2);
                fogu_select_send(s, 0, a, v);
                fogu_select_send(s, 1, b, v);
                fogu_select_wait(s, 0);
                fogu_select_free(s);
            } else {
                fogu_chan_send(if i % 2 == 0 { a } else { b }, v);
            }
        }
        if SENDING.fetch_sub(1, AcqRel) == 1 {
            fogu_chan_close(a);
            fogu_chan_close(b);
        }
        release(a);
        release(b);
        ENDED.fetch_add(1, SeqCst);
    }
}

extern "C" fn receiver(pack: i64) {
    unsafe {
        let [a, b, number] = unpack(pack);
        let mut open = [true, true];
        while open[0] || open[1] {
            if number % 2 == 0 && open[0] && open[1] {
                let s = fogu_select_new(3);
                fogu_select_receive(s, 0, a);
                fogu_select_timeout(s, 1, 20_000);
                fogu_select_receive(s, 2, b);
                let chosen = fogu_select_wait(s, 0);
                let v = fogu_select_received(s);
                fogu_select_free(s);
                match chosen {
                    1 => {}
                    _ if v == 0 => open[chosen as usize / 2] = false,
                    _ => take(v),
                }
            } else {
                let i = usize::from(!open[0]);
                match fogu_chan_receive([a, b][i]) {
                    0 => open[i] = false,
                    v => take(v),
                }
            }
        }
        release(a);
        release(b);
        ENDED.fetch_add(1, SeqCst);
    }
}

unsafe fn wait_for(tasks: i64) {
    while ENDED.load(SeqCst) < tasks {
        let s = fogu_select_new(1);
        fogu_select_timeout(s, 0, 1_000_000);
        fogu_select_wait(s, 0);
        fogu_select_free(s);
    }
}

/// Several cores look for places of the same long text, and write down in its head what they found.
extern "C" fn reader(text: i64) {
    unsafe {
        let s = text as Str;
        for i in 0..200 {
            let head = Head::of(s).expect("a long text");
            let bytes = std::ffi::CStr::from_ptr(s).to_bytes();
            let count = head.count(bytes).unwrap();
            assert_eq!(count, 400);
            assert_eq!(head.byte(bytes, i * 7 % 400, count), i * 7 % 400 * 2);
        }
        ENDED.fetch_add(1, SeqCst);
    }
}

extern "C" fn caller(number: i64) {
    for i in 0..50 {
        let effect = if i % 2 == 0 { Effect::Reads } else { Effect::Changes };
        assert_eq!(FILES.run(effect, &[&number.to_le_bytes(), b"ab"], |a| a.concat()).len(), 10);
        let given = vec![number; 100];
        assert_eq!(NAMES.call(effect, move || given.iter().sum::<i64>()), number * 100);
    }
    ENDED.fetch_add(1, SeqCst);
}

static LEFT: AtomicI64 = AtomicI64::new(0);

/// Uses the channel for the last time, and goes away.
extern "C" fn leaves_first(c: i64) {
    unsafe {
        fogu_chan_send(c, block(1));
        release(c);
        LEFT.store(1, Relaxed); // it puts nothing in order: only the count of references does
        ENDED.fetch_add(1, SeqCst);
    }
}

/// Has the last reference, and frees the channel and what is in it without having touched it after the other task.
extern "C" fn leaves_last(c: i64) {
    unsafe {
        while LEFT.load(Relaxed) == 0 {
            std::hint::spin_loop();
        }
        assert_eq!(fogu_chan_release(c), 1);
        take(fogu_chan_drain(c));
        fogu_chan_free(c);
        ENDED.fetch_add(1, SeqCst);
    }
}

#[test]
fn between_cores() {
    std::env::set_var("FOGU_CORES", "4");
    unsafe {
        let mut ended = 0;
        let mut channels = 0;
        for capacity in [0, 1, 2, 64] {
            for _ in 0..3 {
                SUM.store(0, Relaxed);
                SENDING.store(SENDERS, SeqCst);
                let (a, b) = (fogu_chan_new(capacity), fogu_chan_new(capacity));
                for i in 0..SENDERS.max(RECEIVERS) {
                    if i < RECEIVERS {
                        launch(receiver, [fogu_chan_retain(a), fogu_chan_retain(b), i]);
                    }
                    if i < SENDERS {
                        launch(sender, [fogu_chan_retain(a), fogu_chan_retain(b), i]);
                    }
                }
                release(a);
                release(b);
                ended += SENDERS + RECEIVERS;
                channels += 2;
                wait_for(ended);
                let all = SENDERS * EACH;
                assert_eq!(SUM.load(SeqCst), all * (all - 1) / 2);
                assert_eq!(FREED.load(SeqCst), channels);
            }
        }
        for _ in 0..50 {
            LEFT.store(0, SeqCst);
            let c = fogu_chan_new(1);
            fogu_chan_retain(c);
            fogu_spawn_free(leaves_last, c);
            fogu_spawn_free(leaves_first, c);
            ended += 2;
            wait_for(ended);
        }
        for _ in 0..20 {
            let half = std::ffi::CString::new("é".repeat(200)).unwrap();
            let text = fogu_str_concat(half.as_ptr(), half.as_ptr());
            (0..4).for_each(|_| fogu_spawn_free(reader, text as i64));
            ended += 4;
            wait_for(ended);
            fogu_str_drop(text);
        }
        (0..8).for_each(|i| fogu_spawn_free(caller, i));
        ended += 8;
        wait_for(ended);
        finish();
        let end = discard(true);
        assert_eq!((end.live, end.running), (0, false));
    }
}
