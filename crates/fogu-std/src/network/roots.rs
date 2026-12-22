//! The authorities that this system trusts for the certificates of servers: where each system has them.
//! `SSL_CERT_FILE` and `SSL_CERT_DIR` take their place, as in OpenSSL and Go.

use crate::system::reason;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use std::ffi::OsString;

/// The certificates of the variables, if one of them is set: `Ok(None)` if neither is.
pub(super) fn from_environment() -> Result<Option<Vec<CertificateDer<'static>>>, String> {
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let (file, dirs) = (set("SSL_CERT_FILE"), set("SSL_CERT_DIR"));
    if file.is_none() && dirs.is_none() {
        return Ok(None);
    }
    let mut all = Vec::new();
    if let Some(file) = file {
        let name = file.to_string_lossy().into_owned();
        let text = std::fs::read(&file).map_err(|e| format!("SSL_CERT_FILE: {name}: {}", reason(&e)))?;
        let found = in_pem(&text);
        if found.is_empty() {
            return Err(format!("SSL_CERT_FILE: {name}: it has no certificate in PEM"));
        }
        all.extend(found);
    }
    if let Some(dirs) = dirs {
        // several folders, as in PATH
        let separator = if cfg!(windows) { ';' } else { ':' };
        for dir in dirs.to_string_lossy().split(separator).filter(|d| !d.is_empty()) {
            let found = in_folder(dir.as_ref()).map_err(|e| format!("SSL_CERT_DIR: {dir}: {}", reason(&e)))?;
            all.extend(found);
        }
        if all.is_empty() {
            return Err(format!("SSL_CERT_DIR: {}: it has no certificate in PEM", dirs.to_string_lossy()));
        }
    }
    Ok(Some(all))
}

fn in_pem(text: &[u8]) -> Vec<CertificateDer<'static>> {
    CertificateDer::pem_slice_iter(text).flatten().collect()
}

/// Every file of the folder with certificates in PEM, as `/etc/ssl/certs` (where OpenSSL has links named by hash).
fn in_folder(dir: &std::path::Path) -> std::io::Result<Vec<CertificateDer<'static>>> {
    let mut names: Vec<OsString> = std::fs::read_dir(dir)?.flatten().map(|e| e.file_name()).collect();
    names.sort();
    let mut all = Vec::new();
    for name in names {
        // a file that is not readable or not PEM is not one of them
        if let Ok(text) = std::fs::read(dir.join(&name)) {
            all.extend(in_pem(&text));
        }
    }
    Ok(all)
}

/// Linux and the other systems with a file of the authorities: the first of these that has some, and if none
/// does, the folder that OpenSSL reads.
#[cfg(not(any(windows, target_os = "macos")))]
pub(super) fn installed() -> Result<Vec<CertificateDer<'static>>, String> {
    const FILES: &[&str] = &[
        "/etc/ssl/certs/ca-certificates.crt",                // Debian, Ubuntu, Arch, Alpine
        "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem", // Fedora, RHEL
        "/etc/pki/tls/certs/ca-bundle.crt",                  // the older ones
        "/etc/ssl/ca-bundle.pem",                            // openSUSE
        "/etc/ssl/cert.pem",                                 // Alpine, the BSDs
        "/etc/pki/tls/cacert.pem",                           // OpenELEC
        "/usr/local/share/certs/ca-root-nss.crt",            // FreeBSD
    ];
    let usable = |all: Vec<CertificateDer<'static>>| {
        let mut store = rustls::RootCertStore::empty();
        let (added, _) = store.add_parsable_certificates(all.iter().cloned());
        (added > 0).then_some(all)
    };
    let read = |file: &&str| usable(in_pem(&std::fs::read(file).ok()?));
    Ok(FILES.iter().find_map(read).or_else(|| usable(in_folder("/etc/ssl/certs".as_ref()).ok()?)).unwrap_or_default())
}

