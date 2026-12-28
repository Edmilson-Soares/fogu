//! `fogu:tls`: TLS 1.2 and 1.3 with `rustls`, over the connections of `fogu:net`. `rustls` only turns bytes
//! into others: the waits are those of `net.rs`, which gives the turn to the other tasks.

use super::net::{self, Layer};
use super::roots;
use crate::base::time;
use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::bytes::new as new_bytes;
use crate::runtime::text::{bytes, Str};
use crate::system::reason;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::WebPkiClientVerifier;
use rustls::{
    AlertDescription, CertificateError, ClientConfig, ClientConnection, Connection, DigitallySignedStruct, Error, ExtendedKeyPurpose, InvalidMessage,
    ProtocolVersion, RootCertStore, ServerConfig, ServerConnection, SignatureScheme,
};
use socket2::Socket;
use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read, Write};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

pub(super) type Done<T> = Result<T, String>;

// what the module copies right after the call, before any other task runs
per_thread! { static ITEMS: Vec<Buffer> = Vec::new(); }
per_thread! { static PEER: Vec<u8> = Vec::new(); }
per_thread! { static PROBLEM: Buffer = Buffer::new(); }

#[no_mangle]
pub unsafe extern "C" fn fogu_tls_item(i: i64) -> Str {
    ITEMS.get()[i as usize].pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_tls_item_count() -> i64 {
    ITEMS.get().len() as i64
}
/// The certificate of the other side; no bytes if it did not show one.
#[no_mangle]
pub unsafe extern "C" fn fogu_tls_peer() -> i64 {
    new_bytes(PEER.get())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_tls_problem() -> Str {
    PROBLEM.get().pointer()
}

pub(super) fn give(items: impl IntoIterator<Item = String>) {
    *unsafe { ITEMS.get() } = items.into_iter().map(|t| Buffer(t.into_bytes())).collect();
}
pub(super) fn item(i: i64) -> &'static str {
    std::str::from_utf8(&unsafe { ITEMS.get() }[i as usize].0).unwrap_or_default()
}
/// 1, or 0 and the problem.
pub(super) fn tell(done: Done<()>) -> i64 {
    match done {
        Ok(()) => 1,
        Err(why) => {
            unsafe { PROBLEM.get() }.set(why);
            0
        }
    }
}
pub(super) unsafe fn text(s: Str) -> String {
    String::from_utf8_lossy(bytes(s)).into_owned()
}

/// The cryptography: only this function chooses it.
fn provider() -> Arc<CryptoProvider> {
    static PROVIDER: OnceLock<Arc<CryptoProvider>> = OnceLock::new();
    #[allow(deprecated)] // the warning is that `ring` has no post-quantum key exchange
    PROVIDER.get_or_init(|| Arc::new(rustls::crypto::ring::default_provider())).clone()
}

// ---- certificates and keys ----

/// The longest text that can be the name of a file.
const LONGEST_PATH: usize = 4096;

/// The text itself, or what the file has. It can be a key, also one that looks like the name of a file (base64
/// has `/`): an error never shows it. A text with lines, or a long one, is never taken for the name of a file.
fn pem(given: &str, what: &str) -> Done<String> {
    if given.contains("-----BEGIN") {
        return Ok(given.to_string());
    }
    if given.contains(['\n', '\r']) || given.len() > LONGEST_PATH {
        return Err(format!("{what}: not PEM text (no -----BEGIN line) and not a file"));
    }
    std::fs::read_to_string(given).map_err(|e| match e.kind() {
        ErrorKind::NotFound => format!("{what}: not PEM text, and no such file"),
        _ => format!("{what}: not PEM text, and it could not be read as a file: {}", reason(&e)),
    })
}

fn certificates(pem: &str, what: &str) -> Done<Vec<CertificateDer<'static>>> {
    let all: Result<Vec<_>, _> = CertificateDer::pem_slice_iter(pem.as_bytes()).collect();
    let all = all.map_err(|_| format!("{what}: it is not valid PEM"))?;
    if all.is_empty() { Err(format!("{what}: it has no certificate in PEM")) } else { Ok(all) }
}

