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

/// The files for a target, with their content.
pub fn files(target: &str) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let files = entries().filter_map(|e| Some((e.name.strip_prefix(target)?.strip_prefix('/')?, e)));
    let files = files.map(|(name, e)| Ok((name, decompress(&e)?))).collect::<Result<Vec<_>, String>>()?;
    if files.is_empty() {
        return Err(format!("this compiler was built without the library for `{target}`: see scripts/std.sh"));
    }
    Ok(files)
}

/// The functions of `ring` in a library, from the index that it begins with. On macOS and Windows the linker
/// keeps its assembly in every program, unless the program itself has functions with these names.
pub fn cryptography(library: &[u8]) -> Vec<&str> {
    let size = library.get(56..66).and_then(|s| std::str::from_utf8(s).ok()?.trim().parse().ok());
    let index = size.and_then(|n: usize| library.get(68..68 + n)).unwrap_or_default();
    let names = index.split(|c| *c == 0).filter_map(|name| std::str::from_utf8(name).ok());
    // LLVM puts the `_` of macOS
    names.map(|name| name.strip_prefix('_').unwrap_or(name)).filter(|name| name.starts_with("ring_core_")).collect()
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
        assert!(super::files("sparc").is_err());
        let library = super::files(crate::driver::target::host_name()).unwrap().remove(0).1;
        assert!(super::cryptography(&library).len() > 50);
    }
}
