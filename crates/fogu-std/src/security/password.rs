//! Hashes of passwords: Argon2, bcrypt, scrypt and PBKDF2, in the text formats that other programs read.

use super::crypto::{below, hmac};
use super::{give, job, random, words};
use crate::per_thread;
use crate::runtime::bytes::{to_base64, view};
use crate::runtime::output::die;
use crate::runtime::text::Str;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{CustomizedPasswordHasher, Error, PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2};
use hmac::Hmac;
use pbkdf2::Pbkdf2;
use scrypt::Scrypt;
use sha2::Sha256;
use zeroize::Zeroizing;

/// bcrypt does not look at what comes after.
const BCRYPT_LONGEST: usize = 72;
const LENGTH: usize = 32;
const SCRYPT_P: u32 = 64;

/// An algorithm with what makes it slow.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cost {
    /// The memory is in KiB.
    Argon2 { kind: Algorithm, memory: u32, time: u32, parallelism: u32 },
    Bcrypt { cost: u32 },
    Scrypt { log_n: u8, r: u32, p: u32 },
    Pbkdf2 { sha512: bool, iterations: u32 },
}

/// A stored hash, without the salt and the hash itself.
struct Stored {
    cost: Cost,
    version: String,
    length: usize,
}

impl Cost {
    fn name(self) -> &'static str {
        match self {
            Cost::Argon2 { kind, .. } => kind.as_str(),
            Cost::Bcrypt { .. } => "bcrypt",
            Cost::Scrypt { .. } => "scrypt",
            Cost::Pbkdf2 { sha512, .. } => pbkdf2_name(sha512),
        }
    }

    /// In bytes.
    fn memory(self) -> u64 {
        match self {
            Cost::Argon2 { memory, .. } => u64::from(memory) * 1024,
            // the table and the blocks, which go together with `p`
            Cost::Scrypt { log_n, r, p } => {
                let blocks = 1u64.checked_shl(log_n.into()).unwrap_or(u64::MAX).saturating_add(p.into());
                blocks.saturating_mul(128 * u64::from(r))
            }
            _ => 0,
        }
    }

    /// A hash may come from outside: without a limit, one could take all the memory or hours. These are
    /// far above what anyone recommends.
    fn limit(self) -> Result<(), String> {
        let most = job::most_memory();
        if self.memory() > most {
            return Err(format!("{} with more than {} MiB of memory", self.name(), most >> 20));
        }
        self.work().map_err(String::from)
    }

    fn work(self) -> Result<(), &'static str> {
        const GIB: u64 = 1 << 30;
        match self {
            Cost::Argon2 { time, .. } if self.memory().saturating_mul(time.into()) > 8 * GIB => Err("argon2 with memory * time above 8 GiB"),
            Cost::Bcrypt { cost } if cost > 20 => Err("bcrypt with a cost above 20"),
            Cost::Scrypt { log_n: 0, .. } => Err("scrypt with n = 1"),
            Cost::Scrypt { p, .. } if p > SCRYPT_P => Err("scrypt with p above 64"),
            Cost::Scrypt { p, .. } if self.memory().saturating_mul(p.into()) > 8 * GIB => Err("scrypt with 128 * r * (n + p) * p above 8 GiB"),
            Cost::Pbkdf2 { iterations, .. } if iterations > 20_000_000 => Err("pbkdf2 with more than 20000000 iterations"),
            _ => Ok(()),
        }
    }

    /// Is this one weaker than `wanted`, or of another algorithm?
    fn below(self, wanted: Cost) -> bool {
        match (self, wanted) {
            (Cost::Argon2 { memory, time, parallelism, .. }, Cost::Argon2 { memory: m, time: t, parallelism: p, .. }) => memory < m || time < t || parallelism < p,
            (Cost::Bcrypt { cost }, Cost::Bcrypt { cost: c }) => cost < c,
            (Cost::Scrypt { log_n, r, p }, Cost::Scrypt { log_n: n, r: r2, p: p2 }) => log_n < n || r < r2 || p < p2,
            (Cost::Pbkdf2 { iterations, .. }, Cost::Pbkdf2 { iterations: i, .. }) => iterations < i,
            _ => true,
        }
    }
}

