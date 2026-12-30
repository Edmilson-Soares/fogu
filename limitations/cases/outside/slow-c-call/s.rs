use std::{sync::atomic::{AtomicBool, Ordering::SeqCst}, thread, time::{Duration, Instant}};
extern "C" { fn usleep(us: u32) -> i32; }
static STOP: AtomicBool = AtomicBool::new(false);
fn main() {
    let tick = thread::spawn(|| {
        let (mut last, mut longest) = (Instant::now(), Duration::ZERO);
        while !STOP.load(SeqCst) {
            thread::sleep(Duration::from_millis(2));
            longest = longest.max(last.elapsed());
            last = Instant::now();
        }
        longest
    });
    thread::spawn(|| unsafe { usleep(300_000) }).join().unwrap(); // what `spawn_blocking` does in tokio
    STOP.store(true, SeqCst);
    println!("{}", tick.join().unwrap().as_millis());
}
