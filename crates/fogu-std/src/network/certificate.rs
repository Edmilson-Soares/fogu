//! The certificates of `fogu:tls`: what one says, and one for development.

use super::tls::{give, item, tell, text, Done};
use crate::base::time;
use crate::buffer::Buffer;
use crate::runtime::bytes::view;
use crate::runtime::text::Str;
use p256::ecdsa::{DerSignature, SigningKey};
use p256::pkcs8::EncodePrivateKey;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use std::str::FromStr;
use std::time::Duration;
use x509_cert::builder::profile::BuilderProfile;
use x509_cert::builder::{self, Builder, CertificateBuilder};
use x509_cert::der::asn1::{GeneralizedTime, Ia5String, ObjectIdentifier, Uint};
use x509_cert::der::oid::db::DB;
use x509_cert::der::pem::LineEnding;
use x509_cert::der::{Decode, Encode, EncodePem};
use x509_cert::ext::pkix::name::GeneralName;
use x509_cert::ext::pkix::{BasicConstraints, ExtendedKeyUsage, SubjectAltName};
use x509_cert::ext::{Extension, ToExtension};
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::{SubjectPublicKeyInfo, SubjectPublicKeyInfoOwned, SubjectPublicKeyInfoRef};
use x509_cert::time::{Time, Validity};
use x509_cert::{Certificate, TbsCertificate};

const DAY: i64 = 86_400;
const COMMON_NAME: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.4.3");

// ---- what one says ----

fn hex(b: &[u8], between: &str) -> String {
    b.iter().map(|c| format!("{c:02x}")).collect::<Vec<_>>().join(between)
}
fn iso(seconds: i64) -> String {
    let mut out = Buffer::new();
    time::format(&mut out, seconds * 1000, 0, b"%Y-%m-%dT%H:%M:%SZ");
    String::from_utf8_lossy(&out.0).into_owned()
}

/// The parts in their order: `C=PT, O=Example, CN=example.com`.
fn name_text(name: &Name) -> String {
    let part = |a: &x509_cert::attr::AttributeTypeAndValue| {
        let key = match DB.find_names_for_oid(a.oid).min_by_key(|name| name.len()) {
            Some(short) if short.len() <= 3 => short.to_uppercase(),
            Some(long) => long.to_string(),
            None => a.oid.to_string(),
        };
        format!("{key}={}", String::from_utf8_lossy(a.value.value()))
    };
    name.iter().map(part).collect::<Vec<_>>().join(", ")
}

fn alternative(name: &GeneralName) -> Option<String> {
    Some(match name {
        GeneralName::DnsName(n) => n.to_string(),
        GeneralName::IpAddress(b) => match b.as_bytes() {
            b if b.len() == 4 => IpAddr::from(<[u8; 4]>::try_from(b).ok()?).to_string(),
            b => IpAddr::from(<[u8; 16]>::try_from(b).ok()?).to_string(),
        },
        GeneralName::Rfc822Name(n) => format!("email:{n}"),
        GeneralName::UniformResourceIdentifier(n) => format!("uri:{n}"),
        _ => return None,
    })
}

fn key_bits(key: &SubjectPublicKeyInfoOwned) -> usize {
    let bytes = key.subject_public_key.raw_bytes();
    // an RSA key is its modulus and its exponent
    if let Ok(rsa) = Vec::<Uint>::from_der(bytes) {
        let modulus = rsa.first().map_or(&[][..], |n| n.as_bytes());
        return modulus.len() * 8 - modulus.first().map_or(0, |b| b.leading_zeros() as usize);
    }
    // the one of a curve has two coordinates after a 4, or is only one
    match bytes {
        [4, point @ ..] => (point.len() * 4).min(521),
        point => point.len() * 8,
    }
}

/// The items are the subject, its common name, the issuer, the serial number, the two dates, the signature, the
/// type of key, its bits, the days left, SHA-256, if it expired, if it signs itself, if it is an authority (these
/// three are 1 or nothing), and then the other names.
fn describe(data: &[u8]) -> Done<Vec<String>> {
    let wrong = |_| "it is not a valid certificate".to_string();
    let der = if data.starts_with(b"-----BEGIN") || data.windows(11).any(|w| w == b"\n-----BEGIN") {
        CertificateDer::from_pem_slice(data).map_err(|_| "it has no certificate in PEM")?
    } else {
        CertificateDer::from(data)
    };
    let all = Certificate::from_der(&der).map_err(wrong)?;
    let c = all.tbs_certificate();
    let oid = |oid: &ObjectIdentifier| DB.by_oid(oid).map_or_else(|| oid.to_string(), str::to_string);
    let common = c.subject().iter().find(|a| a.oid == COMMON_NAME).map(|a| String::from_utf8_lossy(a.value.value()).into_owned());
    let seconds = |t: Time| t.to_unix_duration().as_secs() as i64;
    let (from, to, now) = (seconds(c.validity().not_before), seconds(c.validity().not_after), time::fogu_time_now() / 1000);
    let yes = |b: bool| if b { "1".to_string() } else { String::new() };
    let is_authority = matches!(c.get_extension::<BasicConstraints>(), Ok(Some((_, b))) if b.ca);
    let mut items = vec![
        name_text(c.subject()),
        common.unwrap_or_default(),
        name_text(c.issuer()),
        hex(c.serial_number().as_bytes(), ":"),
        iso(from),
        iso(to),
        oid(&all.signature_algorithm().oid),
        oid(&c.subject_public_key_info().algorithm.oid),
        key_bits(c.subject_public_key_info()).to_string(),
        (to - now).div_euclid(DAY).to_string(),
        hex(&Sha256::digest(&der), ""),
        yes(now > to),
        yes(c.subject() == c.issuer()),
        yes(is_authority),
    ];
    if let Ok(Some((_, names))) = c.get_extension::<SubjectAltName>() {
        items.extend(names.0.iter().filter_map(alternative));
    }
    Ok(items)
}