fn pbkdf2_name(sha512: bool) -> &'static str {
    if sha512 { "pbkdf2-sha512" } else { "pbkdf2-sha256" }
}

/// The options of the program: a mistake there ends it.
fn wanted(algorithm: &str, a: i64, b: i64, c: i64) -> Cost {
    let number = |name: &str, n: i64, least: u32, most: u32| match u32::try_from(n) {
        Ok(n) if (least..=most).contains(&n) => n,
        _ => die(format!("password: '{name}' is between {least} and {most}, not {n}")),
    };
    let argon2 = |kind| {
        let parallelism = number("parallelism", c, 1, 0xFF_FFFF);
        Cost::Argon2 { kind, memory: number("memory", a, 8 * parallelism, u32::MAX), time: number("time", b, 1, u32::MAX), parallelism }
    };
    let cost = match algorithm {
        "argon2id" => argon2(Algorithm::Argon2id),
        "argon2i" => argon2(Algorithm::Argon2i),
        "argon2d" => argon2(Algorithm::Argon2d),
        "bcrypt" => Cost::Bcrypt { cost: number("cost", a, 4, 31) },
        "scrypt" => {
            let n = number("n", a, 2, 1 << 30);
            if !n.is_power_of_two() {
                die(format!("password: 'n' is a power of two, not {n}"));
            }
            Cost::Scrypt { log_n: n.trailing_zeros() as u8, r: number("r", b, 1, 1 << 20), p: number("p", c, 1, SCRYPT_P) }
        }
        "pbkdf2-sha256" | "pbkdf2-sha512" => Cost::Pbkdf2 { sha512: algorithm.ends_with("512"), iterations: number("iterations", a, 1000, u32::MAX) },
        _ => die(format!("password: unknown algorithm '{algorithm}': it is argon2id, argon2i, argon2d, bcrypt, scrypt, pbkdf2-sha256 or pbkdf2-sha512")),
    };
    if let Err(why) = cost.limit() {
        die(format!("password: too much: {why}"));
    }
    cost
}

/// With a pepper, what is hashed is its HMAC with the password, which also makes it short. Without one,
/// it is empty: the module does not take an empty pepper.
fn secret(password: &[u8], pepper: &[u8]) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(if pepper.is_empty() { password.to_vec() } else { to_base64(&hmac::<Hmac<Sha256>>(pepper, password), false) })
}

fn hash(secret: &[u8], cost: Cost) -> Result<String, String> {
    let salt: [u8; 16] = random();
    let text = |made: argon2::password_hash::Result<PasswordHash>| made.map(|h| h.to_string()).map_err(|e| e.to_string());
    match cost {
        Cost::Argon2 { kind, memory, time, parallelism } => {
            let params = argon2::Params::new(memory, time, parallelism, Some(LENGTH)).map_err(|e| e.to_string())?;
            text(Argon2::new(kind, argon2::Version::V0x13, params).hash_password_with_salt(secret, &salt))
        }
        Cost::Bcrypt { .. } if secret.len() > BCRYPT_LONGEST => {
            Err(format!("bcrypt takes {BCRYPT_LONGEST} bytes at most, and the password has {}: use argon2id, or a pepper", secret.len()))
        }
        Cost::Bcrypt { cost } => bcrypt::hash_with_salt(secret, cost, salt).map(|h| h.format_for_version(bcrypt::Version::TwoB)).map_err(|e| e.to_string()),
        Cost::Scrypt { log_n, r, p } => {
            let params = scrypt::Params::new_with_output_len(log_n, r, p, LENGTH).map_err(|e| e.to_string())?;
            text(Scrypt::new().hash_password_with_params(secret, &salt, params))
        }
        Cost::Pbkdf2 { sha512, iterations } => {
            let params = pbkdf2::Params::new_with_output_len(iterations, LENGTH).map_err(|e| e.to_string())?;
            text(Pbkdf2::SHA256.hash_password_customized(secret, &salt, Some(pbkdf2_name(sha512)), None, params))
        }
    }
}

fn read(stored: &str) -> Result<Stored, String> {
    let wrong = |why: String| format!("not a valid password hash ({why})");
    let found = if stored.starts_with("$2") { read_bcrypt(stored) } else { read_phc(stored) }.map_err(wrong)?;
    found.cost.limit().map_err(wrong)?;
    Ok(found)
}

