//! Key pairs and signatures: RSA, ECDSA (P-256 and P-384) and Ed25519. Keys are text in PEM.

use super::{give, job, random, shown, words};
use crate::runtime::bytes::{from_base64, from_hex, to_base64, view};
use crate::runtime::output::die;
use crate::runtime::text::Str;
use getrandom::SysRng;
use p256::ecdsa::signature::{RandomizedSigner, SignatureEncoding, Signer, Verifier};
use p256::pkcs8::der::{Decode, Document, Encode};
use p256::pkcs8::spki::SubjectPublicKeyInfoRef;
use p256::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, LineEnding, ObjectIdentifier, PrivateKeyInfoRef};
use rsa::pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey};
use rsa::traits::PublicKeyParts;
use rsa::{pkcs1v15, pss, BoxedUint};
use sha2::{Sha256, Sha384, Sha512};

const RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const EC: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const ED25519: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.112");

/// A shorter RSA key is not safe.
const RSA_BITS: u32 = 2048;

pub enum Private {
    Rsa(Box<rsa::PrivateKey>),
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
    Ed25519(ed25519_dalek::SigningKey),
}

pub enum Public {
    Rsa(rsa::PublicKey),
    P256(p256::ecdsa::VerifyingKey),
    P384(p384::ecdsa::VerifyingKey),
    Ed25519(ed25519_dalek::VerifyingKey),
}

fn wrong(why: impl std::fmt::Display) -> String {
    format!("the key is not valid: {why}")
}

fn long_enough(key: &rsa::PublicKey) -> Result<(), String> {
    let bits = key.n().bit_width();
    if bits < RSA_BITS { Err(format!("an RSA key of {bits} bits is not safe: it needs {RSA_BITS}")) } else { Ok(()) }
}

/// The kind of the first block of the text, and what it has.
fn block(pem: &str) -> Result<(String, Document), String> {
    let start = pem.find("-----BEGIN ").ok_or("the key is not text in PEM")?;
    let end = pem[start..].find("-----END ").and_then(|at| pem[start + at + 9..].find("-----").map(|more| start + at + 9 + more + 5));
    let one = &pem[start..end.ok_or_else(|| wrong("it has no end"))?];
    Document::from_pem(one).map(|(label, der)| (label.to_string(), der)).map_err(wrong)
}

impl Private {
    pub fn read(pem: &str) -> Result<Private, String> {
        let (label, der) = block(pem)?;
        Private::of(&label, der.as_bytes())?.ok_or_else(|| match &*label {
            "ENCRYPTED PRIVATE KEY" => "a private key with a password is not supported".into(),
            "EC PRIVATE KEY" => "the key must be PKCS#8 (PRIVATE KEY): `openssl pkcs8 -topk8 -nocrypt` converts it".into(),
            _ => format!("a private key was expected, not '{label}'"),
        })
    }

    fn of(label: &str, der: &[u8]) -> Result<Option<Private>, String> {
        let key = match label {
            "RSA PRIVATE KEY" => Private::Rsa(Box::new(rsa::PrivateKey::from_pkcs1_der(der).map_err(wrong)?)),
            "PRIVATE KEY" => match PrivateKeyInfoRef::from_der(der).map_err(wrong)?.algorithm.oid {
                RSA => Private::Rsa(Box::new(rsa::PrivateKey::from_pkcs8_der(der).map_err(wrong)?)),
                EC => p256::ecdsa::SigningKey::from_pkcs8_der(der)
                    .map(Private::P256)
                    .or_else(|_| p384::ecdsa::SigningKey::from_pkcs8_der(der).map(Private::P384))
                    .map_err(|_| "an ECDSA key has to be P-256 or P-384")?,
                ED25519 => Private::Ed25519(ed25519_dalek::SigningKey::from_pkcs8_der(der).map_err(wrong)?),
                other => return Err(format!("keys of type {other} are not supported")),
            },
            _ => return Ok(None),
        };
        if let Private::Rsa(key) = &key {
            long_enough(key.as_public_key())?;
        }
        Ok(Some(key))
    }

