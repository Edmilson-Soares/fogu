use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
#[allow(dead_code)]
struct Request { text: String, reply: SyncSender<Request> }
fn turn() {
    // the receiving end has one owner: when it goes, what the channel holds goes with it
    let (send, _receive): (SyncSender<Request>, Receiver<Request>) = sync_channel(1);
    let r = Request { text: "x".repeat(1000), reply: send.clone() };
    send.send(r).unwrap();
}
fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    for _ in 0..n { turn(); }
    println!("done");
}
