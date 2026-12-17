//! Windows resources written by hand: an icon (`RT_GROUP_ICON` and its `RT_ICON` images) and the version
//! information (`RT_VERSION`), with no `windres` nor `rc` on the machine.
//!
//! Two forms of the same resources:
//! - a COFF object with a `.rsrc` section, as `windres` writes it, for the linkers of MinGW (GNU ld) and of zig (lld);
//! - a `.res` file, as `rc` writes it, for Microsoft's linker, which converts it itself.
//!
//! This file uses nothing outside it: `build.rs` includes it too, for the icon of `fogu.exe`.

/// The largest icon file that is accepted: a bigger one only makes the executables bigger.
pub const MAX_FILE: usize = 1 << 20;
/// A PNG is used as it is, in one size: the largest one of an icon.
pub const PNG_SIDE: u32 = 256;
/// An `.ico` has at least this size, the usual one of a desktop icon.
pub const MIN_ICO_SIDE: u32 = 32;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const RT_ICON: u16 = 3;
const RT_VERSION: u16 = 16;
const RT_GROUP_ICON: u16 = 14;
/// English (United States), as `windres` and `rc` write it when nothing says otherwise.
const LANGUAGE: u16 = 0x0409;

/// One image of an icon, as in an `.ico` file: a PNG, or a bitmap without its file header.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub side: u32,
    colors: u8,
    planes: u16,
    bits: u16,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Icon {
    /// From the smallest to the largest.
    pub images: Vec<Image>,
}

impl Icon {
    /// An `.ico` or a `.png`, told apart by their first bytes.
    pub fn read(bytes: &[u8]) -> Result<Icon, String> {
        if bytes.len() > MAX_FILE {
            return Err(format!("the file has {} bytes: an icon has at most {} (1 MiB)", bytes.len(), MAX_FILE));
        }
        if bytes.starts_with(PNG_SIGNATURE) {
            return Icon::png(bytes);
        }
        if bytes.len() >= 6 && bytes[..4] == [0, 0, 1, 0] {
            return Icon::ico(bytes);
        }
        Err("not a PNG nor an ICO file".into())
    }

    /// A PNG of 256 x 256 pixels, used as it is: Windows makes the other sizes from it.
    fn png(bytes: &[u8]) -> Result<Icon, String> {
        let (width, height, depth, kind) = png_header(bytes).ok_or("a damaged PNG file")?;
        if width != height {
            return Err(format!("the image is {width} x {height}: an icon is square"));
        }
        if width < PNG_SIDE {
            return Err(format!("the image is {width} x {height}: too small, a PNG icon is {PNG_SIDE} x {PNG_SIDE} (or give an .ico with the sizes you have)"));
        }
        if width > PNG_SIDE {
            return Err(format!("the image is {width} x {height}: a PNG icon is {PNG_SIDE} x {PNG_SIDE}, the largest size of Windows (or give an .ico)"));
        }
        // what the icons of Windows have: 8 bits per channel, RGB or RGBA
        if depth != 8 || !(kind == 2 || kind == 6) {
            return Err("the PNG is not RGBA nor RGB with 8 bits per channel: save it as 32-bit RGBA".into());
        }
        Ok(Icon { images: vec![Image { side: width, colors: 0, planes: 1, bits: 32, data: bytes.to_vec() }] })
    }

