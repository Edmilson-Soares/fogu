//! Hashes, HMAC, encryption and random values.

use super::{fill_random, give, job, random, words};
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
    let (name, data) = (words(algorithm), view(data));
    macro_rules! code {
        ($hash:ty) => {
            hmac::<Hmac<$hash>>(view(key), data)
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
    i64::from(bool::from((*view(a)).ct_eq(view(b))))
}

// ---- random ----

const MOST: i64 = 1 << 20;

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_random(n: i64) -> i64 {
    if !(1..=MOST).contains(&n) {
        die(format!("crypto.randomBytes: the size is between 1 and {MOST}, not {n}"));
    }
    let mut data = vec![0; n as usize];
    fill_random(&mut data);
    give(Ok(data))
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

/// The nonce is new each time, so that a key is never used twice with the same one.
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
    let (data, extra) = (&*view(data), &*view(extra));
    give(with_cipher(&words(cipher), view(key), |c| seal(&c, data, extra), |c| seal(&c, data, extra), |c| seal(&c, data, extra)))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_open(cipher: Str, key: i64, sealed: i64, extra: i64) -> i64 {
    let (sealed, extra) = (&*view(sealed), &*view(extra));
    let opened = with_cipher(&words(cipher), view(key), |c| open(&c, sealed, extra), |c| open(&c, sealed, extra), |c| open(&c, sealed, extra));
    give(opened.and_then(|data| data.ok_or_else(|| "crypto.open: wrong key or altered data".into())))
}

// ---- encryption with a password, in the format of Fogu 0.8: version | salt | what `seal` gives ----

const VERSION: u8 = 1;
const SALT: usize = 16;

/// 64 hexadecimal digits are the key itself.
fn whole_key(secret: &str) -> Option<[u8; 32]> {
    let digits: Vec<u8> = secret.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
    (digits.len() == 64).then(|| std::array::from_fn(|i| digits[2 * i] << 4 | digits[2 * i + 1]))
}

/// What is not a key is a password: Argon2id, with the parameters of OWASP.
fn cipher_of(secret: &str, salt: &[u8]) -> Aes256Gcm {
    let key = whole_key(secret).unwrap_or_else(|| {
        let mut key = [0; 32];
        argon2::Argon2::default().hash_password_into(secret.as_bytes(), salt, &mut key).expect("a salt of 16 bytes");
        key
    });
    Aes256Gcm::new(&key.into())
}

/// `what`: the name of the function in the messages.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_encrypt(data: i64, secret: Str, what: Str) -> i64 {
    let (data, secret) = (view(data).to_vec(), words(secret).into_owned());
    if secret.is_empty() {
        die(format!("crypto.{}: the key is empty", words(what)));
    }
    let quick = whole_key(&secret).is_some();
    let work = move || {
        let salt: [u8; SALT] = random();
        Ok([&[VERSION], &salt[..], &seal(&cipher_of(&secret, &salt), &data, &[])].concat())
    };
    if quick { job::ready(work()) } else { job::start(work) }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_decrypt(sealed: i64, secret: Str, what: Str) -> i64 {
    let (sealed, secret, what) = (view(sealed).to_vec(), words(secret).into_owned(), words(what).into_owned());
    if sealed.len() < 1 + SALT + NONCE + TAG || sealed[0] != VERSION {
        return job::ready(Err(format!("crypto.{what}: the data was not made by crypto.encrypt or crypto.encryptFile")));
    }
    let quick = whole_key(&secret).is_some();
    let work = move || {
        let (salt, rest) = sealed[1..].split_at(SALT);
        open(&cipher_of(&secret, salt), rest, &[]).ok_or_else(|| format!("crypto.{what}: wrong key or corrupted data"))
    };
    if quick { job::ready(work()) } else { job::start(work) }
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
        assert_eq!(whole_key(&"0f".repeat(32)), Some([15; 32]));
        assert_eq!(whole_key(&"0f".repeat(31)), None);
        assert_eq!(whole_key(&"zz".repeat(32)), None);
        assert_eq!(whole_key(&"é".repeat(64)), None);
    }
}