/// The certificate to show, with those between it and the authority, and its key.
fn identity(cert: &str, key: &str) -> Done<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let private = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|_| {
        let locked = key.contains("ENCRYPTED");
        format!("key: {}", if locked { "a private key with a password is not supported" } else { "it has no private key in PEM" })
    })?;
    let certificates = certificates(cert, "cert")?;
    // what is inside the PEM is read here, so that the error says that it is the key
    if provider().key_provider.load_private_key(private.clone_key()).is_err() {
        return Err("key: it is not a private key that can be read: it has to be RSA, ECDSA (P-256 or P-384) or Ed25519".into());
    }
    Ok((certificates, private))
}

fn authorities(pem: &str) -> Done<RootCertStore> {
    let mut store = RootCertStore::empty();
    for one in certificates(pem, "ca")? {
        store.add(one).map_err(|e| format!("ca: {}", explain(&e)))?;
    }
    Ok(store)
}

/// The authorities that this system trusts. They are read by a thread of their own (the keychain of macOS takes
/// from 0.5 to 2 s), which `fogu_tls_warm` starts before the connection is made, and once they are there they are
/// kept. A failure is not kept: the next connection tries again.
enum Load {
    Idle,
    Busy,
    Ready(Arc<RootCertStore>),
    Failed(String),
}
static LOAD: Mutex<Load> = Mutex::new(Load::Idle);

fn load() -> MutexGuard<'static, Load> {
    LOAD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Starts to read them, if nobody is reading them and they are not there.
fn start_system_authorities() {
    let mut state = load();
    if matches!(*state, Load::Idle | Load::Failed(_)) {
        *state = Load::Busy;
        let started = std::thread::Builder::new().name("fogu-tls-authorities".into()).spawn(|| {
            let read = read_system_authorities();
            *load() = match read {
                Ok(store) => Load::Ready(Arc::new(store)),
                Err(why) => Load::Failed(why),
            };
        });
        if let Err(e) = started {
            *state = Load::Failed(format!("could not start to read the authorities of the system: {e}"));
        }
    }
}

/// The program will need them soon: a client of https is about to connect.
#[no_mangle]
pub extern "C" fn fogu_tls_warm() {
    start_system_authorities();
}

/// Waits for them until `deadline`, giving the turn to the other tasks.
fn system_authorities(deadline: Option<Instant>) -> Done<Arc<RootCertStore>> {
    start_system_authorities();
    loop {
        match &*load() {
            Load::Ready(store) => return Ok(store.clone()),
            Load::Failed(why) => return Err(why.clone()),
            Load::Idle | Load::Busy => {}
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err("timed out while reading the authorities of the system".into());
        }
        unsafe { crate::runtime::task::sleep(5) };
    }
}

fn read_system_authorities() -> Done<RootCertStore> {
    let mut store = RootCertStore::empty();
    if let Some(given) = roots::from_environment()? {
        store.add_parsable_certificates(given);
        if store.is_empty() {
            return Err("SSL_CERT_FILE, SSL_CERT_DIR: none of their certificates is of an authority that can be used".into());
        }
        return Ok(store);
    }
    // the ones that are too old to be understood do not take the others with them
    store.add_parsable_certificates(roots::installed()?);
    if store.is_empty() {
        return Err("this system has no certificates of authorities: install them (`ca-certificates` on Linux), or say in SSL_CERT_FILE which file has them".into());
    }
    Ok(store)
}

// ---- the two sides ----

/// Accepts any certificate. The server still has to have its key.
#[derive(Debug)]
struct Anyone;

impl ServerCertVerifier for Anyone {
    fn verify_server_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, signed, &provider().signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, signed, &provider().signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider().signature_verification_algorithms.supported_schemes()
    }
}

/// What a client asks for, with the files already read.
#[derive(Clone, PartialEq)]
struct Client {
    ca: String,
    /// Trusts `ca` and also the authorities of the system.
    also_system: bool,
    cert: String,
    key: String,
    alpn: String,
    insecure: bool,
}

/// One protocol in each line.
fn protocols(alpn: &str) -> Vec<Vec<u8>> {
    alpn.lines().map(|p| p.as_bytes().to_vec()).collect()
}