/// The keychains: the roots of the system and what the administrator and the user said of each certificate
/// for TLS. Security.framework is opened only here, when a program first checks a server: the programs without
/// TLS, and those that only serve, do not load it.
#[cfg(target_os = "macos")]
pub(super) fn installed() -> Result<Vec<CertificateDer<'static>>, String> {
    keychain::anchors()
}

#[cfg(target_os = "macos")]
mod keychain {
    use rustls::pki_types::CertificateDer;
    use std::collections::HashMap;
    use std::ffi::{c_void, CStr};

    type Ref = *const c_void;

    const DOMAIN_USER: u32 = 0;
    const DOMAIN_ADMIN: u32 = 1;
    const DOMAIN_SYSTEM: u32 = 2;
    const NUMBER_SINT32: i64 = 3;
    // kSecTrustSettingsResult
    const TRUST_ROOT: i32 = 1;
    const TRUST_AS_ROOT: i32 = 2;
    const DENY: i32 = 3;

    /// The functions, taken from the frameworks of the system when they are needed.
    struct Api {
        copy_certificates: unsafe extern "C" fn(u32, *mut Ref) -> i32,
        copy_trust_settings: unsafe extern "C" fn(Ref, u32, *mut Ref) -> i32,
        copy_data: unsafe extern "C" fn(Ref) -> Ref,
        policy_properties: unsafe extern "C" fn(Ref) -> Ref,
        count: unsafe extern "C" fn(Ref) -> isize,
        at: unsafe extern "C" fn(Ref, isize) -> Ref,
        bytes: unsafe extern "C" fn(Ref) -> *const u8,
        length: unsafe extern "C" fn(Ref) -> isize,
        value: unsafe extern "C" fn(Ref, Ref) -> Ref,
        number: unsafe extern "C" fn(Ref, i64, *mut c_void) -> u8,
        equal: unsafe extern "C" fn(Ref, Ref) -> u8,
        release: unsafe extern "C" fn(Ref),
        key_policy: Ref,
        key_application: Ref,
        key_result: Ref,
        policy_oid: Ref,
        ssl: Ref,
    }