    fn ico(bytes: &[u8]) -> Result<Icon, String> {
        let u16_at = |at: usize| bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let count = u16_at(4).unwrap_or(0) as usize;
        if count == 0 {
            return Err("the ICO file has no images".into());
        }
        let mut images = Vec::new();
        for i in 0..count {
            let at = 6 + 16 * i;
            let entry = bytes.get(at..at + 16).ok_or("a damaged ICO file: it ends in its list of images")?;
            let side = |b: u8| if b == 0 { 256 } else { b as u32 };
            let (width, height) = (side(entry[0]), side(entry[1]));
            let (size, offset) = (u32_at(at + 8).unwrap_or(0) as usize, u32_at(at + 12).unwrap_or(0) as usize);
            let data = bytes.get(offset..offset.saturating_add(size)).filter(|d| d.len() > 8).ok_or(format!("a damaged ICO file: image {} is outside it", i + 1))?;
            let mut bits = u16_at(at + 6).unwrap_or(0);
            // the size that the image itself says, which is the one Windows uses
            let (real_width, real_height) = if data.starts_with(PNG_SIGNATURE) {
                let (w, h, _, _) = png_header(data).ok_or(format!("a damaged ICO file: image {} is a damaged PNG", i + 1))?;
                bits = bits.max(32);
                (w, h)
            } else if data[..4] == [40, 0, 0, 0] && data.len() >= 40 {
                let int = |at: usize| i32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
                if bits == 0 {
                    bits = u16::from_le_bytes([data[14], data[15]]);
                }
                // the height counts the mask too
                (int(4).unsigned_abs(), int(8).unsigned_abs() / 2)
            } else {
                return Err(format!("image {} of the ICO file is neither a PNG nor a bitmap", i + 1));
            };
            if real_width != real_height || width != height {
                return Err(format!("image {} of the ICO file is {real_width} x {real_height}: an icon is square", i + 1));
            }
            if real_width != width {
                return Err(format!("a damaged ICO file: image {} says {width} pixels and has {real_width}", i + 1));
            }
            images.push(Image { side: width, colors: entry[2], planes: u16_at(at + 4).unwrap_or(1).max(1), bits, data: data.to_vec() });
        }
        images.sort_by_key(|i| (i.side, i.bits));
        let largest = images.last().map_or(0, |i| i.side);
        if largest < MIN_ICO_SIDE {
            return Err(format!("the largest image of the ICO file is {largest} x {largest}: too small, give one of at least {MIN_ICO_SIDE} x {MIN_ICO_SIDE} (256 x 256 is best)"));
        }
        Ok(Icon { images })
    }
}

/// Width, height, bit depth and colour type, from the `IHDR` chunk.
fn png_header(bytes: &[u8]) -> Option<(u32, u32, u8, u8)> {
    if !bytes.starts_with(PNG_SIGNATURE) || bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let int = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let (width, height) = (int(16)?, int(20)?);
    (width > 0 && height > 0).then_some((width, height, *bytes.get(24)?, *bytes.get(25)?))
}

/// What Windows shows in the properties of the file and in the Task Manager.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    /// `FileDescription` and `ProductName`.
    pub title: String,
    /// `InternalName`.
    pub name: String,
    /// `OriginalFilename`, such as `hello.exe`.
    pub file: String,
    /// Such as `1.2.0-beta.1`: the numbers go to the fixed part, the text to `FileVersion` and `ProductVersion`.
    pub version: String,
}

impl Version {
    /// `VS_VERSIONINFO`, with its texts in English (United States) and Unicode.
    fn block(&self) -> Vec<u8> {
        let mut numbers = [0u16; 4];
        let plain = self.version.split(['-', '+']).next().unwrap_or_default();
        for (slot, part) in numbers.iter_mut().zip(plain.split('.')) {
            *slot = part.parse().unwrap_or(0);
        }
        let high = (numbers[0] as u32) << 16 | numbers[1] as u32;
        let low = (numbers[2] as u32) << 16 | numbers[3] as u32;
        let mut fixed = Vec::new();
        // signature, structure version, file and product versions, flags mask, flags, Windows NT, application, subtype, date
        for value in [0xFEEF_04BD, 0x0001_0000, high, low, high, low, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0u32] {
            fixed.extend(value.to_le_bytes());
        }
        let strings: Vec<Vec<u8>> = [
            ("FileDescription", self.title.as_str()),
            ("FileVersion", self.version.as_str()),
            ("InternalName", self.name.as_str()),
            ("OriginalFilename", self.file.as_str()),
            ("ProductName", self.title.as_str()),
            ("ProductVersion", self.version.as_str()),
        ]
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| {
            let text = utf16(value);
            block(key, &text, (text.len() / 2) as u16, true, &[])
        })
        .collect();
        let table = block("040904B0", &[], 0, true, &strings);
        let string_info = block("StringFileInfo", &[], 0, true, &[table]);
        let translation = [0x09, 0x04, 0xB0, 0x04]; // English (United States), Unicode
        let var = block("Translation", &translation, 4, false, &[]);
        let var_info = block("VarFileInfo", &[], 0, true, &[var]);
        block("VS_VERSION_INFO", &fixed, fixed.len() as u16, false, &[string_info, var_info])
    }
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn pad4(bytes: &mut Vec<u8>) {
    bytes.resize(bytes.len().next_multiple_of(4), 0);
}

