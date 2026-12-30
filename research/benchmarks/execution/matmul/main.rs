fn matrix(n: usize, seed: f64) -> Vec<Vec<f64>> {
    (0..n).map(|i| (0..n).map(|j| seed * (i as f64 - j as f64) * (i + j) as f64).collect()).collect()
}

fn main() {
    let n = 500;
    let (a, b) = (matrix(n, 0.5), matrix(n, 0.25));
    let mut c = Vec::new();
    for i in 0..n {
        let mut row = vec![0.0; n];
        for k in 0..n {
            let x = a[i][k];
            for j in 0..n {
                row[j] += x * b[k][j];
            }
        }
        c.push(row);
    }
    println!("{:?} {:?}", c[n / 2][n / 2], c[1][n - 1]);
}
