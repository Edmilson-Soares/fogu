//! Hashes, HMAC, encryption and random values.

use super::{give, job, random, words};
use crate::runtime::bytes::view;
use crate::runtime::output::die;
use crate::runtime::text::Str;
use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use aes_gcm::{Aes128Gcm, Aes256Gcm};
use chacha20poly1305::ChaCha20Poly1305;
use hmac::{Hmac, Mac};
use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// `$make!(Hash)` with the hash of that name.
macro_rules! with_hash {
    ($what:literal, $name:expr, $make:ident) => {
        match &*$name.to_ascii_lowercase().replace('-', "") {
            "md5" => $make!(Md5),
            "sha1" => $make!(Sha1),
            "sha256" => $make!(Sha256),
            "sha384" => $make!(Sha384),
            "sha512" => $make!(Sha512),
            _ => die(format!(concat!($what, ": unknown algorithm '{}': it is md5, sha1, sha256, sha384 or sha512"), $name)),
        }
    };
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_hash(algorithm: Str, data: i64) -> i64 {
    let (name, data) = (words(algorithm), view(data));
    macro_rules! hash {
        ($hash:ty) => {
            <$hash>::digest(data).to_vec()
        };
    }
    give(Ok(with_hash!("crypto.hash", name, hash)))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_hmac(algorithm: Str, key: i64, data: i64) -> i64 {
    let (name, key, data) = (words(algorithm), view(key), view(data));
    if key.is_empty() {
        die("crypto.hmac: the key is empty");
    }
    macro_rules! code {
        ($hash:ty) => {
            hmac::<Hmac<$hash>>(key, data)
        };
    }
    give(Ok(with_hash!("crypto.hmac", name, code)))
}

pub fn hmac<M: Mac + KeyInit>(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut code = <M as KeyInit>::new_from_slice(key).expect("a key of any length");
    code.update(data);
    code.finalize().into_bytes().to_vec()
}

/// The time does not say where they differ; the length is not a secret.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_equal(a: i64, b: i64) -> i64 {
    i64::from(bool::from(view(a).ct_eq(view(b))))
}

// ---- random ----

/// What one call may ask for: a key is 32 bytes, and more is a mistake, or a request that someone made.
const MOST: i64 = 1 << 20;

/// New bytes, or 0 and the problem. There is no other source: without the one of the system, it is an error.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_random(n: i64) -> i64 {
    give(random_bytes(n))
}