/// A block of the version information: length, length of the value, type (1 is text), key, value and children,
/// each one at a multiple of 4.
fn block(key: &str, value: &[u8], value_length: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0; 6];
    b.extend(utf16(key));
    pad4(&mut b);
    b.extend(value);
    for child in children {
        pad4(&mut b);
        b.extend(child);
    }
    let length = b.len() as u16;
    b[0..2].copy_from_slice(&length.to_le_bytes());
    b[2..4].copy_from_slice(&value_length.to_le_bytes());
    b[4..6].copy_from_slice(&(text as u16).to_le_bytes());
    b
}

/// The resources of an executable.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Resources {
    pub icon: Option<Icon>,
    pub version: Option<Version>,
}

/// One resource: type, number, flags of a `.res` file, content.
struct Entry {
    kind: u16,
    id: u16,
    flags: u16,
    data: Vec<u8>,
}

impl Resources {
    pub fn is_empty(&self) -> bool {
        self.icon.is_none() && self.version.is_none()
    }

    /// In the order of the tree: by type, then by number.
    fn entries(&self) -> Vec<Entry> {
        let mut entries = Vec::new();
        if let Some(icon) = &self.icon {
            // `GRPICONDIR`: the images, which are `RT_ICON` 1, 2, ...
            let mut group = vec![0, 0, 1, 0];
            group.extend((icon.images.len() as u16).to_le_bytes());
            for (i, image) in icon.images.iter().enumerate() {
                let side = if image.side >= 256 { 0 } else { image.side as u8 };
                group.extend([side, side, image.colors, 0]);
                group.extend(image.planes.to_le_bytes());
                group.extend(image.bits.to_le_bytes());
                group.extend((image.data.len() as u32).to_le_bytes());
                group.extend((i as u16 + 1).to_le_bytes());
                // moveable and discardable, as `rc` writes them
                entries.push(Entry { kind: RT_ICON, id: i as u16 + 1, flags: 0x1010, data: image.data.clone() });
            }
            entries.push(Entry { kind: RT_GROUP_ICON, id: 1, flags: 0x1030, data: group });
        }
        if let Some(version) = &self.version {
            entries.push(Entry { kind: RT_VERSION, id: 1, flags: 0x0030, data: version.block() });
        }
        entries
    }

    /// A `.res` file, for Microsoft's linker (and `lld-link`).
    pub fn res(&self) -> Vec<u8> {
        // the first one is empty and says what the file is
        let mut out = vec![0, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0];
        out.resize(32, 0);
        for e in self.entries() {
            out.extend((e.data.len() as u32).to_le_bytes());
            out.extend(32u32.to_le_bytes());
            out.extend([0xFF, 0xFF]);
            out.extend(e.kind.to_le_bytes());
            out.extend([0xFF, 0xFF]);
            out.extend(e.id.to_le_bytes());
            out.extend(0u32.to_le_bytes()); // data version
            out.extend(e.flags.to_le_bytes());
            out.extend(LANGUAGE.to_le_bytes());
            out.extend([0; 8]); // version, characteristics
            out.extend(&e.data);
            pad4(&mut out);
        }
        out
    }