    fn public(&self) -> Public {
        match self {
            Private::Rsa(key) => Public::Rsa(key.to_public_key()),
            Private::P256(key) => Public::P256(*key.verifying_key()),
            Private::P384(key) => Public::P384(*key.verifying_key()),
            Private::Ed25519(key) => Public::Ed25519(key.verifying_key()),
        }
    }

    fn pem(&self) -> String {
        let pem = match self {
            Private::Rsa(key) => key.to_pkcs8_pem(LineEnding::LF),
            Private::P256(key) => key.to_pkcs8_pem(LineEnding::LF),
            Private::P384(key) => key.to_pkcs8_pem(LineEnding::LF),
            // without the public key, which OpenSSL before 3 does not read
            Private::Ed25519(key) => ed25519_dalek::pkcs8::KeypairBytes { secret_key: key.to_bytes(), public_key: None }.to_pkcs8_pem(LineEnding::LF),
        };
        pem.expect("a key that was made here").to_string()
    }
}

impl Public {
    /// Also of a certificate, or of a private key.
    pub fn read(pem: &str) -> Result<Public, String> {
        let (label, der) = block(pem)?;
        let der = der.as_bytes();
        match &*label {
            "PUBLIC KEY" => Public::of(der),
            "RSA PUBLIC KEY" => Public::rsa(rsa::PublicKey::from_pkcs1_der(der).map_err(wrong)?),
            "CERTIFICATE" => {
                let certificate = x509_cert::Certificate::from_der(der).map_err(wrong)?;
                Public::of(&certificate.tbs_certificate().subject_public_key_info().to_der().map_err(wrong)?)
            }
            _ => match Private::of(&label, der)? {
                Some(key) => Ok(key.public()),
                None => Err(format!("a public key was expected, not '{label}'")),
            },
        }
    }

    fn of(der: &[u8]) -> Result<Public, String> {
        match SubjectPublicKeyInfoRef::from_der(der).map_err(wrong)?.algorithm.oid {
            RSA => Public::rsa(rsa::PublicKey::from_public_key_der(der).map_err(wrong)?),
            EC => p256::ecdsa::VerifyingKey::from_public_key_der(der)
                .map(Public::P256)
                .or_else(|_| p384::ecdsa::VerifyingKey::from_public_key_der(der).map(Public::P384))
                .map_err(|_| "an ECDSA key has to be P-256 or P-384".into()),
            ED25519 => ed25519_dalek::VerifyingKey::from_public_key_der(der).map(Public::Ed25519).map_err(wrong),
            other => Err(format!("keys of type {other} are not supported")),
        }
    }

    fn rsa(key: rsa::PublicKey) -> Result<Public, String> {
        long_enough(&key)?;
        Ok(Public::Rsa(key))
    }

    fn pem(&self) -> String {
        let pem = match self {
            Public::Rsa(key) => key.to_public_key_pem(LineEnding::LF),
            Public::P256(key) => key.to_public_key_pem(LineEnding::LF),
            Public::P384(key) => key.to_public_key_pem(LineEnding::LF),
            Public::Ed25519(key) => key.to_public_key_pem(LineEnding::LF),
        };
        pem.expect("a key that was read")
    }

