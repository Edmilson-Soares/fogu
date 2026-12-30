fn main() {
    let n: i64 = std::hint::black_box(9007199791611905);
    println!("{}", n as f32 as i64);
    println!("{}", -n as f32 as i64);
    println!("{}", n as u64 as f32 as i64);
    for t in ["1.00000017881393432617187501", "1.00000005960464477539062499", "1.00000005960464477539062501"] {
        println!("{}", ((t.parse::<f32>().unwrap() as f64 - 1.0) * 8388608.0) as i64);
    }
}