/// The same one for the same options: it has the sessions that the servers let resume.
fn client_config(c: Client, deadline: Option<Instant>) -> Done<Arc<ClientConfig>> {
    const MOST: usize = 8;
    static LAST: Mutex<Vec<(Client, Arc<ClientConfig>)>> = Mutex::new(Vec::new());
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = last.iter().position(|(made, _)| *made == c) {
            let found = last.remove(n);
            let config = found.1.clone();
            last.push(found);
            return Ok(config);
        }
    }
    // not with the lock: it can wait for the authorities of the system
    let (config, whole) = new_client_config(&c, deadline)?;
    let config = Arc::new(config);
    // one without the authorities of the system, which failed, is not kept: the next one tries again
    if whole {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.len() == MOST {
            last.remove(0);
        }
        last.push((c, config.clone()));
    }
    Ok(config)
}

/// And whether it has all the authorities that it asked for.
fn new_client_config(c: &Client, deadline: Option<Instant>) -> Done<(ClientConfig, bool)> {
    let mut whole = true;
    let builder = ClientConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().map_err(|e| explain(&e))?;
    let builder = if c.insecure {
        builder.dangerous().with_custom_certificate_verifier(Arc::new(Anyone))
    } else {
        let mut roots = if c.ca.is_empty() { RootCertStore::empty() } else { authorities(&c.ca)? };
        if c.ca.is_empty() || c.also_system {
            match system_authorities(deadline) {
                Ok(system) => roots.roots.extend_from_slice(&system.roots),
                Err(why) if roots.is_empty() => return Err(why),
                Err(_) => whole = false,
            }
        }
        builder.with_root_certificates(roots)
    };
    let mut config = if c.cert.is_empty() && c.key.is_empty() {
        builder.with_no_client_auth()
    } else {
        let (cert, key) = identity(&c.cert, &c.key)?;
        builder.with_client_auth_cert(cert, key).map_err(|e| explain(&e))?
    };
    config.alpn_protocols = protocols(&c.alpn);
    Ok((config, whole))
}

/// `optional`: who has no certificate also enters.
fn server_config(cert: &str, key: &str, ca: &str, optional: bool, alpn: &str) -> Done<ServerConfig> {
    if cert.is_empty() || key.is_empty() {
        return Err("a server needs `cert` and `key`".into());
    }
    if ca.is_empty() && optional {
        return Err("to ask for the certificate of a client, `ca` says who signs it".into());
    }
    let (cert, key) = identity(&pem(cert, "cert")?, &pem(key, "key")?)?;
    let builder = ServerConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().map_err(|e| explain(&e))?;
    let builder = if ca.is_empty() {
        builder.with_no_client_auth()
    } else {
        let roots = Arc::new(authorities(&pem(ca, "ca")?)?);
        let verifier = WebPkiClientVerifier::builder_with_provider(roots, provider());
        let verifier = if optional { verifier.allow_unauthenticated() } else { verifier };
        builder.with_client_cert_verifier(verifier.build().map_err(|e| format!("ca: {e}"))?)
    };
    let mut config = builder.with_single_cert(cert, key).map_err(|e| explain(&e))?;
    config.alpn_protocols = protocols(alpn);
    Ok(config)
}

// ---- what is wrong, for who runs the program ----

fn day(t: &UnixTime) -> String {
    let mut out = Buffer::new();
    time::format(&mut out, t.as_secs() as i64 * 1000, 0, b"%Y-%m-%d");
    String::from_utf8_lossy(&out.0).into_owned()
}