    /// A COFF object with the tree of resources in a `.rsrc` section, as `windres` writes it. The linker puts
    /// the addresses of the data in it (`IMAGE_REL_*_ADDR32NB`). `machine` is that of the COFF header.
    pub fn object(&self, machine: Machine) -> Vec<u8> {
        let entries = self.entries();
        // the tree: types -> numbers -> one language each
        let mut kinds: Vec<(u16, Vec<usize>)> = Vec::new();
        for (i, e) in entries.iter().enumerate() {
            match kinds.last_mut() {
                Some((kind, all)) if *kind == e.kind => all.push(i),
                _ => kinds.push((e.kind, vec![i])),
            }
        }
        let table = |n: usize| 16 + 8 * n;
        let mut size = table(kinds.len());
        let mut kind_at = Vec::new();
        for (_, all) in &kinds {
            kind_at.push(size);
            size += table(all.len());
        }
        let mut language_at = Vec::new();
        for _ in &entries {
            language_at.push(size);
            size += table(1);
        }
        let data_entry_at = size;
        size += 16 * entries.len();
        let mut data_at = Vec::new();
        for e in &entries {
            size = size.next_multiple_of(8);
            data_at.push(size);
            size += e.data.len();
        }
        let mut section = vec![0u8; size.next_multiple_of(4)];
        let put = |section: &mut Vec<u8>, at: usize, bytes: &[u8]| section[at..at + bytes.len()].copy_from_slice(bytes);
        let directory = |section: &mut Vec<u8>, at: usize, items: &[(u32, u32)]| {
            put(section, at + 14, &(items.len() as u16).to_le_bytes());
            for (i, (id, offset)) in items.iter().enumerate() {
                put(section, at + 16 + 8 * i, &id.to_le_bytes());
                put(section, at + 20 + 8 * i, &offset.to_le_bytes());
            }
        };
        const SUBDIRECTORY: u32 = 0x8000_0000;
        let root: Vec<_> = kinds.iter().zip(&kind_at).map(|((kind, _), at)| (*kind as u32, *at as u32 | SUBDIRECTORY)).collect();
        directory(&mut section, 0, &root);
        for ((_, all), at) in kinds.iter().zip(&kind_at) {
            let items: Vec<_> = all.iter().map(|&i| (entries[i].id as u32, language_at[i] as u32 | SUBDIRECTORY)).collect();
            directory(&mut section, *at, &items);
        }
        let mut relocations = Vec::new();
        for (i, e) in entries.iter().enumerate() {
            let entry = data_entry_at + 16 * i;
            directory(&mut section, language_at[i], &[(LANGUAGE as u32, entry as u32)]);
            // the address, relative to the section until the linker adds that of the section
            put(&mut section, entry, &(data_at[i] as u32).to_le_bytes());
            put(&mut section, entry + 4, &(e.data.len() as u32).to_le_bytes());
            put(&mut section, data_at[i], &e.data);
            relocations.push(entry as u32);
        }

        const HEADER: usize = 20 + 40;
        let relocations_at = HEADER + section.len();
        let symbols_at = relocations_at + 10 * relocations.len();
        let mut out = Vec::with_capacity(symbols_at + 40);
        out.extend((machine as u16).to_le_bytes());
        out.extend(1u16.to_le_bytes()); // sections
        out.extend(0u32.to_le_bytes()); // date: the same object every time
        out.extend((symbols_at as u32).to_le_bytes());
        out.extend(2u32.to_le_bytes()); // the symbol of the section and its auxiliary record
        out.extend([0; 4]); // optional header, characteristics
        out.extend(b".rsrc\0\0\0");
        out.extend([0; 8]); // virtual size and address
        out.extend((section.len() as u32).to_le_bytes());
        out.extend((HEADER as u32).to_le_bytes());
        out.extend((relocations_at as u32).to_le_bytes());
        out.extend(0u32.to_le_bytes()); // line numbers
        out.extend((relocations.len() as u16).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        // initialised data, readable, aligned to 4
        out.extend(0x4030_0040u32.to_le_bytes());
        out.extend(&section);
        for at in &relocations {
            out.extend(at.to_le_bytes());
            out.extend(0u32.to_le_bytes()); // the symbol of the section
            out.extend(machine.address_relocation().to_le_bytes());
        }
        out.extend(b".rsrc\0\0\0");
        out.extend(0u32.to_le_bytes()); // value
        out.extend(1u16.to_le_bytes()); // section 1
        out.extend(0u16.to_le_bytes()); // type
        out.extend([3, 1]); // static, one auxiliary record
        out.extend((section.len() as u32).to_le_bytes());
        out.extend((relocations.len() as u16).to_le_bytes());
        out.extend([0; 12]);
        out.extend(4u32.to_le_bytes()); // an empty table of names
        out
    }
}

/// The processor of a COFF object.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(u16)]
pub enum Machine {
    X86_64 = 0x8664,
    Aarch64 = 0xAA64,
    X86 = 0x014C,
}

impl Machine {
    pub fn from_arch(arch: &str) -> Option<Machine> {
        match arch {
            "x86_64" => Some(Machine::X86_64),
            "aarch64" => Some(Machine::Aarch64),
            "x86" | "i686" | "i386" => Some(Machine::X86),
            _ => None,
        }
    }