    /// The one that a token uses if nothing else is said.
    fn algorithm(&self) -> &'static str {
        match self {
            Public::Rsa(_) => "RS256",
            Public::P256(_) => "ES256",
            Public::P384(_) => "ES384",
            Public::Ed25519(_) => "EdDSA",
        }
    }

    /// As a JWK (RFC 7517), in JSON.
    fn jwk(&self) -> String {
        let text = |data: &[u8]| String::from_utf8(to_base64(data, true)).expect("only ASCII");
        let curve = |name: &str, point: &[u8]| {
            let (x, y) = point[1..].split_at(point.len() / 2);
            format!(r#"{{"kty":"EC","crv":"{name}","x":"{}","y":"{}"}}"#, text(x), text(y))
        };
        match self {
            Public::Rsa(key) => format!(r#"{{"kty":"RSA","n":"{}","e":"{}"}}"#, text(&key.n_bytes()), text(&key.e_bytes())),
            Public::P256(key) => curve("P-256", key.to_sec1_point(false).as_bytes()),
            Public::P384(key) => curve("P-384", key.to_sec1_point(false).as_bytes()),
            Public::Ed25519(key) => format!(r#"{{"kty":"OKP","crv":"Ed25519","x":"{}"}}"#, text(key.as_bytes())),
        }
    }

    /// From the members of a JWK: `a` is `n` or `x`, and `b` is `e` or `y`.
    fn from_jwk(kind: &str, a: &[u8], b: &[u8]) -> Result<Public, String> {
        let point = || [&[4], a, b].concat();
        match kind {
            "RSA" => {
                let number = |data: &[u8]| BoxedUint::from_be_slice(data, data.len() as u32 * 8).map_err(wrong);
                Public::rsa(rsa::PublicKey::new(number(a)?, number(b)?).map_err(wrong)?)
            }
            "P-256" => p256::ecdsa::VerifyingKey::from_sec1_bytes(&point()).map(Public::P256).map_err(wrong),
            "P-384" => p384::ecdsa::VerifyingKey::from_sec1_bytes(&point()).map(Public::P384).map_err(wrong),
            "Ed25519" => {
                let key: &[u8; 32] = a.try_into().map_err(|_| wrong("it does not have 32 bytes"))?;
                ed25519_dalek::VerifyingKey::from_bytes(key).map(Public::Ed25519).map_err(wrong)
            }
            other => Err(format!("a JWK of type '{}' is not supported", shown(other))),
        }
    }
}

// ---- signatures ----

const ALGORITHMS: &str = "RS256, RS384, RS512, PS256, PS384, PS512, ES256, ES384 or EdDSA";

fn known(what: &str, algorithm: &str) {
    if !matches!(algorithm, "RS256" | "RS384" | "RS512" | "PS256" | "PS384" | "PS512" | "ES256" | "ES384" | "EdDSA") {
        die(format!("{what}: unknown algorithm '{algorithm}': it is {ALGORITHMS}"));
    }
}

fn mismatch(algorithm: &str, key: &Public) -> String {
    let kind = match key {
        Public::Rsa(_) => "RSA",
        Public::P256(_) => "P-256",
        Public::P384(_) => "P-384",
        Public::Ed25519(_) => "Ed25519",
    };
    format!("{algorithm} does not work with a key of type {kind}")
}

/// Of ECDSA, `r | s`, as the tokens need.
fn sign(algorithm: &str, key: &Private, data: &[u8]) -> Result<Vec<u8>, String> {
    // the random numbers also hide the private key from who measures the time of RSA
    macro_rules! rsa {
        ($scheme:ident, $hash:ty, $key:expr) => {
            $scheme::SigningKey::<$hash>::new((**$key).clone()).try_sign_with_rng(&mut SysRng, data).map(|s| s.to_vec()).map_err(|e| e.to_string())?
        };
    }
    Ok(match (algorithm, key) {
        ("RS256", Private::Rsa(key)) => rsa!(pkcs1v15, Sha256, key),
        ("RS384", Private::Rsa(key)) => rsa!(pkcs1v15, Sha384, key),
        ("RS512", Private::Rsa(key)) => rsa!(pkcs1v15, Sha512, key),
        ("PS256", Private::Rsa(key)) => rsa!(pss, Sha256, key),
        ("PS384", Private::Rsa(key)) => rsa!(pss, Sha384, key),
        ("PS512", Private::Rsa(key)) => rsa!(pss, Sha512, key),
        ("ES256", Private::P256(key)) => Signer::<p256::ecdsa::Signature>::sign(key, data).to_vec(),
        ("ES384", Private::P384(key)) => Signer::<p384::ecdsa::Signature>::sign(key, data).to_vec(),
        ("EdDSA", Private::Ed25519(key)) => key.sign(data).to_vec(),
        _ => return Err(mismatch(algorithm, &key.public())),
    })
}

/// A signature of ECDSA may also be in DER, as those of OpenSSL.
fn verify(algorithm: &str, key: &Public, data: &[u8], signature: &[u8]) -> Result<bool, String> {
    macro_rules! rsa {
        ($scheme:ident, $hash:ty, $key:expr) => {
            $scheme::Signature::try_from(signature).is_ok_and(|s| $scheme::VerifyingKey::<$hash>::new($key.clone()).verify(data, &s).is_ok())
        };
    }
    macro_rules! ecdsa {
        ($curve:ident, $key:expr) => {
            $curve::ecdsa::Signature::from_slice(signature)
                .or_else(|_| $curve::ecdsa::Signature::from_der(signature))
                .is_ok_and(|s| $key.verify(data, &s).is_ok())
        };
    }
    Ok(match (algorithm, key) {
        ("RS256", Public::Rsa(key)) => rsa!(pkcs1v15, Sha256, key),
        ("RS384", Public::Rsa(key)) => rsa!(pkcs1v15, Sha384, key),
        ("RS512", Public::Rsa(key)) => rsa!(pkcs1v15, Sha512, key),
        ("PS256", Public::Rsa(key)) => rsa!(pss, Sha256, key),
        ("PS384", Public::Rsa(key)) => rsa!(pss, Sha384, key),
        ("PS512", Public::Rsa(key)) => rsa!(pss, Sha512, key),
        ("ES256", Public::P256(key)) => ecdsa!(p256, key),
        ("ES384", Public::P384(key)) => ecdsa!(p384, key),
        ("EdDSA", Public::Ed25519(key)) => ed25519_dalek::Signature::from_slice(signature).is_ok_and(|s| key.verify_strict(data, &s).is_ok()),
        _ => return Err(mismatch(algorithm, key)),
    })
}

// ---- for the modules ----

/// A job, because looking for the primes of RSA takes seconds. It gives the private key.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_generate(algorithm: Str) -> i64 {
    let name = words(algorithm);
    let key = match &*name {
        "ed25519" => Private::Ed25519(ed25519_dalek::SigningKey::from_bytes(&random())),
        "p256" => Private::P256(curve(|seed| p256::ecdsa::SigningKey::from_slice(seed).ok(), 32)),
        "p384" => Private::P384(curve(|seed| p384::ecdsa::SigningKey::from_slice(seed).ok(), 48)),
        "rsa" | "rsa-2048" => return generate_rsa(2048),
        "rsa-3072" => return generate_rsa(3072),
        "rsa-4096" => return generate_rsa(4096),
        _ => die(format!("crypto.generateKeyPair: unknown algorithm '{name}': it is ed25519, p256, p384, rsa, rsa-3072 or rsa-4096")),
    };
    job::ready(Ok(key.pem().into_bytes()))
}

unsafe fn generate_rsa(bits: usize) -> i64 {
    job::start(0, move || {
        let key = rsa::PrivateKey::new(&mut SysRng, bits).map_err(|e| format!("crypto.generateKeyPair: {e}"))?;
        Ok(Private::Rsa(Box::new(key)).pem().into_bytes())
    })
}

/// A random number that is a key of the curve: almost all are.
fn curve<K>(key: impl Fn(&[u8]) -> Option<K>, size: usize) -> K {
    loop {
        if let Some(key) = key(&random::<48>()[..size]) {
            return key;
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_public(pem: Str) -> i64 {
    give(Public::read(&words(pem)).map(|key| key.pem()))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_key_algorithm(pem: Str) -> i64 {
    give(Public::read(&words(pem)).map(|key| key.algorithm()))
}

/// Is it a public key, or a set of them, in a form that is not PEM? It is no secret. This is a second
/// check, for whom asks for HS256: not every form is known, and 32 bytes alone, as some programs write
/// those of Ed25519, can be a secret too.
fn is_public(text: &str) -> bool {
    // also inside quotes, or with them and the ends of line written as `\"` and `\n`
    let text = text.replace("\\n", "").replace("\\r", "").replace(['\\', '"', '\'', '`'], "");
    if text.contains("BEGIN ") && (text.contains("PUBLIC KEY") || text.contains("CERTIFICATE")) {
        return true;
    }
    let letters: String = text.split_whitespace().collect();
    // a JWK; `oct` is one of a secret
    if letters.contains(['{', '[']) && letters.split("kty:").skip(1).any(|kind| ["RSA", "EC", "OKP"].iter().any(|k| kind.starts_with(k))) {
        return true;
    }
    // OpenSSH: the data starts with the length and the name of the type
    let ssh = |word: &str| {
        let data = from_base64(word.as_bytes()).unwrap_or_default();
        let name = data.get(4..4 + usize::from(*data.get(3).unwrap_or(&0))).unwrap_or_default();
        data.starts_with(&[0, 0, 0]) && [&b"ssh-"[..], b"ecdsa-", b"sk-"].iter().any(|start| name.starts_with(start))
    };
    if text.split_whitespace().any(ssh) {
        return true;
    }
    // the same data as in PEM, or any of these forms, in base64 or hexadecimal
    [from_base64(letters.as_bytes()), from_hex(letters.as_bytes())].into_iter().flatten().any(|data| {
        SubjectPublicKeyInfoRef::from_der(&data).is_ok()
            || rsa::PublicKey::from_pkcs1_der(&data).is_ok()
            || x509_cert::Certificate::from_der(&data).is_ok()
            || std::str::from_utf8(&data).is_ok_and(|text| !text.is_empty() && is_public(text))
    })
}
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_is_public(text: Str) -> i64 {
    i64::from(is_public(&words(text)))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_jwk(pem: Str) -> i64 {
    give(Public::read(&words(pem)).map(|key| key.jwk()).map_err(|why| format!("crypto.jwk: {why}")))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_from_jwk(kind: Str, a: i64, b: i64) -> i64 {
    give(Public::from_jwk(&words(kind), view(a), view(b)).map(|key| key.pem()).map_err(|why| format!("crypto.fromJwk: {why}")))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_sign(algorithm: Str, pem: Str, data: i64) -> i64 {
    let algorithm = words(algorithm);
    known("crypto.sign", &algorithm);
    give(Private::read(&words(pem)).and_then(|key| sign(&algorithm, &key, view(data))).map_err(|why| format!("crypto.sign: {why}")))
}

/// 1 if it is right, 0 if it is not, -1 if the key does not serve.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_verify(algorithm: Str, pem: Str, data: i64, signature: i64) -> i64 {
    let algorithm = words(algorithm);
    known("crypto.verify", &algorithm);
    match Public::read(&words(pem)).and_then(|key| verify(&algorithm, &key, view(data), view(signature))) {
        Ok(right) => i64::from(right),
        Err(why) => {
            give::<&[u8]>(Err(format!("crypto.verify: {why}")));
            -1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::bytes::to_hex;

    #[test]
    fn a_public_key_is_not_a_secret() {
        let signer = Private::P256(p256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap());
        let pem = signer.public().pem();
        let lines: Vec<&str> = pem.lines().filter(|l| !l.starts_with('-')).collect();
        let der = from_base64(lines.concat().as_bytes()).unwrap();
        let text = |data: Vec<u8>| String::from_utf8(data).unwrap();
        let ssh = |name: &str| text(to_base64(&[&[0, 0, 0, name.len() as u8], name.as_bytes(), &[0, 0, 0, 32], &[9; 32]].concat(), false));
        for key in [
            lines.concat(),
            format!(" {}\n", lines.join("\r\n")),
            lines.join("\\n"),
            text(to_base64(&der, true)),
            text(to_hex(&der)),
            pem.replace("-----", ""),
            format!("ssh-ed25519 {} ana@example", ssh("ssh-ed25519")),
            ssh("ecdsa-sha2-nistp256"),
            r#"{ "kty": "EC", "crv": "P-256" }"#.into(),
            r#"{"keys":[{"kty":"RSA"}]}"#.into(),
            r#""{\"kty\":\"OKP\"}""#.into(),
            text(to_base64(br#"{"kty":"RSA"}"#, true)),
            text(to_base64(pem.as_bytes(), false)),
            text(to_base64(lines.concat().as_bytes(), false)),
            format!("'{}'", lines.concat()),
        ] {
            assert!(is_public(&key), "{key}");
        }
        for secret in ["secret", "ssh-tunnel of the BEGIN", "AAAA", "AAAAA3NzaA==", "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE", "{\"a\":1}", r#"{"kty":"oct","k":"c2VjcmV0"}"#, "30", "", "\u{e9}"] {
            assert!(!is_public(secret), "{secret}");
        }
        assert!(!is_public(&text(to_base64(&[0x30; 64], false))));
    }
}