fn explain(e: &Error) -> String {
    match e {
        Error::InvalidCertificate(e) => explain_certificate(e),
        Error::NoCertificatesPresented => "the client did not show a certificate".into(),
        Error::InvalidMessage(InvalidMessage::InvalidContentType) => "the other side does not speak TLS".into(),
        Error::PeerIncompatible(_) => "there is no version or cipher of TLS that both sides have: it has to be 1.2 or 1.3".into(),
        Error::InconsistentKeys(_) => "the key is not the one of the certificate".into(),
        Error::NoApplicationProtocol => "there is no protocol (ALPN) that both sides have".into(),
        Error::AlertReceived(alert) => match alert {
            AlertDescription::UnknownCA | AlertDescription::BadCertificate | AlertDescription::CertificateUnknown => {
                "the other side does not trust the certificate of this one".into()
            }
            AlertDescription::CertificateExpired => "the other side says that the certificate of this one expired".into(),
            AlertDescription::CertificateRequired => "the server asks for a certificate of the client".into(),
            AlertDescription::HandshakeFailure => {
                "the other side refused the connection: it may only have TLS 1.0 or 1.1 (here there are only 1.2 and 1.3), need another cipher, or ask for a certificate of the client".into()
            }
            AlertDescription::ProtocolVersion => "there is no version of TLS that both sides have: the other side may only have TLS 1.0 or 1.1, and here there are only 1.2 and 1.3".into(),
            AlertDescription::NoApplicationProtocol => "there is no protocol (ALPN) that both sides have".into(),
            AlertDescription::UnrecognisedName => "the server does not have that name".into(),
            AlertDescription::Unknown(n) => format!("the other side refused the connection (unknown alert {n})"),
            other => format!("the other side refused the connection ({})", words(&format!("{other:?}"))),
        },
        Error::InvalidMessage(InvalidMessage::MessageTooLarge) => "the other side sent a TLS record that is too large".into(),
        Error::InvalidMessage(InvalidMessage::HandshakePayloadTooLarge | InvalidMessage::CertificatePayloadTooLarge) => {
            "the other side sent a handshake message that is too large (its certificates may have more than 64 KiB): it was refused".into()
        }
        Error::InvalidMessage(other) => format!("the other side sent a TLS message that is not valid ({})", words(&format!("{other:?}"))),
        Error::InappropriateMessage { .. } | Error::InappropriateHandshakeMessage { .. } => "the other side sent a TLS message out of order".into(),
        Error::PeerMisbehaved(why) => format!("the other side broke the rules of TLS ({})", words(&format!("{why:?}"))),
        Error::PeerSentOversizedRecord => "the other side sent a TLS record that is too large".into(),
        Error::DecryptError => "a TLS message could not be decrypted: it was damaged or changed on the way".into(),
        Error::EncryptError => "a TLS message could not be encrypted".into(),
        Error::UnsupportedNameType => "the name of the server is not of a kind that TLS supports".into(),
        Error::HandshakeNotComplete => "TLS has not started yet".into(),
        Error::FailedToGetCurrentTime => "TLS could not read the clock of the system".into(),
        Error::FailedToGetRandomBytes => "TLS could not get random bytes from the system".into(),
        Error::InvalidCertRevocationList(why) => format!("the list of revoked certificates (CRL) is not valid ({})", words(&format!("{why:?}"))),
        Error::InvalidEncryptedClientHello(why) => format!("the encrypted client hello (ECH) failed ({})", words(&format!("{why:?}"))),
        Error::General(why) => format!("TLS: {why}"),
        other => format!("TLS: {other}"),
    }
}

fn explain_certificate(e: &CertificateError) -> String {
    match e {
        CertificateError::UnknownIssuer => "the certificate is not signed by an authority that is trusted".into(),
        CertificateError::Expired => "the certificate expired".into(),
        CertificateError::ExpiredContext { not_after, .. } => format!("the certificate expired on {}", day(not_after)),
        CertificateError::NotValidYet => "the certificate is not valid yet".into(),
        CertificateError::NotValidYetContext { not_before, .. } => format!("the certificate is only valid from {}: is the clock right?", day(not_before)),
        CertificateError::NotValidForName => "the certificate is for another name".into(),
        CertificateError::NotValidForNameContext { expected, presented } => {
            // as `DnsName("a.b")` and `IpAddress(127.0.0.1)`; an IPv6 address as people write it (`::1`, not `0::1`)
            let name = |p: &String| {
                let inside = p.split_once('(').map_or(p.as_str(), |p| p.1.trim_end_matches(')')).trim_matches('"');
                inside.parse::<std::net::IpAddr>().map_or_else(|_| inside.to_string(), |ip| ip.to_string())
            };
            let names: Vec<String> = presented.iter().take(5).map(name).collect();
            let names = if names.is_empty() { "nothing".into() } else { names.join(", ") };
            format!("the certificate is for {names}, not for {}", expected.to_str())
        }
        CertificateError::Revoked => "the certificate was revoked".into(),
        CertificateError::InvalidPurposeContext { required: ExtendedKeyPurpose::ServerAuth, .. } => {
            "the certificate is not for a server: its extended key usage (EKU) does not have serverAuth".into()
        }
        CertificateError::InvalidPurposeContext { required: ExtendedKeyPurpose::ClientAuth, .. } => {
            "the certificate is not for a client: its extended key usage (EKU) does not have clientAuth".into()
        }
        CertificateError::InvalidPurpose | CertificateError::InvalidPurposeContext { .. } => {
            "the certificate is not for this use: its extended key usage (EKU) does not allow it".into()
        }
        CertificateError::BadSignature => "the signature of the certificate is wrong".into(),
        CertificateError::BadEncoding => "the certificate is damaged: its content is not valid DER".into(),
        CertificateError::UnhandledCriticalExtension => "the certificate has a critical extension that is not understood".into(),
        #[allow(deprecated)]
        CertificateError::UnsupportedSignatureAlgorithm
        | CertificateError::UnsupportedSignatureAlgorithmContext { .. }
        | CertificateError::UnsupportedSignatureAlgorithmForPublicKeyContext { .. } => {
            "the certificate is signed with an algorithm that is not supported".into()
        }
        CertificateError::Other(e) if e.to_string().contains("CaUsedAsEndEntity") => {
            "the certificate is the one of an authority, not of a server (made with `CA:TRUE`)".into()
        }
        other => format!("the certificate is not valid ({})", words(&format!("{other:?}"))),
    }
}

