use std::sync::mpsc;
use std::thread;

fn main() {
    let mut sum = 0i64;
    for _ in 0..10 {
        let (out, results) = mpsc::sync_channel(100);
        for i in 0..5000i64 {
            let out = out.clone();
            thread::Builder::new().stack_size(64 * 1024).spawn(move || out.send(i * i).unwrap()).unwrap();
            // the system has a limit of threads, so what is ready is received at once
            while let Ok(v) = results.try_recv() { sum += v; }
        }
        drop(out);
        sum += results.iter().sum::<i64>();
    }
    println!("{sum}");
}
