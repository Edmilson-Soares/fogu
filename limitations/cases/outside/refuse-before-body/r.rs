use std::{io::{BufRead, BufReader, Write}, net::TcpListener};
fn main() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    println!("{}", l.local_addr().unwrap());
    for c in l.incoming().take(2) {
        let c = c.unwrap();
        let mut allowed = false;
        for line in BufReader::new(&c).lines() {
            let line = line.unwrap().to_ascii_lowercase();
            if line.is_empty() { break }
            allowed |= line.starts_with("authorization:");
        }
        if !allowed { let _ = (&c).write_all(b"HTTP/1.1 401 Unauthorized\r\nconnection: close\r\ncontent-length: 2\r\n\r\nno"); }
    }
}
