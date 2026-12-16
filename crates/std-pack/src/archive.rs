//! A program may have another Rust library (`[link]` in fogu.toml), with its own copy of the standard
//! library of Rust: the linker would find the same names twice. So, of the runtime, only the functions
//! `fogu_*` are for others. In ELF the other names become weak, which give way to those of the program. In
//! COFF they become local, or get another name if a second object of the archive uses them. In Mach-O
//! nothing changes: its linker takes the first one.

use std::collections::HashSet;

const PREFIX: &[u8] = b"fogu_";

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
}
fn u64_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?) as usize)
}
fn text(b: &[u8], i: usize) -> Option<&[u8]> {
    let rest = b.get(i..)?;
    Some(&rest[..rest.iter().position(|c| *c == 0)?])
}

struct Symbol {
    name: Vec<u8>,
    defined: bool,
    /// Where the byte that says who sees it is, and what it has to be.
    place: usize,
    quiet: u8,
    /// In COFF, where a long name is.
    name_at: Option<usize>,
}

/// Symbols that other objects see.
fn elf(b: &[u8]) -> Option<Vec<Symbol>> {
    let (sections, size, count) = (u64_at(b, 0x28)?, u16_at(b, 0x3A)? as usize, u16_at(b, 0x3C)? as usize);
    let mut out = Vec::new();
    for s in (0..count).map(|i| sections + i * size) {
        if u32_at(b, s + 4)? != 2 {
            continue;
        }
        let (start, length, names) = (u64_at(b, s + 0x18)?, u64_at(b, s + 0x20)?, u32_at(b, s + 0x28)?);
        let names = u64_at(b, sections + names * size + 0x18)?;
        for at in (start..start + length).step_by(24) {
            let info = *b.get(at + 4)?;
            if info >> 4 == 1 {
                out.push(Symbol { name: text(b, names + u32_at(b, at)?)?.to_vec(), defined: u16_at(b, at + 6)? != 0, place: at + 4, quiet: 2 << 4 | info & 15, name_at: None });
            }
        }
    }
    Some(out)
}

fn coff(b: &[u8]) -> Option<Vec<Symbol>> {
    let (start, count) = (u32_at(b, 8)?, u32_at(b, 12)?);
    let names = start + count * 18;
    let mut out = Vec::new();
    let mut i = 0;
    while i < count {
        let at = start + i * 18;
        let name_at = if u32_at(b, at)? == 0 { Some(names + u32_at(b, at + 4)?) } else { None };
        let name = match name_at {
            Some(from) => text(b, from)?,
            None => {
                let short = b.get(at..at + 8)?;
                &short[..short.iter().position(|c| *c == 0).unwrap_or(8)]
            }
        };
        // external, and local
        if *b.get(at + 16)? == 2 {
            out.push(Symbol { name: name.to_vec(), defined: u16_at(b, at + 12)? != 0, place: at + 16, quiet: 3, name_at });
        }
        i += 1 + *b.get(at + 17)? as usize;
    }
    Some(out)
}

/// Changes the archive in place; gives the number of symbols that are no longer for others.
pub fn keep_exports(archive: &mut [u8]) -> Result<usize, String> {
    if !archive.starts_with(b"!<arch>\n") {
        return Err("it is not an archive".into());
    }
    let mut objects = Vec::new();
    let mut at = 8;
    while at + 60 <= archive.len() {
        let size: usize = std::str::from_utf8(&archive[at + 48..at + 58]).ok().and_then(|s| s.trim().parse().ok()).ok_or("a size is wrong")?;
        let body = archive.get(at + 60..at + 60 + size).ok_or("it ends too soon")?;
        let symbols = if body.starts_with(b"\x7fELF\x02\x01") {
            elf(body)
        } else if body.starts_with(&[0x64, 0x86]) {
            coff(body)
        } else {
            Some(Vec::new())
        };
        objects.push((at + 60, symbols.ok_or("an object is not understood")?));
        at += 60 + size + size % 2;
    }
    let mut changed = 0;
    let mut renamed: HashSet<Vec<u8>> = HashSet::new();
    for (i, (base, symbols)) in objects.iter().enumerate() {
        // the runtime is one object; the others are the parts of Rust that the compiler gives apart
        if !symbols.iter().any(|s| s.defined && s.name.starts_with(PREFIX)) {
            continue;
        }
        let used = |name: &[u8]| objects.iter().enumerate().any(|(k, o)| k != i && o.1.iter().any(|s| !s.defined && s.name == name));
        // with `@`: the constants of Visual C++, which any number of objects may have
        for s in symbols.iter().filter(|s| s.defined && !s.name.starts_with(PREFIX) && !s.name.contains(&b'@')) {
            changed += 1;
            if s.quiet == 3 && used(&s.name) {
                renamed.insert(s.name.clone());
            } else {
                archive[base + s.place] = s.quiet;
            }
        }
    }
    for (base, symbols) in &objects {
        for s in symbols.iter().filter(|s| renamed.contains(&s.name)) {
            let at = s.name_at.ok_or("a short name cannot change")?;
            archive[base + at] = b'B';
        }
    }
    Ok(changed)
}
