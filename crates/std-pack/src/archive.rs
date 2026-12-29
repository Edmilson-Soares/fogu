//! A program may have another Rust library (`link` in fogu.json), with its own copy of the standard
//! library of Rust: the linker would find the same names twice. So, of the runtime, only the functions
//! `fogu_*` are for others. In ELF the other names become weak, which give way to those of the program. In
//! COFF they become local, or get another name if a second object of the archive uses them; one of a COMDAT
//! section that another object of the archive also has stays as it is, as the linker keeps only one of the
//! copies, and it may be the other one (the `.refptr.*` of MinGW, which C and Rust both make). In Mach-O
//! nothing changes: its linker takes the first one.
//!
//! A weak name of ELF is shared with the other library, so it may only be code or a constant: the state of
//! each copy of Rust (its count of panics, its handles) is its own. The optimiser of the whole runtime already
//! makes it local, and here a name that can be written to is refused.
//!
//! The runtime is one big object, and both formats say the number of sections in another way when it is over
//! about 65,000. What is not understood is an error: a runtime left as it was fails much later, in the linker
//! of whoever has a Rust library.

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
    /// In ELF, it can be written to: two copies of Rust cannot share it.
    state: bool,
}

/// Where the fields of ELF are, which depend on the size of an address: 64 or 32 bits.
struct Elf<'a> {
    b: &'a [u8],
    wide: bool,
    sections: usize,
    section_size: usize,
}

struct Section {
    name: usize,
    kind: usize,
    flags: usize,
    start: usize,
    length: usize,
    link: usize,
}

const SYMBOLS: usize = 2;
const SYMBOL_SECTIONS: usize = 18;
/// The number of a section that does not fit in 16 bits: it is in another table.
const ELSEWHERE: u16 = 0xFFFF;

impl Elf<'_> {
    fn address(&self, at: usize) -> Option<usize> {
        if self.wide { u64_at(self.b, at) } else { u32_at(self.b, at) }
    }

    fn section(&self, i: usize) -> Option<Section> {
        let at = self.sections.checked_add(i.checked_mul(self.section_size)?)?;
        let (flags, start, length, link) = if self.wide { (0x08, 0x18, 0x20, 0x28) } else { (0x08, 0x10, 0x14, 0x18) };
        Some(Section {
            name: u32_at(self.b, at)?,
            kind: u32_at(self.b, at + 4)?,
            flags: self.address(at + flags)?,
            start: self.address(at + start)?,
            length: self.address(at + length)?,
            link: u32_at(self.b, at + link)?,
        })
    }
}

/// Symbols that other objects see.
fn elf(b: &[u8]) -> Option<Vec<Symbol>> {
    let wide = match (b.get(4)?, b.get(5)?) {
        (2, 1) => true,
        (1, 1) => false,
        _ => return None,
    };
    let (table, sizes) = if wide { (0x28, 0x3A) } else { (0x20, 0x2E) };
    let mut elf = Elf { b, wide, sections: 0, section_size: u16_at(b, sizes)? as usize };
    elf.sections = elf.address(table)?;
    if elf.sections == 0 {
        return Some(Vec::new());
    }
    // too many for the header: the first section, which is no section, has the numbers
    let first = elf.section(0)?;
    let count = match u16_at(b, sizes + 2)? {
        0 => first.length,
        n => n as usize,
    };
    let names = match u16_at(b, sizes + 4)? {
        ELSEWHERE => first.link,
        n => n as usize,
    };
    let names = elf.section(names)?.start;
    let (size, info_at, section_at) = if wide { (24, 4, 6) } else { (16, 12, 14) };
    let mut out = Vec::new();
    for i in 0..count {
        let symbols = elf.section(i)?;
        if symbols.kind != SYMBOLS {
            continue;
        }
        let texts = elf.section(symbols.link)?.start;
        let mut far = None;
        for k in 0..count {
            let s = elf.section(k)?;
            if s.kind == SYMBOL_SECTIONS && s.link == i {
                far = Some(s.start);
            }
        }
        for k in 0..symbols.length / size {
            let at = symbols.start + k * size;
            let info = *b.get(at + info_at)?;
            if info >> 4 != 1 {
                continue;
            }
            let section = match u16_at(b, at + section_at)? {
                ELSEWHERE => u32_at(b, far? + k * 4)?,
                // absolute, and common: in no section
                n if n >= 0xFF00 => 0,
                n => n as usize,
            };
            let defined = u16_at(b, at + section_at)? != 0;
            let writable = section != 0 && {
                let s = elf.section(section)?;
                let name = text(b, names + s.name)?;
                // these are only written to by the loader, before the program starts
                let constant = [&b".data.rel.ro"[..], b".init_array", b".fini_array"].iter().any(|c| name.starts_with(c));
                s.flags & 1 != 0 && !constant
            };
            out.push(Symbol {
                name: text(b, texts + u32_at(b, at)?)?.to_vec(),
                defined,
                place: at + info_at,
                quiet: 2 << 4 | info & 15,
                name_at: None,
                comdat: false,
                state: writable || (defined && section == 0),
            });
        }
    }
    Some(out)
}

