//! `fogu:zip`: archives in ZIP and in tar, and data in gzip. An archive that is made is another file until it is
//! whole; one that is opened writes nothing outside of its folder, and no more than what it may.

use super::{name, path_text, reason};
use crate::base::tree::{give, Token};
use crate::per_thread;
use crate::runtime::text::{bytes, Str};
use crate::runtime::worker::{Effect, FILES};
use crate::runtime::{self, bytes::view};
use flate2::{write::GzEncoder, Compression};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;
use zip::result::ZipError;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

type Done<T> = Result<T, String>;

per_thread! {
    /// The names, and what they have, for the next call.
    static GIVEN: Vec<(String, Vec<u8>)> = Vec::new();
    static DATA: Vec<u8> = Vec::new();
}

unsafe fn text(s: Str) -> String {
    String::from_utf8_lossy(bytes(s)).into_owned()
}

unsafe fn given() -> Vec<(String, Vec<u8>)> {
    std::mem::take(GIVEN.get())
}

fn shown(p: &Path) -> String {
    String::from_utf8_lossy(&path_text(p)).into_owned()
}

fn native(p: &str) -> PathBuf {
    name(p.as_bytes()).into()
}

/// The problem of the system, or of the data.
fn why(e: &io::Error) -> String {
    if e.raw_os_error().is_some() || e.get_ref().is_none() {
        reason(e)
    } else {
        e.to_string()
    }
}

fn at<T>(done: io::Result<T>, of: &str) -> Done<T> {
    done.map_err(|e| format!("{of}: {}", why(&e)))
}

fn zipped<T>(done: Result<T, ZipError>, of: &str) -> Done<T> {
    done.map_err(|e| match e {
        ZipError::Io(e) => format!("{of}: {}", why(&e)),
        ZipError::InvalidPassword => format!("{of}: the password is not the one of the archive"),
        ZipError::UnsupportedArchive(m) if m.contains("Password") || m.contains("password") => format!("{of}: it needs a password"),
        e => format!("{of}: {e}"),
    })
}

fn names(all: Vec<String>) -> Vec<Token> {
    let mut out = vec![Token::List];
    out.extend(all.into_iter().map(|n| Token::Text(n.into_bytes())));
    out.push(Token::End);
    out
}

// ---- making ----

/// The file at `dest` is the old one until `make` has written the whole of the new one.
fn whole<T>(dest: &str, make: impl FnOnce(File) -> Done<T>) -> Done<T> {
    let to = native(dest);
    if to.file_name().is_none() || to.is_dir() {
        return Err(format!("{dest}: is not the name of a file"));
    }
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|e| format!("{dest}: {e}"))?;
    let part = to.with_file_name(format!(".fogu-{:016x}", u64::from_ne_bytes(random)));
    let file = at(File::options().read(true).write(true).create_new(true).open(&part), dest)?;
    let made = make(file).and_then(|made| at(fs::rename(&part, &to), dest).map(|()| made));
    if made.is_err() {
        let _ = fs::remove_file(&part);
    }
    made
}

/// The files and the folders of `sources`, with the name that each one has in the archive: from the last part of the
/// source, as `zip -r`. A link is what it points to.
fn collect(sources: &[(String, Vec<u8>)], dest: &str) -> Done<Vec<(PathBuf, String)>> {
    fn walk(p: &Path, name: String, inside: &mut Vec<PathBuf>, skip: Option<&Path>, out: &mut Vec<(PathBuf, String)>) -> Done<()> {
        let of = shown(p);
        let real = at(p.canonicalize(), &of)?;
        if Some(real.as_path()) == skip {
            return Ok(()); // the archive itself, when it is inside
        }
        if !real.is_dir() {
            out.push((p.into(), name));
            return Ok(());
        }
        if inside.contains(&real) {
            return Err(format!("{of}: a link to a folder that it is inside of"));
        }
        if !name.is_empty() {
            out.push((p.into(), format!("{name}/")));
        }
        inside.push(real);
        let mut children: Vec<_> = at(at(fs::read_dir(p), &of)?.collect::<io::Result<Vec<_>>>(), &of)?.into_iter().map(|c| c.path()).collect();
        children.sort();
        for c in children {
            let last = shown(Path::new(c.file_name().unwrap_or_default()));
            walk(&c, if name.is_empty() { last } else { format!("{name}/{last}") }, inside, skip, out)?;
        }
        inside.pop();
        Ok(())
    }
    let skip = native(dest).canonicalize().ok();
    let mut out = Vec::new();
    for (source, _) in sources {
        let p = native(source);
        // "." and ".." have no name: what is in them goes to the top
        let name = p.file_name().map_or(String::new(), |n| shown(Path::new(n)));
        walk(&p, name, &mut Vec::new(), skip.as_deref(), &mut out)?;
    }
    let mut seen = HashSet::new();
    match out.iter().find(|(_, name)| !seen.insert(name.as_str())) {
        Some((_, twice)) => Err(format!("{dest}: '{twice}' is there twice")),
        None => Ok(out),
    }
}