/// `SomeThing(..)` as `some thing`, for the errors that have no text of their own.
fn words(name: &str) -> String {
    let name = name.split(['(', ' ', '{']).next().unwrap_or(name);
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

// ---- a connection ----

struct Session {
    state: Mutex<State>,
}
struct State {
    tls: Connection,
    /// Nothing more can be written.
    finished: bool,
    /// TLS failed, and its alert went to the other side.
    failed: bool,
}

/// The socket as `rustls` wants it.
struct Wire<'a>(&'a Socket);

impl Read for Wire<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.0.read(into)
    }
}
impl Write for Wire<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        net::send_some(self.0, data)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl State {
    fn send(&mut self, socket: &Socket) -> io::Result<()> {
        while self.tls.wants_write() {
            self.tls.write_tls(&mut Wire(socket))?;
        }
        Ok(())
    }
    fn understand(&mut self, socket: &Socket) -> io::Result<rustls::IoState> {
        self.tls.process_new_packets().map_err(|e| {
            // the other side also wants to know why
            let _ = self.send(socket);
            self.failed = true;
            io::Error::other(explain(&e))
        })
    }
    /// False: the connection ended, and TLS did not.
    fn receive(&mut self, socket: &Socket) -> io::Result<bool> {
        Ok(self.tls.read_tls(&mut Wire(socket))? > 0)
    }
}