/// Of a certificate in PEM or in DER.
#[no_mangle]
pub unsafe extern "C" fn fogu_tls_describe(data: i64) -> i64 {
    tell(describe(view(data)).map(give))
}
/// An item that is a number.
#[no_mangle]
pub unsafe extern "C" fn fogu_tls_number(i: i64) -> i64 {
    item(i).parse().unwrap_or(0)
}

// ---- one for development ----

/// For servers and for clients. Without saying that it is an authority, so that it can be in `ca` and in `cert`.
struct Own {
    name: Name,
    alternatives: Vec<GeneralName>,
}
impl BuilderProfile for Own {
    fn get_issuer(&self, subject: &Name) -> Name {
        subject.clone()
    }
    fn get_subject(&self) -> Name {
        self.name.clone()
    }
    fn build_extensions(&self, _: SubjectPublicKeyInfoRef, _: SubjectPublicKeyInfoRef, tbs: &TbsCertificate) -> builder::Result<Vec<Extension>> {
        const USES: [ObjectIdentifier; 2] = [ObjectIdentifier::new_unwrap("1.3.6.1.5.5.7.3.1"), ObjectIdentifier::new_unwrap("1.3.6.1.5.5.7.3.2")];
        Ok(vec![
            SubjectAltName(self.alternatives.clone()).to_extension(tbs.subject(), &[])?,
            ExtendedKeyUsage(USES.to_vec()).to_extension(tbs.subject(), &[])?,
        ])
    }
}

fn self_signed(names: &[&str], days: i64) -> Done<[String; 2]> {
    let (cert, key) = signed_by_itself(names, days)?;
    let pem = cert.to_pem(LineEnding::LF).map_err(|e| fail(&e))?;
    Ok([pem, key.to_pkcs8_pem(LineEnding::LF).map_err(|e| fail(&e))?.to_string()])
}

/// One for a connection whose sides know the print of the other, and not its name. With its key, in DER.
pub fn own() -> Done<(Vec<u8>, Vec<u8>)> {
    let (cert, key) = signed_by_itself(&["fogu"], 30)?;
    Ok((cert.to_der().map_err(|e| fail(&e))?, key.to_pkcs8_der().map_err(|e| fail(&e))?.as_bytes().to_vec()))
}

fn fail(e: &dyn std::fmt::Display) -> String {
    format!("selfSigned: {e}")
}

fn signed_by_itself(names: &[&str], days: i64) -> Done<(Certificate, SigningKey)> {
    let first = names.first().ok_or("selfSigned: there is no name")?;
    if !(1..=36_500).contains(&days) {
        return Err("selfSigned: the days are from 1 to 36500".into());
    }
    let alternative = |name: &&str| {
        if let Ok(ip) = name.parse::<IpAddr>() {
            return Ok(GeneralName::from(ip));
        }
        let valid = !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"-._*".contains(&c));
        let name = valid.then(|| Ia5String::new(name.as_bytes()).ok()).flatten().map(GeneralName::DnsName);
        name.ok_or_else(|| "selfSigned: a name has letters without accents, digits, `-` and `.`, or is an IP address".to_string())
    };
    let alternatives = names.iter().map(alternative).collect::<Result<Vec<_>, _>>()?;
    let key = loop {
        // almost any 32 bytes are a key
        if let Ok(key) = SigningKey::from_slice(&random::<32>()?) {
            break key;
        }
    };
    let today = Duration::from_secs((time::fogu_time_now() / 1000 / DAY * DAY) as u64);
    let at = |t: Duration| GeneralizedTime::from_unix_duration(t).map(Time::GeneralTime).map_err(|e| fail(&e));
    let day = Duration::from_secs(DAY as u64);
    // from yesterday: not every clock is right
    let validity = Validity::new(at(today - day)?, at(today + day * days as u32)?);
    let serial = SerialNumber::new(&random::<16>()?).map_err(|e| fail(&e))?;
    let name = Name::from_str(&format!("CN={first}")).map_err(|e| fail(&e))?;
    let public = SubjectPublicKeyInfo::from_key(key.verifying_key()).map_err(|e| fail(&e))?;
    let builder = CertificateBuilder::new(Own { name, alternatives }, serial, validity, public).map_err(|e| fail(&e))?;
    let cert = builder.build::<_, DerSignature>(&key).map_err(|e| fail(&e))?;
    Ok((cert, key))
}

fn random<const N: usize>() -> Done<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|e| format!("selfSigned: {e}"))?;
    Ok(bytes)
}

/// One name in each line. The items are the certificate and its key, in PEM.
#[no_mangle]
pub unsafe extern "C" fn fogu_tls_self_signed(names: Str, days: i64) -> i64 {
    let names = text(names);
    tell(self_signed(&names.lines().collect::<Vec<_>>(), days).map(give))
}
