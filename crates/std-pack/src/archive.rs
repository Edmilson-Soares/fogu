//! A program may have another Rust library (`link` in fogu.json), with its own copy of the standard
//! library of Rust: the linker would find the same names twice. So, of the runtime, only the functions
//! `fogu_*` are for others. In ELF the other names become weak, which give way to those of the program. In
//! COFF they become local, or get another name if a second object of the archive uses them; one of a COMDAT
//! section that another object of the archive also has stays as it is, as the linker keeps only one of the
//! copies, and it may be the other one (the `.refptr.*` of MinGW, which C and Rust both make). In Mach-O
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
    /// In COFF, defined in a COMDAT section.
    comdat: bool,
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
                out.push(Symbol { name: text(b, names + u32_at(b, at)?)?.to_vec(), defined: u16_at(b, at + 6)? != 0, place: at + 4, quiet: 2 << 4 | info & 15, name_at: None, comdat: false });
            }
        }
    }
    Some(out)
}

fn coff(b: &[u8]) -> Option<Vec<Symbol>> {
    let (start, count) = (u32_at(b, 8)?, u32_at(b, 12)?);
    const COMDAT: usize = 0x1000;
    let sections = 20 + u16_at(b, 16)? as usize;
    let comdat = |section: u16| -> Option<bool> {
        let at = sections + (section as usize).checked_sub(1)? * 40;
        Some(u32_at(b, at + 36)? & COMDAT != 0)
    };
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
        let section = u16_at(b, at + 12)?;
        let defined = section != 0;
        // (above 0xFFF0 are absolute and debug symbols, which are in no section)
        let comdat = defined && section < 0xFFF0 && comdat(section).unwrap_or(false);
        if *b.get(at + 16)? == 2 {
            out.push(Symbol { name: name.to_vec(), defined, place: at + 16, quiet: 3, name_at, comdat });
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
        let also = |name: &[u8]| objects.iter().enumerate().any(|(k, o)| k != i && o.1.iter().any(|s| s.defined && s.name == name));
        // with `@`: the constants of Visual C++, which any number of objects may have
        for s in symbols.iter().filter(|s| s.defined && !s.name.starts_with(PREFIX) && !s.name.contains(&b'@') && !(s.comdat && also(&s.name))) {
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

#[cfg(test)]
mod tests {
    /// A COFF object for x86-64 with two sections (the second one COMDAT) and these symbols:
    /// (name, section, storage class).
    fn coff(symbols: &[(&str, u16)]) -> Vec<u8> {
        let mut o = Vec::new();
        let start = 20 + 2 * 40;
        o.extend_from_slice(&0x8664u16.to_le_bytes());
        o.extend_from_slice(&2u16.to_le_bytes());
        o.extend_from_slice(&0u32.to_le_bytes());
        o.extend_from_slice(&(start as u32).to_le_bytes());
        o.extend_from_slice(&(symbols.len() as u32).to_le_bytes());
        o.extend_from_slice(&[0; 4]);
        for (name, flags) in [(".text", 0x60000020u32), (".rdata$r", 0x40001040)] {
            let mut header = [0u8; 40];
            header[..name.len()].copy_from_slice(name.as_bytes());
            header[36..].copy_from_slice(&flags.to_le_bytes());
            o.extend_from_slice(&header);
        }
        let mut names = Vec::new();
        for (name, section) in symbols {
            let mut entry = [0u8; 18];
            entry[4..8].copy_from_slice(&(4 + names.len() as u32).to_le_bytes());
            names.extend_from_slice(name.as_bytes());
            names.push(0);
            entry[12..14].copy_from_slice(&section.to_le_bytes());
            entry[16] = 2;
            o.extend_from_slice(&entry);
        }
        o.extend_from_slice(&(4 + names.len() as u32).to_le_bytes());
        o.extend_from_slice(&names);
        o
    }

    fn archive(objects: &[Vec<u8>]) -> Vec<u8> {
        let mut a = b"!<arch>\n".to_vec();
        for (i, o) in objects.iter().enumerate() {
            a.extend_from_slice(format!("{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", format!("{i}.o/"), 0, 0, 0, 644, o.len()).as_bytes());
            a.extend_from_slice(o);
            if o.len() % 2 == 1 {
                a.push(b'\n');
            }
        }
        a
    }

    fn class(a: &[u8], objects: &[Vec<u8>], object: usize, symbol: usize) -> u8 {
        let base = 8 + objects[..object].iter().map(|o| 60 + o.len() + o.len() % 2).sum::<usize>() + 60;
        a[base + 20 + 2 * 40 + symbol * 18 + 16]
    }

    #[test]
    fn the_names_of_a_comdat_stay_for_others() {
        // the runtime, with a .refptr of MinGW in a COMDAT, a function of its own, one that the C uses, and a
        // COMDAT of its own (as rust_eh_personality); the C of ring, with its own .refptr in a COMDAT
        let objects = [
            coff(&[("fogu_print", 1), ("helper_of_rust", 1), (".refptr.ring_flag", 2), ("used_by_c", 1), ("only_here", 2)]),
            coff(&[(".refptr.ring_flag", 2), ("used_by_c", 0)]),
        ];
        let mut a = archive(&objects);
        super::keep_exports(&mut a).unwrap();
        assert_eq!(class(&a, &objects, 0, 0), 2, "fogu_* is for others");
        assert_eq!(class(&a, &objects, 0, 1), 3, "the rest of the runtime is not");
        assert_eq!(class(&a, &objects, 0, 2), 2, "the COMDAT stays external: the linker may keep the copy of the C");
        assert_eq!(class(&a, &objects, 0, 4), 3, "a COMDAT that only the runtime has is not for others either");
        assert_eq!(class(&a, &objects, 1, 0), 2);
        // used by another object: it keeps being external, with another name in both
        assert_eq!(class(&a, &objects, 0, 3), 2);
        assert!(a.windows(9).any(|w| w == b"Bsed_by_c") && !a.windows(9).any(|w| w == b"used_by_c"));
    }
}