impl Session {
    fn new(tls: Connection) -> Arc<Session> {
        Arc::new(Session { state: Mutex::new(State { tls, finished: false, failed: false }) })
    }
    /// Never kept during a wait.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Layer for Session {
    fn start(&self, socket: &Socket) -> io::Result<Option<bool>> {
        let mut s = self.state();
        loop {
            match s.send(socket) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(Some(true)),
                other => other?,
            }
            if !s.tls.is_handshaking() {
                return Ok(None);
            }
            match s.receive(socket) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(Some(false)),
                Ok(false) => return Err(io::Error::other("the other side closed the connection before TLS started")),
                other => other?,
            };
            s.understand(socket)?;
        }
    }

    fn read(&self, socket: &Socket, into: &mut Vec<u8>) -> io::Result<bool> {
        let mut s = self.state();
        loop {
            let found = s.understand(socket)?;
            let n = found.plaintext_bytes_to_read();
            if n > 0 {
                let from = into.len();
                into.resize(from + n, 0);
                s.tls.reader().read_exact(&mut into[from..])?;
                return Ok(true);
            }
            if found.peer_has_closed() {
                return Ok(false);
            }
            // TLS has answers of its own, which can go later
            let _ = s.send(socket);
            if !s.receive(socket)? {
                return Err(io::Error::other("the connection was cut: TLS did not end, so there may be more that did not arrive"));
            }
        }
    }

    fn write(&self, socket: &Socket, data: &[u8]) -> io::Result<usize> {
        let mut s = self.state();
        if s.finished {
            return Err(ErrorKind::BrokenPipe.into());
        }
        // what another call left; after it there is room
        s.send(socket)?;
        s.tls.writer().write(data)
    }

    fn flush(&self, socket: &Socket) -> io::Result<()> {
        self.state().send(socket)
    }

    fn finish(&self, socket: &Socket) -> io::Result<()> {
        let mut s = self.state();
        if !s.finished {
            s.finished = true;
            s.tls.send_close_notify();
        }
        s.send(socket)
    }

    fn close(&self, socket: &Socket) {
        if self.state().failed {
            // the alert has to arrive: closing with something unread (Windows), or before the other side read
            // it, would cut the connection (a reset), and the other side would lose why
            let _ = socket.shutdown(std::net::Shutdown::Write);
            let mut rest = [0; 4096];
            for _ in 0..50 {
                match Wire(socket).read(&mut rest) {
                    Ok(1..) => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => unsafe { crate::runtime::task::sleep(2) },
                    _ => break,
                }
            }
            return;
        }
        let _ = self.finish(socket);
        // closing with something to read would lose what was just written, and TLS also sends things of its own
        let mut rest = [0; 4096];
        for _ in 0..16 {
            if !matches!(Wire(socket).read(&mut rest), Ok(1..)) {
                break;
            }
        }
    }

    fn is_quiet(&self, socket: &Socket) -> bool {
        let mut s = self.state();
        loop {
            match s.tls.process_new_packets() {
                Ok(found) if found.plaintext_bytes_to_read() == 0 && !found.peer_has_closed() => {}
                _ => return false,
            }
            match s.receive(socket) {
                Ok(true) => {}
                Ok(false) => return false,
                Err(e) => return e.kind() == ErrorKind::WouldBlock,
            }
        }
    }
}

/// The items are the version, the cipher, and the protocol and the name, which can be empty.
fn begin(id: i64, tls: Connection, name: Option<String>, ms: i64) -> Done<()> {
    let session = Session::new(tls);
    net::put_layer(id, session.clone(), ms).map_err(|p| p.text)?;
    let s = session.state();
    let version = match s.tls.protocol_version() {
        Some(ProtocolVersion::TLSv1_3) => "TLSv1.3",
        _ => "TLSv1.2",
    };
    let cipher = s.tls.negotiated_cipher_suite().map(|c| format!("{:?}", c.suite())).unwrap_or_default();
    let protocol = s.tls.alpn_protocol().map(|p| String::from_utf8_lossy(p).into_owned()).unwrap_or_default();
    let name = match &s.tls {
        Connection::Server(server) => server.server_name().map(str::to_string),
        Connection::Client(_) => name,
    };
    give([version.to_string(), cipher, protocol, name.unwrap_or_default()]);
    *unsafe { PEER.get() } = s.tls.peer_certificates().and_then(|all| all.first()).map(|c| c.to_vec()).unwrap_or_default();
    Ok(())
}

/// TLS over a connection that is already there. `name` is whose certificate it has to be; `trust`: 0 only `ca`,
/// 1 also the authorities of the system, 2 anyone. `ms` is for everything; 0, no limit.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn fogu_tls_connect(id: i64, name: Str, ca: Str, cert: Str, key: Str, alpn: Str, trust: i64, ms: i64) -> i64 {
    let read = |given: Str, what: &str| {
        let given = text(given);
        if given.is_empty() { Ok(given) } else { pem(&given, what) }
    };
    let started = Instant::now();
    let deadline = (ms > 0).then(|| started + Duration::from_millis(ms as u64));
    let connect = || {
        let name = text(name);
        let inside = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).unwrap_or(&name);
        let server = ServerName::try_from(inside.to_string()).map_err(|_| format!("\"{inside}\" is not the name of a server"))?;
        let known = matches!(server, ServerName::DnsName(_)).then(|| inside.to_string());
        let insecure = trust == 2;
        let ca = if insecure { String::new() } else { read(ca, "ca")? };
        let options = Client { ca, also_system: trust == 1, cert: read(cert, "cert")?, key: read(key, "key")?, alpn: text(alpn), insecure };
        let tls = ClientConnection::new(client_config(options, deadline)?, server).map_err(|e| explain(&e))?;
        // the time to read the authorities of the system is part of `ms`
        let left = if ms > 0 { (ms - started.elapsed().as_millis() as i64).max(1) } else { 0 };
        begin(id, tls.into(), known, left)
    };
    tell(connect())
}

