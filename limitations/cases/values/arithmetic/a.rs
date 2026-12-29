#![allow(arithmetic_overflow)]
fn next(mut x: u64) -> u64 {
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    x
}

fn of_i8(a: i8, b: i8, n: u32, wrong: &mut u64) -> u64 {
    let mut x = !a as u64 ^ ((a & b) as u64) << 1 ^ ((a | b) as u64) << 2 ^ (a.checked_shl(n).unwrap_or(0) as u64) << 3;
    x ^= (a.checked_shr(n).unwrap_or(if a < 0 { -1 } else { 0 }) as u64) << 4;
    if a < b {
        x ^= 32;
    }
    if b != 0 {
        if b != -1 {
            let q = a / b;
            *wrong += u64::from(q * b + a % b != a);
            x ^= (q as u64) << 5;
        }
        x ^= (a.wrapping_rem(b) as u64) << 6;
    }
    x ^ u64::from((a as f64) < b as f64)
}

fn of_i16(a: i16, b: i16, n: u32, wrong: &mut u64) -> u64 {
    let mut x = !a as u64 ^ ((a & b) as u64) << 1 ^ ((a | b) as u64) << 2 ^ (a.checked_shl(n).unwrap_or(0) as u64) << 3;
    x ^= (a.checked_shr(n).unwrap_or(if a < 0 { -1 } else { 0 }) as u64) << 4;
    if a < b {
        x ^= 32;
    }
    if b != 0 {
        if b != -1 {
            let q = a / b;
            *wrong += u64::from(q * b + a % b != a);
            x ^= (q as u64) << 5;
        }
        x ^= (a.wrapping_rem(b) as u64) << 6;
    }
    x ^ u64::from((a as f64) < b as f64)
}

fn of_i32(a: i32, b: i32, n: u32, wrong: &mut u64) -> u64 {
    let mut x = !a as u64 ^ ((a & b) as u64) << 1 ^ ((a | b) as u64) << 2 ^ (a.checked_shl(n).unwrap_or(0) as u64) << 3;
    x ^= (a.checked_shr(n).unwrap_or(if a < 0 { -1 } else { 0 }) as u64) << 4;
    if a < b {
        x ^= 32;
    }
    if b != 0 {
        if b != -1 {
            let q = a / b;
            *wrong += u64::from(q * b + a % b != a);
            x ^= (q as u64) << 5;
        }
        x ^= (a.wrapping_rem(b) as u64) << 6;
    }
    x ^ u64::from((a as f64) < b as f64)
}

fn of_int(a: i64, b: i64, n: u32, wrong: &mut u64) -> u64 {
    let mut x = !a as u64 ^ ((a & b) as u64) << 1 ^ ((a | b) as u64) << 2 ^ (a.checked_shl(n).unwrap_or(0) as u64) << 3;
    x ^= (a.checked_shr(n).unwrap_or(if a < 0 { -1 } else { 0 }) as u64) << 4;
    if a < b {
        x ^= 32;
    }
    if b != 0 {
        if b != -1 {
            let q = a / b;
            *wrong += u64::from(q * b + a % b != a);
            x ^= (q as u64) << 5;
        }
        x ^= (a.wrapping_rem(b) as u64) << 6;
    }
    x ^ u64::from((a as f64) < b as f64)
}

fn of_u8(a: u8, b: u8, n: u32, wrong: &mut u64) -> u64 {
    let mut x = !a as u64 ^ ((a & b) as u64) << 1 ^ ((a | b) as u64) << 2 ^ (a.checked_shl(n).unwrap_or(0) as u64) << 3;
    x ^= (a.checked_shr(n).unwrap_or(0) as u64) << 4;
    if a < b {
        x ^= 32;
    }
    if b != 0 {
        if b > 0 {
            let q = a / b;
            *wrong += u64::from(q * b + a % b != a);
            x ^= (q as u64) << 5;
        }
        x ^= (a.wrapping_rem(b) as u64) << 6;
    }
    x ^ u64::from((a as f64) < b as f64)
}

fn of_u16(a: u16, b: u16, n: u32, wrong: &mut u64) -> u64 {
    let mut x = !a as u64 ^ ((a & b) as u64) << 1 ^ ((a | b) as u64) << 2 ^ (a.checked_shl(n).unwrap_or(0) as u64) << 3;
    x ^= (a.checked_shr(n).unwrap_or(0) as u64) << 4;
    if a < b {
        x ^= 32;
    }
    if b != 0 {
        if b > 0 {
            let q = a / b;
            *wrong += u64::from(q * b + a % b != a);
            x ^= (q as u64) << 5;
        }
        x ^= (a.wrapping_rem(b) as u64) << 6;
    }
    x ^ u64::from((a as f64) < b as f64)
}

fn of_u32(a: u32, b: u32, n: u32, wrong: &mut u64) -> u64 {
    let mut x = !a as u64 ^ ((a & b) as u64) << 1 ^ ((a | b) as u64) << 2 ^ (a.checked_shl(n).unwrap_or(0) as u64) << 3;
    x ^= (a.checked_shr(n).unwrap_or(0) as u64) << 4;
    if a < b {
        x ^= 32;
    }
    if b != 0 {
        if b > 0 {
            let q = a / b;
            *wrong += u64::from(q * b + a % b != a);
            x ^= (q as u64) << 5;
        }
        x ^= (a.wrapping_rem(b) as u64) << 6;
    }
    x ^ u64::from((a as f64) < b as f64)
}

fn of_u64(a: u64, b: u64, n: u32, wrong: &mut u64) -> u64 {
    let mut x = !a as u64 ^ ((a & b) as u64) << 1 ^ ((a | b) as u64) << 2 ^ (a.checked_shl(n).unwrap_or(0) as u64) << 3;
    x ^= (a.checked_shr(n).unwrap_or(0) as u64) << 4;
    if a < b {
        x ^= 32;
    }
    if b != 0 {
        if b > 0 {
            let q = a / b;
            *wrong += u64::from(q * b + a % b != a);
            x ^= (q as u64) << 5;
        }
        x ^= (a.wrapping_rem(b) as u64) << 6;
    }
    x ^ u64::from((a as f64) < b as f64)
}

fn main() {
    let (mut s, mut sum, mut wrong) = (88172645463325252u64, 0u64, 0u64);
    for i in 0..300000 {
        let a = next(s);
        s = next(a);
        let (x, y, n) = (a as i64 >> (i % 64), s as i64 >> (i / 64 % 64), i % 70);
        sum ^= of_i8(x as i8, y as i8, n, &mut wrong) << 0;
        sum ^= of_i16(x as i16, y as i16, n, &mut wrong) << 1;
        sum ^= of_i32(x as i32, y as i32, n, &mut wrong) << 2;
        sum ^= of_int(x as i64, y as i64, n, &mut wrong) << 3;
        sum ^= of_u8(x as u8, y as u8, n, &mut wrong) << 4;
        sum ^= of_u16(x as u16, y as u16, n, &mut wrong) << 5;
        sum ^= of_u32(x as u32, y as u32, n, &mut wrong) << 6;
        sum ^= of_u64(x as u64, y as u64, n, &mut wrong) << 7;
        sum = sum.rotate_right(1);
    }
    println!("{wrong} {sum}");
}
