//! What `fogu build` links into the programs, compiled for each target (`scripts/std.sh`) and inside the compiler.

static PACK: &[u8] = include_bytes!("../../prebuilt/std.pack");

struct Entry {
    /// `<target>/<file>`
    name: &'static str,
    length: usize,
    compressed: &'static [u8],
}

/// The format is in `crates/std-pack`.
fn entries() -> impl Iterator<Item = Entry> {
    let mut rest = PACK;
    let mut take = move |n: usize| {
        let (first, others) = rest.split_at_checked(n)?;
        rest = others;
        Some(first)
    };
    std::iter::from_fn(move || {
        let mut length = || Some(u64::from_le_bytes(take(8)?.try_into().ok()?) as usize);
        let (name, length, compressed) = (length()?, length()?, length()?);
        Some(Entry { name: std::str::from_utf8(take(name)?).ok()?, length, compressed: take(compressed)? })
    })
}

const LIBRARY: &str = "libfogu_std.a";
/// The same without TLS, for the targets whose linker would leave it in every program.
const WITHOUT_TLS: &str = "libfogu_std_without_tls.a";

/// The files for a target, with their content.
pub fn files(target: &str, tls: bool) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let files: Vec<_> = entries().filter_map(|e| Some((e.name.strip_prefix(target)?.strip_prefix('/')?, e))).collect();
    let smaller = !tls && files.iter().any(|(name, _)| *name == WITHOUT_TLS);
    let other = if smaller { LIBRARY } else { WITHOUT_TLS };
    let files = files.into_iter().filter(|(name, _)| *name != other);
    let files = files.map(|(name, e)| Ok((name, decompress(&e)?))).collect::<Result<Vec<_>, String>>()?;
    if files.is_empty() {
        return Err(format!("this compiler was built without the library for `{target}`: see scripts/std.sh"));
    }
    Ok(files)
}

fn decompress(entry: &Entry) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; entry.length];
    let n = unsafe { zstd_sys::ZSTD_decompress(out.as_mut_ptr().cast(), out.len(), entry.compressed.as_ptr().cast(), entry.compressed.len()) };
    if n == out.len() { Ok(out) } else { Err(format!("internal compiler error: `{}` is damaged", entry.name)) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pack() {
        let names: Vec<_> = super::entries().map(|e| e.name).collect();
        assert!(names.iter().any(|n| n.contains(std::env::consts::ARCH) && n.contains("std")), "{names:?}");
        for e in super::entries() {
            assert_eq!(super::decompress(&e).unwrap().len(), e.length, "{}", e.name);
        }
        assert!(super::files("sparc", true).is_err());
        let host = crate::driver::target::host_name();
        for tls in [true, false] {
            let files = super::files(host, tls).unwrap();
            assert_eq!(files.iter().filter(|(name, _)| name.starts_with("libfogu_std")).count(), 1);
        }
    }
}