/// Seconds since 1970, and the permissions.
fn about(p: &Path) -> io::Result<(u64, u32)> {
    let m = fs::metadata(p)?;
    let when = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    #[cfg(unix)]
    let mode = std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o777;
    #[cfg(not(unix))]
    let mode = if m.is_dir() { 0o755 } else { 0o644 };
    Ok((when, mode))
}

/// In UTC. A ZIP has no time before 1980, nor of a zone.
fn date(when: u64) -> zip::DateTime {
    let (days, left) = ((when / 86400) as i64, when % 86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    let year = u16::try_from(year).unwrap_or(0);
    zip::DateTime::from_date_and_time(year, month as u8, day as u8, (left / 3600) as u8, (left / 60 % 60) as u8, (left % 60) as u8).unwrap_or_default()
}

fn options(level: i64, password: &str) -> zip::write::FileOptions<'_, 'static, ()> {
    let o = zip::write::SimpleFileOptions::default().large_file(true).last_modified_time(zip::DateTime::default());
    let o = if level == 0 { o.compression_method(CompressionMethod::Stored) } else { o.compression_method(CompressionMethod::Deflated).compression_level(Some(level)) };
    if password.is_empty() {
        o
    } else {
        o.with_aes_encryption(zip::AesMode::Aes256, password)
    }
}

/// `sources` are files; or the entries have what is in `sources`.
fn write_zip(dest: &str, sources: &[(String, Vec<u8>)], packed: bool, append: bool, level: i64, password: &str) -> Done<i64> {
    // before the new file, which can be in one of the folders
    let files = if packed { collect(sources, dest)? } else { Vec::new() };
    whole(dest, |mut file| {
        let mut w = if append {
            at(File::open(native(dest)).and_then(|mut old| io::copy(&mut old, &mut file)), dest)?;
            zipped(ZipWriter::new_append(file), dest)?
        } else {
            ZipWriter::new(file)
        };
        let o = options(level, password);
        let add = |w: &mut ZipWriter<File>, name: &str, o| match name.strip_suffix('/') {
            Some(folder) => zipped(w.add_directory(folder, o), name),
            None => w.start_file(name, o).map_err(|e| match e {
                ZipError::InvalidArchive(_) => format!("{dest}: '{name}' is there twice"),
                e => format!("{name}: {e}"),
            }),
        };
        let mut n = 0;
        if packed {
            for (path, name) in files {
                let (when, mode) = at(about(&path), &shown(&path))?;
                add(&mut w, &name, o.last_modified_time(date(when)).unix_permissions(mode))?;
                if !name.ends_with('/') {
                    at(File::open(&path).and_then(|mut f| io::copy(&mut f, &mut w)), &shown(&path))?;
                    n += 1;
                }
            }
        } else {
            for (name, data) in sources {
                let folder = name.ends_with('/');
                add(&mut w, name, o.unix_permissions(if folder { 0o755 } else { 0o644 }))?;
                if !folder {
                    at(w.write_all(data), name)?;
                    n += 1;
                }
            }
        }
        zipped(w.finish(), dest)?;
        Ok(n)
    })
}

fn is_gzip(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.ends_with(".gz") || p.ends_with(".tgz")
}

fn write_tar(dest: &str, sources: &[(String, Vec<u8>)]) -> Done<i64> {
    fn fill<W: Write>(to: W, files: &[(PathBuf, String)]) -> Done<(W, i64)> {
        let mut b = tar::Builder::new(to);
        let mut n = 0;
        for (path, name) in files {
            let of = shown(path);
            let (when, mode) = at(about(path), &of)?;
            let mut h = tar::Header::new_gnu();
            h.set_mtime(when);
            h.set_mode(mode);
            if name.ends_with('/') {
                h.set_entry_type(tar::EntryType::Directory);
                h.set_size(0);
                at(b.append_data(&mut h, name, io::empty()), &of)?;
            } else {
                let file = at(File::open(path), &of)?;
                let size = at(file.metadata(), &of)?.len();
                h.set_entry_type(tar::EntryType::Regular);
                h.set_size(size);
                let mut file = file.take(size);
                at(b.append_data(&mut h, name, &mut file), &of)?;
                // the archive would be another one after this file
                if file.limit() != 0 {
                    return Err(format!("{of}: it became smaller while it was read"));
                }
                n += 1;
            }
        }
        Ok((at(b.into_inner(), "tar")?, n))
    }
    let files = collect(sources, dest)?;
    whole(dest, |file| {
        let file = BufWriter::new(file);
        let (mut file, n) = if is_gzip(dest) {
            let (z, n) = fill(GzEncoder::new(file, Compression::default()), &files)?;
            (at(z.finish(), dest)?, n)
        } else {
            fill(file, &files)?
        };
        at(file.flush(), dest)?;
        Ok(n)
    })
}

// ---- opening ----

fn open(src: &str) -> Done<ZipArchive<BufReader<File>>> {
    let file = at(File::open(native(src)), src)?;
    zipped(ZipArchive::new(BufReader::new(file)), src)
}

type Entry<'a> = zip::read::ZipFile<'a, BufReader<File>>;

fn entry<'a>(a: &'a mut ZipArchive<BufReader<File>>, i: usize, password: &str, src: &str) -> Done<Entry<'a>> {
    zipped(if password.is_empty() { a.by_index(i) } else { a.by_index_decrypt(i, password.as_bytes()) }, src)
}

