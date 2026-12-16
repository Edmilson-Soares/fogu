//! `fogu:tls`: TLS 1.2 and 1.3 with `rustls`, over the connections of `fogu:net`.

use rustls::crypto::CryptoProvider;

/// The cryptography: only this function chooses it.
fn provider() -> CryptoProvider {
    #[allow(deprecated)] // it warns that `ring` has no post-quantum key exchange
    rustls::crypto::ring::default_provider()
}

#[no_mangle]
pub extern "C" fn fogu_tls_ciphers() -> i64 {
    provider().cipher_suites.len() as i64
}
