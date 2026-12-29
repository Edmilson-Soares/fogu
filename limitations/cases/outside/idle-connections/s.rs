// A thread for each connection: the ones that wait cost memory, and no time.
use std::{io::{Read, Write}, net::TcpListener, thread};
fn main() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    println!("{}", l.local_addr().unwrap());
    thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let _ = thread::Builder::new().stack_size(64 << 10).spawn(move || {
                let mut b = [0; 1024];
                while matches!(c.read(&mut b), Ok(n) if n > 0) {
                    if c.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok").is_err() { break }
                }
            }).unwrap();
        }
    });
    let _ = std::io::stdin().read(&mut [0]);
}