    unsafe fn open(path: &CStr) -> Option<*mut c_void> {
        let handle = libc::dlopen(path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
        (!handle.is_null()).then_some(handle)
    }
    unsafe fn symbol<T: Copy>(library: *mut c_void, name: &CStr) -> Option<T> {
        let found = libc::dlsym(library, name.as_ptr());
        (!found.is_null()).then(|| std::mem::transmute_copy(&found))
    }
    /// The value of a constant such as `kSecPolicyOid`, which is a `CFStringRef`.
    unsafe fn constant(library: *mut c_void, name: &CStr) -> Option<Ref> {
        let at: *const Ref = symbol(library, name)?;
        Some(*at)
    }
    /// The keys of the trust settings are not in the library: they are `CFSTR` of their own names. `Api` frees them.
    unsafe fn text(cf: *mut c_void, name: &CStr) -> Option<Ref> {
        const UTF8: u32 = 0x0800_0100;
        let create: unsafe extern "C" fn(Ref, *const std::ffi::c_char, u32) -> Ref = symbol(cf, c"CFStringCreateWithCString")?;
        let made = create(std::ptr::null(), name.as_ptr(), UTF8);
        (!made.is_null()).then_some(made)
    }

    /// The three keys that `text` made.
    impl Drop for Api {
        fn drop(&mut self) {
            unsafe {
                for key in [self.key_policy, self.key_application, self.key_result] {
                    (self.release)(key);
                }
            }
        }
    }

    impl Api {
        unsafe fn load() -> Option<Api> {
            let security = open(c"/System/Library/Frameworks/Security.framework/Security")?;
            let cf = open(c"/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")?;
            Some(Api {
                copy_certificates: symbol(security, c"SecTrustSettingsCopyCertificates")?,
                copy_trust_settings: symbol(security, c"SecTrustSettingsCopyTrustSettings")?,
                copy_data: symbol(security, c"SecCertificateCopyData")?,
                policy_properties: symbol(security, c"SecPolicyCopyProperties")?,
                count: symbol(cf, c"CFArrayGetCount")?,
                at: symbol(cf, c"CFArrayGetValueAtIndex")?,
                bytes: symbol(cf, c"CFDataGetBytePtr")?,
                length: symbol(cf, c"CFDataGetLength")?,
                value: symbol(cf, c"CFDictionaryGetValue")?,
                number: symbol(cf, c"CFNumberGetValue")?,
                equal: symbol(cf, c"CFEqual")?,
                release: symbol(cf, c"CFRelease")?,
                key_policy: text(cf, c"kSecTrustSettingsPolicy")?,
                key_application: text(cf, c"kSecTrustSettingsApplication")?,
                key_result: text(cf, c"kSecTrustSettingsResult")?,
                policy_oid: constant(security, c"kSecPolicyOid")?,
                ssl: constant(security, c"kSecPolicyAppleSSL")?,
            })
        }

        unsafe fn items(&self, array: Ref) -> Vec<Ref> {
            (0..(self.count)(array)).map(|i| (self.at)(array, i)).collect()
        }

        /// Whether the settings of one domain make it an authority for servers: `None` if they say nothing of TLS.
        unsafe fn decision(&self, certificate: Ref, domain: u32) -> Option<bool> {
            let mut settings: Ref = std::ptr::null();
            if (self.copy_trust_settings)(certificate, domain, &mut settings) != 0 || settings.is_null() {
                return None;
            }
            let all = self.items(settings);
            // no settings at all: it is trusted for everything
            let mut found = all.is_empty().then_some(true);
            for one in all {
                // only for one program, which is not this one
                if !(self.value)(one, self.key_application).is_null() {
                    continue;
                }
                let policy = (self.value)(one, self.key_policy);
                if !policy.is_null() {
                    let properties = (self.policy_properties)(policy);
                    if properties.is_null() {
                        continue;
                    }
                    let oid = (self.value)(properties, self.policy_oid);
                    let is_ssl = !oid.is_null() && (self.equal)(oid, self.ssl) != 0;
                    (self.release)(properties);
                    if !is_ssl {
                        continue;
                    }
                }
                let result = (self.value)(one, self.key_result);
                let mut n: i32 = TRUST_ROOT;
                if !result.is_null() && (self.number)(result, NUMBER_SINT32, (&mut n as *mut i32).cast()) == 0 {
                    continue;
                }
                match n {
                    TRUST_ROOT | TRUST_AS_ROOT => found = Some(true),
                    DENY => found = Some(false),
                    _ => continue, // unspecified: the next one says
                }
                break;
            }
            (self.release)(settings);
            found
        }
    }

    /// errSecNoTrustSettings: the domain has no settings, which is normal for the user and the administrator.
    const NO_TRUST_SETTINGS: i32 = -25263;

    /// What the user says comes before what the administrator says, and that before the system. An error if
    /// the keychain does not answer: the caller tries again on a later connection.
    pub(super) fn anchors() -> Result<Vec<CertificateDer<'static>>, String> {
        unsafe {
            let api = Api::load().ok_or("Security.framework of macOS could not be opened to read the authorities of the keychain")?;
            let mut trusted: HashMap<Vec<u8>, bool> = HashMap::new();
            let mut order = Vec::new();
            for domain in [DOMAIN_USER, DOMAIN_ADMIN, DOMAIN_SYSTEM] {
                let mut certificates: Ref = std::ptr::null();
                let status = (api.copy_certificates)(domain, &mut certificates);
                if status == NO_TRUST_SETTINGS && domain != DOMAIN_SYSTEM {
                    continue;
                }
                if status != 0 || certificates.is_null() {
                    let whose = ["the user", "the administrator", "the system"][domain as usize];
                    return Err(format!("the keychain did not give the authorities of {whose} (OSStatus {status})"));
                }
                for certificate in api.items(certificates) {
                    let data = (api.copy_data)(certificate);
                    if data.is_null() {
                        continue;
                    }
                    let der = std::slice::from_raw_parts((api.bytes)(data), (api.length)(data) as usize).to_vec();
                    (api.release)(data);
                    if trusted.contains_key(&der) {
                        continue;
                    }
                    if let Some(decision) = api.decision(certificate, domain) {
                        order.push(der.clone());
                        trusted.insert(der, decision);
                    }
                }
                (api.release)(certificates);
            }
            Ok(order.into_iter().filter(|der| trusted[der]).map(CertificateDer::from).collect())
        }
    }
}