fn title(e: &Entry) -> String {
    e.name().map(|n| n.into_owned()).unwrap_or_else(|_| String::from_utf8_lossy(e.name_raw()).into_owned())
}

/// Where an entry goes, from the folder: `None` if it is not inside of it.
fn inside(name: &str) -> Option<PathBuf> {
    // `C:x`, and `a\..\..\b`, are only names in some systems
    if name.contains(['\\', '\0']) || name.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let mut out = PathBuf::new();
    for c in Path::new(name).components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

/// A link at `rel` that points to `target` stays inside of `dest`: the `..` come first, do not go above it, and go only
/// through real folders.
fn good_link(dest: &Path, rel: &Path, target: &Path) -> bool {
    let above: Vec<_> = rel.parent().map_or(Vec::new(), |p| p.components().collect());
    let (mut ups, mut named) = (0, false);
    for c in target.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => return false,
            Component::ParentDir if named => return false,
            Component::ParentDir => ups += 1,
            Component::Normal(_) => named = true,
            Component::CurDir => {}
        }
    }
    if target.as_os_str().is_empty() || ups > above.len() {
        return false;
    }
    let mut p = dest.to_path_buf();
    ups == 0
        || above.iter().all(|n| {
            p.push(n);
            !fs::symlink_metadata(&p).is_ok_and(|m| m.is_symlink())
        })
}

/// Writes what is in an archive, in a folder and with a limit.
struct Target {
    dest: PathBuf,
    real: PathBuf,
    src: String,
    left: u64,
    out: Vec<String>,
}

impl Target {
    fn new(src: &str, dest: &str, most: i64) -> Done<Target> {
        let folder = native(dest);
        at(fs::create_dir_all(&folder), dest)?;
        let real = at(folder.canonicalize(), dest)?;
        Ok(Target { dest: folder, real, src: src.into(), left: most as u64, out: Vec::new() })
    }

    fn outside(&self, name: &str) -> String {
        format!("{}: '{name}' would be outside of the folder", self.src)
    }

    fn folder(&self, rel: &Path, name: &str) -> Done<()> {
        // through a link that was there, or that came in the archive: seen before anything is made there
        let mut p = self.dest.clone();
        for c in rel.components() {
            p.push(c);
            if fs::symlink_metadata(&p).is_ok_and(|m| m.is_symlink()) && !p.canonicalize().is_ok_and(|r| r.starts_with(&self.real)) {
                return Err(self.outside(name));
            }
        }
        at(fs::create_dir_all(&p), &shown(&p))
    }

