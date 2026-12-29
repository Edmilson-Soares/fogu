fn main() {
    let (mut s, mut wrong, mut missing) = (1i64, 0, 0);
    for n in 0..200 {
        let l: Vec<f64> = (0..n)
            .map(|_| {
                s = (s * 1103515245 + 12345) % 2147483648;
                let k = s / 65536;
                if k % 16 == 0 { f64::NAN } else { k as f64 / 8.0 }
            })
            .collect();
        let mut sorted = l.clone();
        sorted.sort_by(f64::total_cmp);
        let numbers: Vec<f64> = sorted.iter().copied().filter(|x| !x.is_nan()).collect();
        wrong += numbers.windows(2).filter(|w| w[1] < w[0]).count();
        missing += usize::from(numbers.len() != l.iter().filter(|x| !x.is_nan()).count());
    }
    println!("{wrong} {missing}");
}