/// Those of the store `ROOT` that are for servers, without those that the store `Disallowed` has.
#[cfg(windows)]
pub(super) fn installed() -> Result<Vec<CertificateDer<'static>>, String> {
    use std::ffi::{c_char, c_void, CStr};
    use std::io;
    #[repr(C)]
    struct Context {
        encoding: u32,
        data: *const u8,
        length: u32,
        info: *const c_void,
        store: *mut c_void,
    }
    #[repr(C)]
    struct Usage {
        count: u32,
        names: *const *const c_char,
    }
    #[link(name = "crypt32", kind = "raw-dylib")]
    extern "system" {
        fn CertOpenSystemStoreW(provider: usize, name: *const u16) -> *mut c_void;
        fn CertEnumCertificatesInStore(store: *mut c_void, prior: *const Context) -> *const Context;
        fn CertGetEnhancedKeyUsage(context: *const Context, flags: u32, usage: *mut Usage, size: *mut u32) -> i32;
        fn CertCloseStore(store: *mut c_void, flags: u32) -> i32;
    }
    const NOT_FOUND: i32 = 0x8009_2004_u32 as i32; // it has no list: it is for everything
    unsafe fn is_for_servers(context: *const Context) -> bool {
        let mut size = 0;
        if CertGetEnhancedKeyUsage(context, 0, std::ptr::null_mut(), &mut size) == 0 {
            return io::Error::last_os_error().raw_os_error() == Some(NOT_FOUND);
        }
        let mut room = vec![0u64; (size as usize).div_ceil(8).max(2)];
        let usage: *mut Usage = room.as_mut_ptr().cast();
        if CertGetEnhancedKeyUsage(context, 0, usage, &mut size) == 0 {
            return false;
        }
        if (*usage).count == 0 {
            return io::Error::last_os_error().raw_os_error() == Some(NOT_FOUND);
        }
        (0..(*usage).count as usize).any(|i| CStr::from_ptr(*(*usage).names.add(i)).to_bytes() == b"1.3.6.1.5.5.7.3.1")
    }
    /// The certificates of a store of the system that `keep` accepts; `None` if it cannot be opened.
    unsafe fn store(name: &str, keep: unsafe fn(*const Context) -> bool) -> Option<Vec<Vec<u8>>> {
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let store = CertOpenSystemStoreW(0, name.as_ptr());
        if store.is_null() {
            return None;
        }
        let mut all = Vec::new();
        let mut one = std::ptr::null();
        loop {
            // it also frees the one before
            one = CertEnumCertificatesInStore(store, one);
            if one.is_null() {
                break;
            }
            if keep(one) {
                all.push(std::slice::from_raw_parts((*one).data, (*one).length as usize).to_vec());
            }
        }
        CertCloseStore(store, 0);
        Some(all)
    }
    unsafe fn any(_: *const Context) -> bool {
        true
    }
    unsafe {
        let roots = store("ROOT", is_for_servers).ok_or("Windows did not open its store of authorities (ROOT)")?;
        // those that the user or the administrator refused
        let refused = store("Disallowed", any).unwrap_or_default();
        Ok(roots.into_iter().filter(|r| !refused.contains(r)).map(CertificateDer::from).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(all: &[CertificateDer], name: &str) -> bool {
        all.iter().any(|c| c.as_ref().windows(name.len()).any(|w| w == name.as_bytes()))
    }

    /// The keychain, not `/etc/ssl/cert.pem`, which lacks these two that public sites use.
    #[cfg(target_os = "macos")]
    #[test]
    fn keychain_anchors() {
        let all = installed().unwrap();
        assert!(all.len() >= 100, "only {} authorities", all.len());
        for name in ["SSL.com TLS ECC Root CA 2022", "AAA Certificate Services"] {
            assert!(has(&all, name), "{name} is missing from the {} authorities", all.len());
        }
        // the same roots as `security` gives for the system
        let out = std::process::Command::new("security")
            .args(["find-certificate", "-a", "-p", "/System/Library/Keychains/SystemRootCertificates.keychain"])
            .output()
            .unwrap();
        let roots = in_pem(&out.stdout);
        let found = roots.iter().filter(|r| all.contains(r)).count();
        assert!(found * 10 >= roots.len() * 9, "{found} of the {} system roots", roots.len());
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn bundle() {
        if std::path::Path::new("/etc/ssl/certs").exists() {
            assert!(!installed().unwrap().is_empty());
        }
    }

    #[test]
    fn folder() {
        let dir = std::env::temp_dir().join(format!("fogu-roots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pem = "-----BEGIN CERTIFICATE-----\nMIIBgDCCASegAwIBAgICEAAwCgYIKoZIzj0EAwIwNjELMAkGA1UEBhMCUFQxEzAR\nBgNVBAoMCkZvZ3UgdGVzdHMxEjAQBgNVBAMMCUZvZ3Ugcm9vdDAgFw0yMDAxMDEw\nMDAwMDBaGA8yMDk5MDEwMTAwMDAwMFowNjELMAkGA1UEBhMCUFQxEzARBgNVBAoM\nCkZvZ3UgdGVzdHMxEjAQBgNVBAMMCUZvZ3Ugcm9vdDBZMBMGByqGSM49AgEGCCqG\nSM49AwEHA0IABGQgR70lLAzlbegdpL4G91QZP23BUakZQUJBYRqNK3vT2kUdNQgU\nKueDSe5+TPpwyMvpjHPhdsdeplyWG0qFZDujIzAhMA8GA1UdEwEB/wQFMAMBAf8w\nDgYDVR0PAQH/BAQDAgEGMAoGCCqGSM49BAMCA0cAMEQCIG96UiEynbqxvVmop7d7\n9CQVTQAJVHGMrMmziWgYj7s5AiBftl0ItZ2fIGGpo1lGazdCOnheaQNf2IuvBkBB\neBzgLA==\n-----END CERTIFICATE-----\n";
        std::fs::write(dir.join("a.pem"), pem).unwrap();
        std::fs::write(dir.join("b.txt"), "not a certificate").unwrap();
        let all = in_folder(&dir).unwrap();
        assert_eq!(all.len(), 1);
        assert!(has(&all, "Fogu root"));
        // SSL_CERT_DIR, with a folder that does not exist besides: that is an error, not nothing
        std::env::remove_var("SSL_CERT_FILE");
        std::env::set_var("SSL_CERT_DIR", &dir);
        let given = from_environment();
        let separator = if cfg!(windows) { ";" } else { ":" };
        std::env::set_var("SSL_CERT_DIR", format!("{}{separator}{}", dir.display(), dir.join("none").display()));
        let missing = from_environment();
        std::env::remove_var("SSL_CERT_DIR");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(given.unwrap().unwrap().len(), 1);
        assert!(missing.unwrap_err().starts_with("SSL_CERT_DIR: "));
        assert_eq!(from_environment(), Ok(None));
    }
}