/// An object of COFF with more sections than 16 bits can count (`/bigobj`): these are the first bytes, with the
/// version (2), and x86-64. With version 0 it is not an object: it is a function that a DLL has.
const BIG_COFF: &[u8] = &[0, 0, 0xFF, 0xFF, 2, 0, 0x64, 0x86];

fn coff(b: &[u8]) -> Option<Vec<Symbol>> {
    let big = b.starts_with(BIG_COFF);
    let (start, count) = if big { (u32_at(b, 48)?, u32_at(b, 52)?) } else { (u32_at(b, 8)?, u32_at(b, 12)?) };
    // the number of the section of a symbol has 32 bits in the big one, and what is after it moves
    let (size, class) = if big { (20, 18) } else { (18, 16) };
    const COMDAT: usize = 0x1000;
    let sections = if big { 56 } else { 20 + u16_at(b, 16)? as usize };
    let comdat = |section: usize| -> Option<bool> {
        let at = sections + section.checked_sub(1)? * 40;
        Some(u32_at(b, at + 36)? & COMDAT != 0)
    };
    let names = start + count * size;
    let mut out = Vec::new();
    let mut i = 0;
    while i < count {
        let at = start + i * size;
        let name_at = if u32_at(b, at)? == 0 { Some(names + u32_at(b, at + 4)?) } else { None };
        let name = match name_at {
            Some(from) => text(b, from)?,
            None => {
                let short = b.get(at..at + 8)?;
                &short[..short.iter().position(|c| *c == 0).unwrap_or(8)]
            }
        };
        // external, and local
        let section = if big { u32_at(b, at + 12)? } else { u16_at(b, at + 12)? as usize };
        let defined = section != 0;
        // (the last numbers are absolute and debug symbols, which are in no section)
        let comdat = defined && section < if big { 0xFFFF_FFF0 } else { 0xFFF0 } && comdat(section)?;
        if *b.get(at + class)? == 2 {
            out.push(Symbol { name: name.to_vec(), defined, place: at + class, quiet: 3, name_at, comdat, state: false });
        }
        i += 1 + *b.get(at + class + 1)? as usize;
    }
    Some(out)
}