    /// The place of a file or of a link, free of what was there.
    fn place(&self, rel: &Path, name: &str) -> Done<PathBuf> {
        if rel.as_os_str().is_empty() {
            return Err(format!("{}: a file with no name", self.src));
        }
        self.folder(rel.parent().unwrap_or(Path::new("")), name)?;
        let p = self.dest.join(rel);
        // never through a link
        if fs::symlink_metadata(&p).is_ok_and(|m| m.is_symlink()) {
            at(fs::remove_file(&p), &shown(&p))?;
        }
        Ok(p)
    }

    fn link(&mut self, rel: &Path, name: &str, target: &str) -> Done<()> {
        if !good_link(&self.dest, rel, Path::new(target)) {
            return Err(format!("{}: the link '{name}' points outside of the folder, to '{target}'", self.src));
        }
        let p = self.place(rel, name)?;
        // on Windows a link needs a permission: the file has where it points to
        #[cfg(unix)]
        let made = fs::remove_file(&p).or(Ok(())).and_then(|()| std::os::unix::fs::symlink(target, &p));
        #[cfg(target_os = "wasi")]
        let made = fs::remove_file(&p).or(Ok(())).and_then(|()| {
            let (to, at) = (std::ffi::CString::new(target)?, std::ffi::CString::new(super::path_text(&p))?);
            if unsafe { libc::symlink(to.as_ptr(), at.as_ptr()) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
        });
        #[cfg(not(any(unix, target_os = "wasi")))]
        let made = fs::write(&p, target);
        at(made, &shown(&p))?;
        self.out.push(shown(&p));
        Ok(())
    }

    fn file(&mut self, rel: &Path, name: &str, data: &mut impl Read, mode: Option<u32>) -> Done<()> {
        let p = self.place(rel, name)?;
        let of = shown(&p);
        let mut w = at(File::create(&p), &of)?;
        let n = at(io::copy(&mut data.take(self.left.saturating_add(1)), &mut w), &format!("{}: {name}", self.src))?;
        if n > self.left {
            drop(w);
            let _ = fs::remove_file(&p);
            return Err(too_much(&self.src));
        }
        self.left -= n;
        // never the bits that give the rights of another user
        #[cfg(unix)]
        if let Some(mode) = mode {
            at(w.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode & 0o777)), &of)?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        self.out.push(of);
        Ok(())
    }
}

fn too_much(src: &str) -> String {
    format!("{src}: it has more than `maxSize`")
}

fn unzip(src: &str, dest: &str, only: &[(String, Vec<u8>)], password: &str, most: i64) -> Done<Vec<Token>> {
    let mut a = open(src)?;
    let wanted = |name: &str| only.is_empty() || only.iter().any(|(o, _)| name.strip_prefix(o.trim_end_matches('/')).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')));
    // all the names first: one that is bad, and nothing is written
    let mut found = Vec::new();
    for i in 0..a.len() {
        let name = title(&zipped(a.by_index_raw(i), src)?);
        if wanted(&name) {
            let rel = inside(&name).ok_or_else(|| format!("{src}: '{name}' would be outside of the folder"))?;
            found.push((i, name, rel));
        }
    }
    for (o, _) in only {
        if !found.iter().any(|(_, name, _)| name.strip_prefix(o.trim_end_matches('/')).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))) {
            return Err(format!("{src}: '{o}' is not there"));
        }
    }
    let mut to = Target::new(src, dest, most)?;
    for (i, name, rel) in found {
        let mut e = entry(&mut a, i, password, src)?;
        if e.is_symlink() {
            let mut target = Vec::new();
            at((&mut e).take(4096).read_to_end(&mut target), src)?;
            to.link(&rel, &name, &String::from_utf8_lossy(&target))?;
        } else if e.is_dir() {
            to.folder(&rel, &name)?;
        } else {
            let mode = e.unix_mode();
            to.file(&rel, &name, &mut e, mode)?;
        }
    }
    Ok(names(to.out))
}

fn tar_of(src: &str) -> Done<tar::Archive<Box<dyn Read>>> {
    let mut file = BufReader::new(at(File::open(native(src)), src)?);
    // by what it is, and not by its name
    let gzip = at(io::BufRead::fill_buf(&mut file), src)?.starts_with(&[0x1f, 0x8b]);
    Ok(tar::Archive::new(if gzip { Box::new(flate2::read::MultiGzDecoder::new(file)) } else { Box::new(file) }))
}

