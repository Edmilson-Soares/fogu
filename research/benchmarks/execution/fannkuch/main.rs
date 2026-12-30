fn main() {
    let n = 10usize;
    let mut perm = vec![0usize; n];
    let mut first: Vec<usize> = (0..n).collect();
    let mut count = vec![0i64; n];
    let (mut most, mut sum, mut turn, mut r) = (0i64, 0i64, 0i64, n);
    loop {
        while r != 1 {
            count[r - 1] = r as i64;
            r -= 1;
        }
        for i in 0..n { perm[i] = first[i]; }
        let mut flips = 0;
        let mut k = perm[0];
        while k != 0 {
            let (mut i, mut j) = (0, k);
            while i < j {
                let t = perm[i];
                perm[i] = perm[j];
                perm[j] = t;
                i += 1;
                j -= 1;
            }
            flips += 1;
            k = perm[0];
        }
        if flips > most { most = flips; }
        if turn % 2 == 0 { sum += flips } else { sum -= flips }
        loop {
            if r == n {
                println!("{sum} {most}");
                return;
            }
            let t = first[0];
            for i in 0..r { first[i] = first[i + 1]; }
            first[r] = t;
            count[r] -= 1;
            if count[r] > 0 { break; }
            r += 1;
        }
        turn += 1;
    }
}
