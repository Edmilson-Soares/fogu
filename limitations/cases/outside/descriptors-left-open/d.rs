use std::{io::{BufRead, BufReader, Error, ErrorKind::*}, net::{SocketAddr, TcpListener, TcpStream}, thread};
fn ask(a: SocketAddr) -> Result<String, Error> {
    let c = TcpStream::connect(a)?;
    let mut line = String::new();
    if BufReader::new(&c).read_line(&mut line)? == 0 { return Err(UnexpectedEof.into()) } // `drop` closes `c`
    Ok(line)
}
fn main() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    thread::spawn(move || for c in l.incoming() { drop(c) });
    println!("{}", (0..200).filter(|_| matches!(ask(a), Err(e) if matches!(e.kind(), UnexpectedEof | ConnectionReset))).count());
}