/// The other side of STARTTLS.
#[no_mangle]
pub unsafe extern "C" fn fogu_tls_upgrade(id: i64, cert: Str, key: Str, ca: Str, optional: i64, alpn: Str, ms: i64) -> i64 {
    let config = server_config(&text(cert), &text(key), &text(ca), optional != 0, &text(alpn));
    tell(config.and_then(|c| serve(id, Arc::new(c), ms)))
}

fn serve(id: i64, config: Arc<ServerConfig>, ms: i64) -> Done<()> {
    let tls = ServerConnection::new(config).map_err(|e| explain(&e))?;
    begin(id, tls.into(), None, ms)
}

// ---- the servers of the program, by the number of the socket that listens ----

struct Server {
    config: Arc<ServerConfig>,
    failed: i64,
    last: String,
}
static SERVERS: Mutex<BTreeMap<i64, Server>> = Mutex::new(BTreeMap::new());

fn servers() -> MutexGuard<'static, BTreeMap<i64, Server>> {
    SERVERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The connections of this socket will speak TLS.
#[no_mangle]
pub unsafe extern "C" fn fogu_tls_server(listener: i64, cert: Str, key: Str, ca: Str, optional: i64, alpn: Str) -> i64 {
    let config = server_config(&text(cert), &text(key), &text(ca), optional != 0, &text(alpn));
    tell(config.map(|config| {
        servers().insert(listener, Server { config: Arc::new(config), failed: 0, last: String::new() });
    }))
}
#[no_mangle]
pub extern "C" fn fogu_tls_close(listener: i64) {
    servers().remove(&listener);
}

/// One that `listener` accepted.
#[no_mangle]
pub extern "C" fn fogu_tls_accept(id: i64, listener: i64, ms: i64) -> i64 {
    let config = servers().get(&listener).map(|s| s.config.clone());
    let done = config.ok_or_else(|| "the server is closed".to_string()).and_then(|config| serve(id, config, ms));
    if let (Err(why), Some(server)) = (&done, servers().get_mut(&listener)) {
        server.failed += 1;
        server.last.clone_from(why);
    }
    tell(done)
}

/// How many did not get to speak TLS; the item is why the last one did not.
#[no_mangle]
pub extern "C" fn fogu_tls_failed(listener: i64) -> i64 {
    let (failed, last) = servers().get(&listener).map(|s| (s.failed, s.last.clone())).unwrap_or_default();
    give([last]);
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_do_not_show_keys() {
        let secret = "MIGHAgEAMBMGSECRET";
        for given in [secret.to_string(), format!("a\n{secret}"), secret.repeat(300)] {
            let why = pem(&given, "key").unwrap_err();
            assert!(why.starts_with("key: not PEM text") && !why.contains("SECRET"), "{why}");
        }
        assert_eq!(pem(secret, "ca").unwrap_err(), "ca: not PEM text, and no such file");
        assert_eq!(pem("a\nb", "cert").unwrap_err(), "cert: not PEM text (no -----BEGIN line) and not a file");
        // base64 has `/`, `+` and `=`: also what looks like the name of a file is never shown
        for given in ["MIGHAgEAMBMG/ByqGSM49SECRET", "MIGHAgEAMBMGSECRETKEY/abc+def==", "SECRET/no/such.pem", "SECRET\\no.key", &format!("SECRET/{}", "a".repeat(4090))] {
            let why = pem(given, "cert").unwrap_err();
            assert!(why.starts_with("cert: not PEM text") && !why.contains("SECRET"), "{why}");
        }
    }

    #[test]
    fn large_certificates() {
        let why = explain(&Error::InvalidMessage(InvalidMessage::HandshakePayloadTooLarge));
        assert!(!why.contains("TLS:") && why.contains("too large"), "{why}");
        assert_eq!(explain(&Error::InvalidMessage(InvalidMessage::MessageTooLarge)), "the other side sent a TLS record that is too large");
        assert_eq!(explain(&Error::AlertReceived(AlertDescription::DecodeError)), "the other side refused the connection (decode error)");
        assert_eq!(explain(&Error::AlertReceived(AlertDescription::Unknown(123))), "the other side refused the connection (unknown alert 123)");
    }
}