/// `$2b$12$`, 22 characters of salt and 31 of hash.
fn read_bcrypt(stored: &str) -> Result<Stored, String> {
    let parts: Vec<&str> = stored.split('$').collect();
    let &[_, version @ ("2a" | "2b" | "2y"), cost, rest] = &parts[..] else { return Err("malformed bcrypt hash".into()) };
    let valid = rest.len() == 53 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'/');
    match cost.parse() {
        Ok(number @ 4..=31) if valid && cost.len() == 2 => Ok(Stored { cost: Cost::Bcrypt { cost: number }, version: version.into(), length: 23 }),
        _ => Err("malformed bcrypt hash".into()),
    }
}

fn read_phc(stored: &str) -> Result<Stored, String> {
    let hash = PasswordHash::new(stored).map_err(|e| e.to_string())?;
    let (Some(_), Some(output)) = (&hash.salt, &hash.hash) else { return Err("it has no salt or no hash".into()) };
    let why = |e: Error| e.to_string();
    let name = hash.algorithm.as_str();
    let cost = match name {
        "argon2id" | "argon2i" | "argon2d" => {
            let params = argon2::Params::try_from(&hash).map_err(why)?;
            Cost::Argon2 { kind: Algorithm::new(name).map_err(|e| e.to_string())?, memory: params.m_cost(), time: params.t_cost(), parallelism: params.p_cost() }
        }
        "scrypt" => {
            let params = scrypt::Params::try_from(&hash).map_err(why)?;
            Cost::Scrypt { log_n: params.log_n(), r: params.r(), p: params.p() }
        }
        "pbkdf2-sha256" | "pbkdf2-sha512" => Cost::Pbkdf2 { sha512: name.ends_with("512"), iterations: pbkdf2::Params::try_from(&hash).map_err(why)?.rounds() },
        other => return Err(format!("unsupported algorithm '{other}'")),
    };
    Ok(Stored { cost, version: hash.version.map_or(String::new(), |v| v.to_string()), length: output.len() })
}

/// The comparison takes the same time wherever the difference is.
fn verify(secret: &[u8], stored: &str, cost: Cost) -> Result<bool, String> {
    if let Cost::Bcrypt { .. } = cost {
        // the end of a longer one would not count, and it would match another password
        return if secret.len() > BCRYPT_LONGEST { Ok(false) } else { bcrypt::verify(secret, stored).map_err(|e| e.to_string()) };
    }
    let hash = PasswordHash::new(stored).map_err(|e| e.to_string())?;
    let done = match cost {
        Cost::Scrypt { .. } => Scrypt::new().verify_password(secret, &hash),
        Cost::Pbkdf2 { .. } => Pbkdf2::SHA256.verify_password(secret, &hash),
        _ => Argon2::default().verify_password(secret, &hash),
    };
    match done {
        Ok(()) => Ok(true),
        Err(Error::PasswordInvalid) => Ok(false),
        Err(why) => Err(format!("not a valid password hash ({why})")),
    }
}

/// What the hashes that are being made may take together, in KiB.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_password_memory(kib: i64) {
    if !u64::try_from(kib).is_ok_and(|kib| job::set_most_memory(kib.saturating_mul(1024))) {
        die(format!("password.limitMemory: {kib} KiB is not between 1 and the limit of the system"));
    }
}

/// `a`, `b` and `c` are the numbers of the algorithm, in the order of `Cost`.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_password_hash(password: i64, pepper: i64, algorithm: Str, a: i64, b: i64, c: i64) -> i64 {
    let cost = wanted(&words(algorithm), a, b, c);
    let secret = secret(view(password), view(pepper));
    job::start(cost.memory(), move || hash(&secret, cost).map(String::into_bytes).map_err(|why| format!("password.hash: {why}")))
}

/// The job gives one byte: 1 if it is the password.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_password_verify(password: i64, pepper: i64, stored: Str) -> i64 {
    let (secret, stored) = (secret(view(password), view(pepper)), words(stored).into_owned());
    let what = |why| format!("password.verify: {why}");
    match read(&stored) {
        Ok(found) => job::start(found.cost.memory(), move || verify(&secret, &stored, found.cost).map(|right| vec![u8::from(right)]).map_err(what)),
        Err(why) => job::ready(Err(what(why))),
    }
}