/// Changes the archive in place; gives the number of symbols that are no longer for others, or nothing if no
/// object that it can read is the runtime.
pub fn keep_exports(archive: &mut [u8]) -> Result<Option<usize>, String> {
    if !archive.starts_with(b"!<arch>\n") {
        return Err("it is not an archive".into());
    }
    let mut objects = Vec::new();
    let mut at = 8;
    while at + 60 <= archive.len() {
        let size: usize = std::str::from_utf8(&archive[at + 48..at + 58]).ok().and_then(|s| s.trim().parse().ok()).ok_or("a size is wrong")?;
        let body = archive.get(at + 60..at + 60 + size).ok_or("it ends too soon")?;
        let symbols = if body.starts_with(b"\x7fELF") {
            elf(body)
        } else if body.starts_with(&[0x64, 0x86]) || body.starts_with(BIG_COFF) {
            coff(body)
        } else {
            Some(Vec::new())
        };
        objects.push((at + 60, symbols.ok_or("an object is not understood")?));
        at += 60 + size + size % 2;
    }
    let mut changed = None;
    let mut renamed: HashSet<Vec<u8>> = HashSet::new();
    for (i, (base, symbols)) in objects.iter().enumerate() {
        // the runtime is one object; the others are the parts of Rust that the compiler gives apart
        if !symbols.iter().any(|s| s.defined && s.name.starts_with(PREFIX)) {
            continue;
        }
        let changed = changed.get_or_insert(0);
        let used = |name: &[u8]| objects.iter().enumerate().any(|(k, o)| k != i && o.1.iter().any(|s| !s.defined && s.name == name));
        let also = |name: &[u8]| objects.iter().enumerate().any(|(k, o)| k != i && o.1.iter().any(|s| s.defined && s.name == name));
        // with `@`: the constants of Visual C++, which any number of objects may have
        for s in symbols.iter().filter(|s| s.defined && !s.name.starts_with(PREFIX) && !s.name.contains(&b'@') && !(s.comdat && also(&s.name))) {
            if s.state {
                return Err(format!("two copies of Rust would share the variable `{}`", String::from_utf8_lossy(&s.name)));
            }
            *changed += 1;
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

    /// The same symbols in the format of the objects with many sections.
    fn big_coff(symbols: &[(&str, u32)]) -> Vec<u8> {
        let mut o = super::BIG_COFF.to_vec();
        o.resize(44, 0);
        o.extend_from_slice(&2u32.to_le_bytes());
        o.extend_from_slice(&(56u32 + 2 * 40).to_le_bytes());
        o.extend_from_slice(&(symbols.len() as u32).to_le_bytes());
        for flags in [0x60000020u32, 0x40001040] {
            o.extend_from_slice(&[0; 36]);
            o.extend_from_slice(&flags.to_le_bytes());
        }
        let mut names = Vec::new();
        for (name, section) in symbols {
            let mut entry = [0u8; 20];
            entry[4..8].copy_from_slice(&(4 + names.len() as u32).to_le_bytes());
            names.extend_from_slice(name.as_bytes());
            names.push(0);
            entry[12..16].copy_from_slice(&section.to_le_bytes());
            entry[18] = 2;
            o.extend_from_slice(&entry);
        }
        o.extend_from_slice(&(4 + names.len() as u32).to_le_bytes());
        o.extend_from_slice(&names);
        o
    }

    #[test]
    fn coff_with_many_sections() {
        let object = big_coff(&[("fogu_print", 1), ("helper_of_rust", 1), ("rust_eh_personality", 2), ("absolute", u32::MAX)]);
        let mut a = archive(&[object]);
        assert_eq!(super::keep_exports(&mut a), Ok(Some(3)));
        let class = |symbol: usize| a[8 + 60 + 56 + 2 * 40 + symbol * 20 + 18];
        assert_eq!([class(0), class(1), class(2), class(3)], [2, 3, 3, 3]);
    }

    /// An ELF object: `empty` sections, then .text, .data.rel.ro.x, .bss.x and the tables. The symbols are global:
    /// (name, section after the empty ones; `None` if it is not defined). Also gives where the symbols are.
    fn elf(wide: bool, empty: usize, symbols: &[(&str, Option<usize>)]) -> (Vec<u8>, usize) {
        let word = |o: &mut Vec<u8>, n: usize| if wide { o.extend((n as u64).to_le_bytes()) } else { o.extend((n as u32).to_le_bytes()) };
        let (header, symbol_size) = if wide { (64, 24) } else { (52, 16) };
        let mut o = vec![0u8; header];
        let texts = o.len();
        let mut place = Vec::new();
        for text in ["", ".text", ".data.rel.ro.x", ".bss.x"].iter().chain(symbols.iter().map(|(name, _)| name)) {
            place.push(o.len() - texts);
            o.extend(text.bytes());
            o.push(0);
        }
        let first = 1 + empty; // after the one that is no section
        let table = o.len();
        let mut far = Vec::new();
        for (i, (_, section)) in symbols.iter().enumerate() {
            let number = section.map_or(0, |s| first + s);
            let short = if number >= 0xFF00 { 0xFFFF } else { number as u16 };
            far.extend((if short == 0xFFFF { number as u32 } else { 0 }).to_le_bytes());
            let mut entry = vec![0u8; symbol_size];
            entry[..4].copy_from_slice(&(place[4 + i] as u32).to_le_bytes());
            let info = if wide { 4 } else { 12 };
            entry[info] = 1 << 4 | 1;
            entry[info + 2..info + 4].copy_from_slice(&short.to_le_bytes());
            o.extend(entry);
        }
        let far_at = o.len();
        o.extend(&far);
        let start = o.len();
        let count = first + 6;
        let (many, strings) = (count >= 0xFF00, first + 5);
        let mut section = |name: usize, kind: u32, flags: usize, at: usize, length: usize, link: usize| {
            o.extend((name as u32).to_le_bytes());
            o.extend(kind.to_le_bytes());
            for n in [flags, 0, at, length] {
                word(&mut o, n);
            }
            o.extend((link as u32).to_le_bytes());
            o.extend([0; 4]);
            word(&mut o, 0);
            word(&mut o, 0);
        };
        section(0, 0, 0, 0, if many { count } else { 0 }, if many { strings } else { 0 });
        for _ in 0..empty {
            section(0, 1, 0, 0, 0, 0);
        }
        section(place[1], 1, 6, 0, 0, 0);
        section(place[2], 1, 3, 0, 0, 0);
        section(place[3], 8, 3, 0, 0, 0);
        section(0, 2, 0, table, symbols.len() * symbol_size, strings);
        section(0, 18, 0, far_at, far.len(), first + 3);
        section(0, 3, 0, texts, table - texts, 0);
        o[..6].copy_from_slice(&[0x7F, b'E', b'L', b'F', if wide { 2 } else { 1 }, 1]);
        let sizes = if wide { 0x3A } else { 0x2E };
        let at = if wide { 0x28 } else { 0x20 };
        o[at..at + 4].copy_from_slice(&(start as u32).to_le_bytes());
        for (i, n) in [if wide { 64 } else { 40 }, if many { 0 } else { count }, if many { 0xFFFF } else { strings }].into_iter().enumerate() {
            o[sizes + i * 2..sizes + i * 2 + 2].copy_from_slice(&(n as u16).to_le_bytes());
        }
        (o, table)
    }

    #[test]
    fn elf_of_any_size() {
        let symbols = [("fogu_print", Some(0)), ("rust_eh_personality", Some(0)), ("EMPTY_PANIC", Some(1)), ("malloc", None)];
        for wide in [true, false] {
            // with 65,279 the sections of the symbols are in the other table, and the header has no number
            for empty in [0, 65_270, 65_279, 70_000] {
                let (object, table) = elf(wide, empty, &symbols);
                let mut a = archive(&[object]);
                assert_eq!(super::keep_exports(&mut a), Ok(Some(2)), "{wide} {empty}");
                let (size, info) = if wide { (24, 4) } else { (16, 12) };
                let binding = |i: usize| a[8 + 60 + table + i * size + info] >> 4;
                assert_eq!([binding(0), binding(1), binding(2), binding(3)], [1, 2, 2, 1], "{wide} {empty}");
            }
        }
    }

    #[test]
    fn a_variable_is_never_shared() {
        for wide in [true, false] {
            for empty in [0, 70_000] {
                let (object, _) = elf(wide, empty, &[("fogu_print", Some(0)), ("PANIC_COUNT", Some(2))]);
                let e = super::keep_exports(&mut archive(&[object])).unwrap_err();
                assert!(e.contains("PANIC_COUNT"), "{e}");
            }
        }
    }

    #[test]
    fn an_archive_without_the_runtime() {
        let (object, _) = elf(true, 0, &[("_Unwind_Resume", Some(0))]);
        assert_eq!(super::keep_exports(&mut archive(&[object])), Ok(None));
    }
}
