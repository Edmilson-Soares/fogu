//! UUIDs (RFC 9562).

use super::{give, random, words};
use crate::runtime::bytes::view;
use crate::runtime::text::Str;
use uuid::{Builder, Uuid, Variant};

// 0 version, 1 time in milliseconds, or -1 without one.
crate::per_thread! { static INFO: [i64; 2] = [0; 2]; }

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_uuid_random() -> i64 {
    give(Ok(Builder::from_random_bytes(random()).into_uuid().to_string()))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_uuid_ordered() -> i64 {
    give(Ok(Uuid::now_v7().to_string()))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_uuid_named(namespace: Str, name: i64) -> i64 {
    let text = words(namespace);
    let namespace = match &*text.to_ascii_lowercase() {
        "dns" => Ok(Uuid::NAMESPACE_DNS),
        "url" => Ok(Uuid::NAMESPACE_URL),
        "oid" => Ok(Uuid::NAMESPACE_OID),
        "x500" => Ok(Uuid::NAMESPACE_X500),
        other => Uuid::parse_str(other).map_err(|_| format!("crypto.uuidv5: the namespace is \"dns\", \"url\", \"oid\", \"x500\" or a UUID, not '{text}'")),
    };
    give(namespace.map(|space| Uuid::new_v5(&space, view(name)).to_string()))
}

/// The variant, or 0 if it is not a UUID.
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_uuid_info(text: Str) -> i64 {
    let text = words(text);
    give(match Uuid::parse_str(text.trim()) {
        Err(why) => Err(format!("crypto.uuidInfo: '{text}' is not a UUID: {why}")),
        Ok(id) => {
            let time = id.get_timestamp().map(|t| t.to_unix());
            *INFO.get() = [id.get_version_num() as i64, time.map_or(-1, |(s, ns)| s as i64 * 1000 + i64::from(ns) / 1_000_000)];
            Ok(match id.get_variant() {
                Variant::NCS => "ncs",
                Variant::RFC4122 => "rfc4122",
                Variant::Microsoft => "microsoft",
                _ => "future",
            })
        }
    })
}
#[no_mangle]
pub unsafe extern "C" fn fogu_crypto_uuid_part(which: i64) -> i64 {
    INFO.get()[which as usize]
}