/// 1 if it should be made again with these options, 0 if not, -1 if it is not a hash.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_password_old(stored: Str, algorithm: Str, a: i64, b: i64, c: i64) -> i64 {
    let cost = wanted(&words(algorithm), a, b, c);
    match read(&words(stored)) {
        Ok(s) => {
            let old_version = matches!(&*s.version, "2a" | "16");
            let short = s.length < LENGTH && !matches!(s.cost, Cost::Bcrypt { .. });
            i64::from(s.cost.name() != cost.name() || s.cost.below(cost) || old_version || short)
        }
        Err(why) => {
            give::<&[u8]>(Err(format!("password.needsRehash: {why}")));
            -1
        }
    }
}

per_thread! { static INFO: Option<Stored> = None; }

/// The name of the algorithm, or 0 if it is not a hash; the rest with the two functions below.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_password_info(stored: Str) -> i64 {
    give(read(&words(stored)).map_err(|why| format!("password.info: {why}")).map(|found| {
        let name = found.cost.name();
        *INFO.get() = Some(found);
        name
    }))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_password_version() -> i64 {
    give(Ok(INFO.get().as_ref().map_or("", |found| &found.version)))
}
/// 0, 1 and 2 are the numbers of the algorithm, and 3 the length of the hash.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_password_number(which: i64) -> i64 {
    let Some(found) = INFO.get() else { return 0 };
    let numbers = match found.cost {
        Cost::Argon2 { memory, time, parallelism, .. } => [memory, time, parallelism],
        Cost::Bcrypt { cost } => [cost, 0, 0],
        Cost::Scrypt { log_n, r, p } => [1 << log_n, r, p],
        Cost::Pbkdf2 { iterations, .. } => [iterations, 0, 0],
    };
    numbers.get(which as usize).map_or(found.length as i64, |n| i64::from(*n))
}

// ---- new passwords ----

/// One character of each line of `classes`, and the others from all of them, in any order.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_password_generate(length: i64, classes: Str) -> i64 {
    let classes = words(classes);
    let classes: Vec<Vec<char>> = classes.lines().filter(|c| !c.is_empty()).map(|c| c.chars().collect()).collect();
    if classes.is_empty() {
        die("password.generate: there are no characters to use".to_string());
    }
    if !(classes.len() as i64..=4096).contains(&length) {
        die(format!("password.generate: the length is between {} and 4096, not {length}", classes.len()));
    }
    let any = |from: &[char]| from[below(from.len() as u64) as usize];
    let mut all = classes.concat();
    all.sort_unstable();
    all.dedup();
    let mut made: Vec<char> = classes.iter().map(|c| any(c)).collect();
    made.resize_with(length as usize, || any(&all));
    for i in (1..made.len()).rev() {
        made.swap(i, below(i as u64 + 1) as usize);
    }
    give(Ok(made.into_iter().collect::<String>()))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_password_phrase(count: i64) -> i64 {
    if !(1..=64).contains(&count) {
        die(format!("password.passphrase: the number of words is between 1 and 64, not {count}"));
    }
    let list: Vec<&str> = include_str!("words.txt").split_whitespace().collect();
    let chosen: Vec<&str> = (0..count).map(|_| list[below(list.len() as u64) as usize]).collect();
    give(Ok(chosen.join("-")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_too_much_is_not_tried() {
        const END: &str = "$aM15713r3Xsvxbi31lqr1Q$nFNh2CVHVjNldFVKDHDlm4CbdRSCdEBsjjJxD+iCs5E";
        for (params, right) in [
            ("ln=10,r=8,p=1", true),
            ("ln=10,r=8,p=64", true),
            ("ln=10,r=8,p=65", false),
            ("ln=0,r=1,p=67108864", false),
            ("ln=0,r=1,p=1", false),
            ("ln=1,r=16777216,p=1", false),
            ("ln=63,r=1,p=1", false),
            ("ln=64,r=1,p=1", false),
            ("ln=22,r=8,p=1", false),
        ] {
            assert_eq!(read(&format!("$scrypt${params}{END}")).is_ok(), right, "{params}");
        }
        assert_eq!(Cost::Scrypt { log_n: 17, r: 8, p: 1 }.memory(), 1024 * (131072 + 1));
    }
}