fn untar(src: &str, dest: &str, most: i64) -> Done<Vec<Token>> {
    let mut a = tar_of(src)?;
    let mut to = Target::new(src, dest, most)?;
    for e in at(a.entries(), src)? {
        let mut e = at(e, src)?;
        let name = String::from_utf8_lossy(&e.path_bytes()).into_owned();
        let rel = inside(&name).ok_or_else(|| to.outside(&name))?;
        let kind = e.header().entry_type();
        let target = || e.link_name_bytes().map(|t| String::from_utf8_lossy(&t).into_owned()).unwrap_or_default();
        if kind.is_dir() {
            to.folder(&rel, &name)?;
        } else if kind.is_symlink() {
            let target = target();
            to.link(&rel, &name, &target)?;
        } else if kind.is_hard_link() {
            // a copy of a file that came before
            let target = target();
            let from = inside(&target).map(|t| to.dest.join(t)).filter(|t| t.canonicalize().is_ok_and(|r| r.starts_with(&to.real) && r.is_file()));
            let from = from.ok_or_else(|| format!("{src}: the link '{name}' points to '{target}', which is not a file of the archive"))?;
            if to.dest.join(&rel) != from {
                let mode = at(about(&from), src)?.1;
                let mut file = at(File::open(&from), src)?;
                to.file(&rel, &name, &mut file, Some(mode))?;
            }
        } else if kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse() {
            let mode = e.header().mode().ok();
            to.file(&rel, &name, &mut e, mode)?;
        } else if !kind.is_pax_global_extensions() {
            return Err(format!("{src}: '{name}' is not a file, a folder or a link"));
        }
    }
    Ok(names(to.out))
}

fn listed(name: String, size: u64, packed: u64, folder: bool, locked: bool, when: String) -> [Token; 8] {
    let (size, packed) = (Token::Int(size as i64), Token::Int(packed as i64));
    [Token::List, Token::Text(name.into_bytes()), size, packed, Token::Bool(folder), Token::Bool(locked), Token::Text(when.into_bytes()), Token::End]
}

