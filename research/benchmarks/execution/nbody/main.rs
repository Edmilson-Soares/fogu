struct Body { x: f64, y: f64, z: f64, vx: f64, vy: f64, vz: f64, mass: f64 }

fn energy(b: &[Body]) -> f64 {
    let mut e = 0.0;
    for i in 0..b.len() {
        e += 0.5 * b[i].mass * (b[i].vx * b[i].vx + b[i].vy * b[i].vy + b[i].vz * b[i].vz);
        for j in i + 1..b.len() {
            let (dx, dy, dz) = (b[i].x - b[j].x, b[i].y - b[j].y, b[i].z - b[j].z);
            e -= b[i].mass * b[j].mass / (dx * dx + dy * dy + dz * dz).sqrt();
        }
    }
    e
}

fn advance(b: &mut Vec<Body>, dt: f64) {
    let n = b.len();
    for i in 0..n {
        for j in i + 1..n {
            let (dx, dy, dz) = (b[i].x - b[j].x, b[i].y - b[j].y, b[i].z - b[j].z);
            let d2 = dx * dx + dy * dy + dz * dz;
            let mag = dt / (d2 * d2.sqrt());
            let (mi, mj) = (b[i].mass * mag, b[j].mass * mag);
            b[i].vx -= dx * mj;
            b[i].vy -= dy * mj;
            b[i].vz -= dz * mj;
            b[j].vx += dx * mi;
            b[j].vy += dy * mi;
            b[j].vz += dz * mi;
        }
    }
    for p in b.iter_mut() {
        p.x += dt * p.vx;
        p.y += dt * p.vy;
        p.z += dt * p.vz;
    }
}

fn main() {
    let body = |x, y, z, vx, vy, vz, mass| Body { x, y, z, vx, vy, vz, mass };
    let mut b = vec![
        body(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 40.0),
        body(5.0, -1.0, -0.1, 0.6, 2.8, -0.02, 0.04),
        body(8.0, 4.0, -0.4, -1.0, 1.8, 0.008, 0.01),
        body(13.0, -15.0, -0.2, 1.0, 0.9, -0.01, 0.002),
        body(15.0, -26.0, 0.2, 0.9, 0.6, -0.03, 0.002),
    ];
    println!("{:?}", energy(&b));
    for _ in 0..5_000_000 {
        advance(&mut b, 0.001);
    }
    println!("{:?}", energy(&b));
}