    /// The relocation that writes an address relative to the image (RVA).
    fn address_relocation(self) -> u16 {
        match self {
            Machine::X86_64 => 3, // IMAGE_REL_AMD64_ADDR32NB
            Machine::Aarch64 => 2, // IMAGE_REL_ARM64_ADDR32NB
            Machine::X86 => 7, // IMAGE_REL_I386_DIR32NB
        }
    }
}

/// The resources of a PE executable: (type, number, content). For the tests, and to see what an executable has.
pub fn read_pe(bytes: &[u8]) -> Result<Vec<(u16, u16, Vec<u8>)>, String> {
    let u16_at = |at: usize| bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or("a damaged PE file");
    let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or("a damaged PE file");
    if bytes.get(..2) != Some(b"MZ") {
        return Err("not a PE file".into());
    }
    let pe = u32_at(0x3C)? as usize;
    if bytes.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Err("not a PE file".into());
    }
    let sections = u16_at(pe + 6)? as usize;
    let optional = pe + 24;
    let optional_size = u16_at(pe + 20)? as usize;
    let directories = match u16_at(optional)? {
        0x20B => optional + 112,
        0x10B => optional + 96,
        _ => return Err("a PE file of an unknown kind".into()),
    };
    // the third directory is that of the resources
    let (rva, size) = (u32_at(directories + 16)?, u32_at(directories + 20)?);
    if rva == 0 || size == 0 {
        return Ok(Vec::new());
    }
    let table = optional + optional_size;
    let mut map = Vec::new();
    for i in 0..sections {
        let at = table + 40 * i;
        let (virtual_size, address, raw_size, raw_at) = (u32_at(at + 8)?, u32_at(at + 12)?, u32_at(at + 16)?, u32_at(at + 20)?);
        map.push((address, virtual_size.max(raw_size), raw_at));
    }
    let offset = |rva: u32| {
        map.iter().find(|(address, size, _)| rva >= *address && rva < address + size).map(|(address, _, raw)| (rva - address + raw) as usize).ok_or("a damaged PE file")
    };
    let base = offset(rva)?;
    let items = |at: usize| -> Result<Vec<(u32, u32)>, &str> {
        let n = u16_at(base + at + 12)? as usize + u16_at(base + at + 14)? as usize;
        (0..n).map(|i| Ok((u32_at(base + at + 16 + 8 * i)?, u32_at(base + at + 20 + 8 * i)?))).collect()
    };
    let mut found = Vec::new();
    for (kind, kinds) in items(0)? {
        for (id, ids) in items((kinds & 0x7FFF_FFFF) as usize)? {
            for (_, entry) in items((ids & 0x7FFF_FFFF) as usize)? {
                let entry = base + entry as usize;
                let (data, length) = (offset(u32_at(entry)?)?, u32_at(entry + 4)? as usize);
                let content = bytes.get(data..data + length).ok_or("a damaged PE file")?;
                found.push((kind as u16, id as u16, content.to_vec()));
            }
        }
    }
    Ok(found)
}