fn list_zip(src: &str) -> Done<Vec<Token>> {
    let mut a = open(src)?;
    let mut out = vec![Token::List];
    for i in 0..a.len() {
        let e = zipped(a.by_index_raw(i), src)?;
        let when = e.last_modified().map_or(String::new(), |d| format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", d.year(), d.month(), d.day(), d.hour(), d.minute(), d.second()));
        out.extend(listed(title(&e), e.size(), e.compressed_size(), e.is_dir(), e.encrypted(), when));
    }
    out.push(Token::End);
    Ok(out)
}

fn list_tar(src: &str) -> Done<Vec<Token>> {
    let mut a = tar_of(src)?;
    let mut out = vec![Token::List];
    for e in at(a.entries(), src)? {
        let e = at(e, src)?;
        let when = date(e.header().mtime().unwrap_or(0));
        let when = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", when.year(), when.month(), when.day(), when.hour(), when.minute(), when.second());
        out.extend(listed(String::from_utf8_lossy(&e.path_bytes()).into_owned(), e.size(), e.size(), e.header().entry_type().is_dir(), false, when));
    }
    out.push(Token::End);
    Ok(out)
}

fn read_all(from: impl Read, most: i64, of: &str) -> Done<Vec<u8>> {
    let mut out = Vec::new();
    at(from.take((most as u64).saturating_add(1)).read_to_end(&mut out), of)?;
    if out.len() as u64 > most as u64 {
        return Err(too_much(of));
    }
    Ok(out)
}

fn read_zip(src: &str, name: &str, password: &str, most: i64) -> Done<Vec<u8>> {
    let mut a = open(src)?;
    let i = a.index_for_name(name).ok_or_else(|| format!("{src}: '{name}' is not there"))?;
    let e = entry(&mut a, i, password, src)?;
    read_all(e, most, src)
}

// ---- for the module ----

/// One more name for the next call, with what it has.
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_put(name: Str, data: i64) {
    GIVEN.get().push((text(name), view(data).to_vec()));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_name(name: Str) {
    GIVEN.get().push((text(name), Vec::new()));
}

unsafe fn number(done: Done<i64>) -> i64 {
    give(done.map(|n| vec![Token::Int(n)]))
}
/// To `fogu_zip_data`.
unsafe fn keep(done: Done<Vec<u8>>) -> i64 {
    give(done.map(|data| {
        *DATA.get() = data;
        vec![Token::Null]
    }))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_data() -> i64 {
    runtime::bytes::new(&std::mem::take(DATA.get()))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_zip_write(dest: Str, packed: i64, append: i64, level: i64, password: Str) -> i64 {
    let (dest, all, password) = (text(dest), given(), text(password));
    number(FILES.call(Effect::Changes, move || write_zip(&dest, &all, packed != 0, append != 0, level, &password)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_unzip(src: Str, dest: Str, password: Str, most: i64) -> i64 {
    let (src, dest, only, password) = (text(src), text(dest), given(), text(password));
    give(FILES.call(Effect::Changes, move || unzip(&src, &dest, &only, &password, most)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_read(src: Str, name: Str, password: Str, most: i64) -> i64 {
    let (src, name, password) = (text(src), text(name), text(password));
    keep(FILES.call(Effect::Reads, move || read_zip(&src, &name, &password, most)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_list(src: Str, tar: i64) -> i64 {
    let src = text(src);
    give(FILES.call(Effect::Reads, move || if tar != 0 { list_tar(&src) } else { list_zip(&src) }))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_tar(dest: Str) -> i64 {
    let (dest, all) = (text(dest), given());
    number(FILES.call(Effect::Changes, move || write_tar(&dest, &all)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_untar(src: Str, dest: Str, most: i64) -> i64 {
    let (src, dest) = (text(src), text(dest));
    give(FILES.call(Effect::Changes, move || untar(&src, &dest, most)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_gzip(data: i64, level: i64) -> i64 {
    let mut z = GzEncoder::new(Vec::new(), Compression::new(level as u32));
    keep(at(z.write_all(view(data)).and_then(|()| z.finish()), "gzip"))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_gunzip(data: i64, most: i64) -> i64 {
    let data = view(data);
    keep(if data.starts_with(&[0x1f, 0x8b]) { read_all(flate2::read::MultiGzDecoder::new(data), most, "gunzip") } else { Err("gunzip: it is not gzip".into()) })
}
/// The file `src`, in gzip or out of it.
#[no_mangle]
pub unsafe extern "C" fn fogu_zip_file(src: Str, dest: Str, open: i64, level: i64, most: i64) -> i64 {
    let (src, dest) = (text(src), text(dest));
    number(FILES.call(Effect::Changes, move || {
        let mut from = BufReader::new(at(File::open(native(&src)), &src)?);
        if open != 0 && !at(io::BufRead::fill_buf(&mut from), &src)?.starts_with(&[0x1f, 0x8b]) {
            return Err(format!("{src}: it is not gzip"));
        }
        whole(&dest, |to| {
            if open == 0 {
                let mut z = GzEncoder::new(to, Compression::new(level as u32));
                at(io::copy(&mut from, &mut z).and_then(|_| z.finish()), &src)?;
            } else {
                let most = most as u64;
                let n = at(io::copy(&mut flate2::read::MultiGzDecoder::new(from).take(most.saturating_add(1)), &mut BufWriter::new(to)), &src)?;
                if n > most {
                    return Err(too_much(&src));
                }
            }
            Ok(0)
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside() {
        for bad in ["../x", "/etc/x", "a/../../x", "C:\\x", "C:x", "a\\..\\..\\x", "a/../x"] {
            assert_eq!(inside(bad), None, "{bad}");
        }
        assert_eq!(inside("./a/b/"), Some("a/b".into()));
    }

    #[test]
    fn links_stay_inside() {
        let to = Path::new("/no/such/folder");
        let good = |rel: &str, target: &str| good_link(to, Path::new(rel), Path::new(target));
        assert!(good("l", "a") && good("d/l", "../a") && good("d/l", "b/c"));
        assert!(!good("l", "../a") && !good("l", "/etc") && !good("d/l", "x/../../../a") && !good("d/l", "") && !good("d/l", "../../a"));
    }

    #[test]
    fn dates() {
        let d = date(1709210096); // 2024-02-29T12:34:56Z
        assert_eq!((d.year(), d.month(), d.day(), d.hour(), d.minute(), d.second()), (2024, 2, 29, 12, 34, 56));
        assert_eq!(date(0).year(), 1980);
    }
}