fn random_bytes(n: i64) -> Result<Vec<u8>, String> {
    if n < 0 {
        return Err(format!("crypto.randomBytes: a negative number of bytes ({n})"));
    }
    if n > MOST {
        return Err(format!("crypto.randomBytes: at most {MOST} bytes in one call, got {n}"));
    }
    let mut data = vec![0; n as usize];
    getrandom::fill(&mut data).map_err(|e| format!("crypto.randomBytes: the system gave no random bytes: {e}"))?;
    Ok(data)
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_random_int(min: i64, max: i64) -> i64 {
    if min > max {
        die(format!("crypto.randomInt: {min} is greater than {max}"));
    }
    let count = (max as u64).wrapping_sub(min as u64).wrapping_add(1); // 0: every int
    (min as u64).wrapping_add(below(count)) as i64
}

/// From 0 to `count - 1`, all with the same chance.
pub fn below(count: u64) -> u64 {
    if count == 0 {
        return u64::from_le_bytes(random());
    }
    // the last numbers would make the first remainders more likely
    let extra = (u64::MAX % count + 1) % count;
    loop {
        let n = u64::from_le_bytes(random());
        if n <= u64::MAX - extra {
            return n % count;
        }
    }
}

// ---- encryption with a key: nonce | data | tag ----

const NONCE: usize = 12;
const TAG: usize = 16;

fn with_cipher<R>(name: &str, key: &[u8], aes128: impl FnOnce(Aes128Gcm) -> R, aes256: impl FnOnce(Aes256Gcm) -> R, chacha: impl FnOnce(ChaCha20Poly1305) -> R) -> Result<R, String> {
    let done = match name {
        "aes-128-gcm" => Aes128Gcm::new_from_slice(key).map(aes128),
        "aes-256-gcm" => Aes256Gcm::new_from_slice(key).map(aes256),
        "chacha20-poly1305" => ChaCha20Poly1305::new_from_slice(key).map(chacha),
        _ => die(format!("crypto: unknown cipher '{name}': it is aes-128-gcm, aes-256-gcm or chacha20-poly1305")),
    };
    done.map_err(|_| format!("crypto: the key of {name} has {} bytes, not {}", if name == "aes-128-gcm" { 16 } else { 32 }, key.len()))
}

/// The nonce is random: with 2^32 messages for one key, the chance that two have the same is 2^-33.
fn seal<C: Aead>(cipher: &C, msg: &[u8], aad: &[u8]) -> Vec<u8> {
    let nonce: [u8; NONCE] = random();
    let own = Nonce::<C>::try_from(&nonce[..]).expect("12 bytes");
    let data = cipher.encrypt(&own, Payload { msg, aad }).unwrap_or_else(|_| die("crypto: too much data to encrypt".to_string()));
    [&nonce[..], &data].concat()
}

fn open<C: Aead>(cipher: &C, sealed: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    let (nonce, msg) = sealed.split_at_checked(NONCE)?;
    cipher.decrypt(&Nonce::<C>::try_from(nonce).ok()?, Payload { msg, aad }).ok()
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_seal(cipher: Str, key: i64, data: i64, extra: i64) -> i64 {
    let (data, extra) = (view(data), view(extra));
    give(with_cipher(&words(cipher), view(key), |c| seal(&c, data, extra), |c| seal(&c, data, extra), |c| seal(&c, data, extra)))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_open(cipher: Str, key: i64, sealed: i64, extra: i64) -> i64 {
    let (sealed, extra) = (view(sealed), view(extra));
    let opened = with_cipher(&words(cipher), view(key), |c| open(&c, sealed, extra), |c| open(&c, sealed, extra), |c| open(&c, sealed, extra));
    give(opened.and_then(|data| data.ok_or_else(|| "crypto.open: wrong key or altered data".into())))
}

// ---- encryption with a password: version | salt | what `seal` gives ----

/// The version and the salt are the extra data.
const VERSION: u8 = 2;
/// That of Fogu 0.8, without extra data: it is only read.
const OLD_VERSION: u8 = 1;
const SALT: usize = 16;

/// 64 hexadecimal digits are the key itself.
fn whole_key(secret: &str) -> Option<Zeroizing<[u8; 32]>> {
    let digits: Zeroizing<Vec<u8>> = Zeroizing::new(secret.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?);
    (digits.len() == 64).then(|| Zeroizing::new(std::array::from_fn(|i| digits[2 * i] << 4 | digits[2 * i + 1])))
}

/// What is not a key is a password: Argon2id, with the parameters of OWASP.
fn cipher_of(secret: &str, salt: &[u8]) -> Result<Aes256Gcm, String> {
    let key = match whole_key(secret) {
        Some(key) => key,
        None => {
            let mut key = Zeroizing::new([0; 32]);
            argon2::Argon2::default().hash_password_into(secret.as_bytes(), salt, &mut *key).map_err(|e| e.to_string())?;
            key
        }
    };
    Aes256Gcm::new_from_slice(&*key).map_err(|e| e.to_string())
}

/// What a password needs.
const MEMORY: u64 = argon2::Params::DEFAULT_M_COST as u64 * 1024;

/// `what`: the name of the function in the messages.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_encrypt(data: i64, secret: Str, what: Str) -> i64 {
    let (data, secret, what) = (Zeroizing::new(view(data).to_vec()), Zeroizing::new(words(secret).into_owned()), words(what).into_owned());
    // without this, a variable that nobody set would leave the data open to anyone
    if secret.is_empty() {
        die(format!("crypto.{what}: the key is empty"));
    }
    let quick = whole_key(&secret).is_some();
    let work = move || {
        let start = [&[VERSION][..], &random::<SALT>()].concat();
        let cipher = cipher_of(&secret, &start[1..]).map_err(|why| format!("crypto.{what}: {why}"))?;
        Ok([&start[..], &seal(&cipher, &data, &start)].concat())
    };
    if quick { job::ready(work()) } else { job::start(MEMORY, work) }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_decrypt(sealed: i64, secret: Str, what: Str) -> i64 {
    let (sealed, secret, what) = (view(sealed).to_vec(), Zeroizing::new(words(secret).into_owned()), words(what).into_owned());
    // an error, as a wrong one: it may be what a user wrote
    if secret.is_empty() {
        return job::ready(Err(format!("crypto.{what}: the key is empty")));
    }
    if sealed.len() < 1 + SALT + NONCE + TAG || ![VERSION, OLD_VERSION].contains(&sealed[0]) {
        return job::ready(Err(format!("crypto.{what}: the data was not made by crypto.encrypt or crypto.encryptFile")));
    }
    let quick = whole_key(&secret).is_some();
    let work = move || {
        let (start, rest) = sealed.split_at(1 + SALT);
        let cipher = cipher_of(&secret, &start[1..]).map_err(|why| format!("crypto.{what}: {why}"))?;
        open(&cipher, rest, if start[0] == VERSION { start } else { &[] }).ok_or_else(|| format!("crypto.{what}: wrong key or corrupted data"))
    };
    if quick { job::ready(work()) } else { job::start(MEMORY, work) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_number_is_possible() {
        let mut seen = [0; 5];
        for _ in 0..1000 {
            seen[below(5) as usize] += 1;
        }
        assert!(seen.iter().all(|n| *n > 100), "{seen:?}");
        assert_eq!(below(1), 0);
    }

    #[test]
    fn a_key_or_a_password() {
        assert_eq!(whole_key(&"0f".repeat(32)).as_deref(), Some(&[15; 32]));
        assert_eq!(whole_key(&"0f".repeat(31)), None);
        assert_eq!(whole_key(&"zz".repeat(32)), None);
        assert_eq!(whole_key(&"é".repeat(64)), None);
    }
}