/// The images of the icon that a PE executable shows, in the order of its group, if it has one.
pub fn icon_of_pe(bytes: &[u8]) -> Result<Option<Vec<Vec<u8>>>, String> {
    let all = read_pe(bytes)?;
    let Some((_, _, group)) = all.iter().find(|(kind, _, _)| *kind == RT_GROUP_ICON) else { return Ok(None) };
    let count = group.get(4..6).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])) as usize;
    let mut images = Vec::new();
    for i in 0..count {
        let id = group.get(6 + 14 * i + 12..6 + 14 * i + 14).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or("a damaged icon group")?;
        let (_, _, image) = all.iter().find(|(kind, n, _)| *kind == RT_ICON && *n == id).ok_or(format!("the icon group names image {id}, which is not there"))?;
        images.push(image.clone());
    }
    Ok(Some(images))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, depth: u8, kind: u8) -> Vec<u8> {
        let mut b = PNG_SIGNATURE.to_vec();
        b.extend(13u32.to_be_bytes());
        b.extend(b"IHDR");
        b.extend(width.to_be_bytes());
        b.extend(height.to_be_bytes());
        b.extend([depth, kind, 0, 0, 0]);
        b.extend([0; 4]); // the CRC is not read
        b
    }

    fn ico(images: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut b = vec![0, 0, 1, 0];
        b.extend((images.len() as u16).to_le_bytes());
        let mut offset = 6 + 16 * images.len();
        for (side, data) in images {
            b.extend([*side, *side, 0, 0, 1, 0, 32, 0]);
            b.extend((data.len() as u32).to_le_bytes());
            b.extend((offset as u32).to_le_bytes());
            offset += data.len();
        }
        for (_, data) in images {
            b.extend(data);
        }
        b
    }

    fn bitmap(side: i32) -> Vec<u8> {
        let mut b = 40u32.to_le_bytes().to_vec();
        b.extend(side.to_le_bytes());
        b.extend((side * 2).to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(32u16.to_le_bytes());
        b.resize(40 + (side * side * 4) as usize, 0);
        b
    }

    #[test]
    fn reads_icons() {
        let icon = Icon::read(&png(256, 256, 8, 6)).unwrap();
        assert_eq!((icon.images.len(), icon.images[0].side, icon.images[0].bits), (1, 256, 32));
        let icon = Icon::read(&ico(&[(0, png(256, 256, 8, 6)), (32, bitmap(32)), (16, bitmap(16))])).unwrap();
        assert_eq!(icon.images.iter().map(|i| i.side).collect::<Vec<_>>(), [16, 32, 256]);
        assert!(Icon::read(&ico(&[(48, bitmap(48))])).is_ok());
        let default = include_bytes!("../../assets/branding/fogu/application/fogu-app.ico");
        let toolchain = include_bytes!("../../assets/branding/fogu/toolchain/fogu-toolchain.ico");
        for file in [&default[..], &toolchain[..]] {
            assert_eq!(Icon::read(file).unwrap().images.last().unwrap().side, 256);
        }
    }

    #[test]
    fn rejects_bad_icons() {
        for (bytes, message) in [
            (b"GIF89a....".to_vec(), "not a PNG nor an ICO"),
            (b"".to_vec(), "not a PNG nor an ICO"),
            (png(256, 128, 8, 6), "256 x 128: an icon is square"),
            (png(128, 128, 8, 6), "too small"),
            (png(512, 512, 8, 6), "a PNG icon is 256 x 256"),
            (png(256, 256, 8, 3), "save it as 32-bit RGBA"),
            (png(256, 256, 16, 6), "save it as 32-bit RGBA"),
            (PNG_SIGNATURE.to_vec(), "damaged PNG"),
            (ico(&[]), "no images"),
            (ico(&[(16, bitmap(16))]), "16 x 16: too small"),
            (ico(&[(32, bitmap(16))]), "says 32 pixels and has 16"),
            (ico(&[(0, png(256, 200, 8, 6))]), "256 x 200: an icon is square"),
            (ico(&[(32, vec![1; 64])]), "neither a PNG nor a bitmap"),
            (ico(&[(32, bitmap(32))])[..30].to_vec(), "outside it"),
            (vec![0; MAX_FILE + 1], "at most"),
        ] {
            let error = Icon::read(&bytes).unwrap_err();
            assert!(error.contains(message), "{message}: {error}");
        }
    }

    #[test]
    fn version_information() {
        let v = Version { title: "My App".into(), name: "my-app".into(), file: "my-app.exe".into(), version: "1.2.3-beta.1".into() };
        let block = v.block();
        assert_eq!(u16::from_le_bytes([block[0], block[1]]) as usize, block.len());
        assert_eq!(&block[6..6 + 30], &utf16("VS_VERSION_INFO")[..30]);
        // the fixed part, after the key and its padding: 1.2.3.0
        let fixed = 6 + utf16("VS_VERSION_INFO").len();
        let fixed = fixed.next_multiple_of(4);
        assert_eq!(&block[fixed..fixed + 4], &0xFEEF_04BDu32.to_le_bytes());
        assert_eq!(&block[fixed + 8..fixed + 16], &[2, 0, 1, 0, 0, 0, 3, 0]);
        let mut text = String::from_utf16_lossy(&block.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
        // without the padding between a key and its value
        while text.contains("\0\0") {
            text = text.replace("\0\0", "\0");
        }
        for part in ["FileDescription\0My App\0", "OriginalFilename\0my-app.exe\0", "1.2.3-beta.1", "Translation"] {
            assert!(text.contains(part), "{part}");
        }
    }

    #[test]
    fn res_file() {
        let r = Resources { icon: Some(Icon::read(&png(256, 256, 8, 6)).unwrap()), version: None };
        let res = r.res();
        assert_eq!(&res[..8], &[0, 0, 0, 0, 32, 0, 0, 0]);
        // RT_ICON 1, then RT_GROUP_ICON 1
        assert_eq!(&res[32 + 8..32 + 16], &[0xFF, 0xFF, 3, 0, 0xFF, 0xFF, 1, 0]);
        let next = 32 + (32 + png(256, 256, 8, 6).len()).next_multiple_of(4);
        assert_eq!(&res[next + 8..next + 16], &[0xFF, 0xFF, 14, 0, 0xFF, 0xFF, 1, 0]);
        assert_eq!(res.len() % 4, 0);
    }

    /// The object as the linker sees it: the tree, and the addresses that it puts in.
    #[test]
    fn coff_object() {
        let icon = Icon::read(&ico(&[(32, bitmap(32)), (0, png(256, 256, 8, 6))])).unwrap();
        let version = Version { title: "T".into(), name: "t".into(), file: "t.exe".into(), version: "1".into() };
        let o = Resources { icon: Some(icon.clone()), version: Some(version) }.object(Machine::X86_64);
        let u16_at = |at: usize| u16::from_le_bytes([o[at], o[at + 1]]);
        let u32_at = |at: usize| u32::from_le_bytes(o[at..at + 4].try_into().unwrap());
        assert_eq!((u16_at(0), u16_at(2), &o[20..28]), (0x8664, 1, &b".rsrc\0\0\0"[..]));
        let (size, raw, relocs, nrelocs) = (u32_at(36) as usize, u32_at(40) as usize, u32_at(44) as usize, u16_at(52) as usize);
        assert_eq!(nrelocs, 4); // two images, the group and the version
        let section = &o[raw..raw + size];
        let s16 = |at: usize| u16::from_le_bytes([section[at], section[at + 1]]);
        let s32 = |at: usize| u32::from_le_bytes(section[at..at + 4].try_into().unwrap());
        // the types in order: RT_ICON, RT_GROUP_ICON, RT_VERSION
        assert_eq!((s16(14), s32(16), s32(24), s32(32)), (3, 3, 14, 16));
        let mut seen = Vec::new();
        for i in 0..nrelocs {
            let at = relocs + 10 * i;
            assert_eq!((u32_at(at + 4), u16_at(at + 8)), (0, 3));
            let entry = u32_at(at) as usize;
            let (data, length) = (s32(entry) as usize, s32(entry + 4) as usize);
            seen.push(section[data..data + length].to_vec());
        }
        assert_eq!(seen[0], icon.images[0].data);
        assert_eq!(seen[1], icon.images[1].data);
        assert_eq!(&seen[2][..6], &[0, 0, 1, 0, 2, 0]);
        // the symbol table
        assert_eq!((u32_at(8) as usize, u32_at(12)), (relocs + 10 * nrelocs, 2));
        assert_eq!(o.len(), relocs + 10 * nrelocs + 36 + 4);
    }
}
