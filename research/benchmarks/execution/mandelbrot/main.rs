fn main() {
    let size = 1600i64;
    let mut inside = 0i64;
    for y in 0..size {
        let ci = 2.0 * y as f64 / size as f64 - 1.0;
        for x in 0..size {
            let cr = 2.0 * x as f64 / size as f64 - 1.5;
            let (mut zr, mut zi, mut i) = (0.0f64, 0.0f64, 0i64);
            while i < 100 && zr * zr + zi * zi <= 4.0 {
                let t = zr * zr - zi * zi + cr;
                zi = 2.0 * zr * zi + ci;
                zr = t;
                i += 1;
            }
            if i == 100 { inside += 1; }
        }
    }
    println!("{inside}");
}
