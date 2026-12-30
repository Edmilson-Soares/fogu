//! `fogu:io`: files, folders, paths, the environment and processes.

use super::{code, name, path_text, reason};
use crate::buffer::Buffer;
use crate::global::Global;
use crate::runtime::{self, bytes::view};
use crate::runtime::output::{die, finish_output, fogu_flush, Stream};
use crate::runtime::text::{bytes, Str};
use crate::runtime::worker::{self, Effect, FILES};
use std::ffi::{c_int, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub(super) static TEXT: Global<Buffer> = Global::new(Buffer::new());
static PROBLEM: Global<Buffer> = Global::new(Buffer::new());
/// The code of the problem, or nothing.
static CODE: Global<Buffer> = Global::new(Buffer::new());
pub(super) static STDERR: Global<Buffer> = Global::new(Buffer::new());
/// The lines of a file, the names in a folder or the arguments of the program.
static ITEMS: Global<Vec<Buffer>> = Global::new(Vec::new());

#[no_mangle]
pub unsafe extern "C" fn fogu_io_text() -> Str {
    TEXT.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_problem() -> Str {
    PROBLEM.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_code() -> Str {
    CODE.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_stderr() -> Str {
    STDERR.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_item_count() -> i64 {
    ITEMS.get().len() as i64
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_item(i: i64) -> Str {
    ITEMS.get()[i as usize].pointer()
}

/// What to tell the program: `<path>: <why>`.
pub(super) struct Problem {
    text: Vec<u8>,
    code: &'static str,
}
pub(super) type Done<T = ()> = Result<T, Problem>;

pub(super) fn problem(path: &[u8], why: impl AsRef<[u8]>) -> Problem {
    Problem { text: [path, b": ", why.as_ref()].concat(), code: "" }
}

pub(super) trait At<T> {
    fn at(self, path: &[u8]) -> Done<T>;
}
impl<T> At<T> for io::Result<T> {
    fn at(self, path: &[u8]) -> Done<T> {
        self.map_err(|e| Problem { code: code(&e), ..problem(path, reason(&e)) })
    }
}

/// 1, or 0 and the problem.
pub(super) fn tell(done: Done) -> i64 {
    match done {
        Ok(()) => 1,
        Err(p) => {
            unsafe { PROBLEM.get() }.set(p.text);
            unsafe { CODE.get() }.set(p.code);
            0
        }
    }
}

pub(super) fn set_text(text: impl AsRef<[u8]>) {
    unsafe { TEXT.get() }.set(text);
}

fn path(text: &[u8]) -> PathBuf {
    name(text).into()
}

// ---- files and folders ----
//
// What may take long goes through `FILES.run`, and the other tasks go on: it does not touch the state of this
// module, which has the result only when the task is back. The module copies it before anything else that waits.
// What the system answers at once (`stat`, `mkdir`, `remove`, a rename) is not worth another thread.

/// Of the last `fogu_io_kind`: the size and when it changed.
static FOUND: Global<(i64, i64)> = Global::new((0, 0));
#[no_mangle]
pub unsafe extern "C" fn fogu_io_size() -> i64 {
    FOUND.get().0
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_modified() -> i64 {
    FOUND.get().1
}

/// 0 nothing, 1 file, 2 folder, 3 something else
#[no_mangle]
pub unsafe extern "C" fn fogu_io_kind(p: Str) -> i64 {
    let p = bytes(p);
    match fs::metadata(path(p)).at(p) {
        Ok(m) => {
            let modified = m.modified().map_or(0, |t| match t.duration_since(UNIX_EPOCH) {
                Ok(d) => d.as_millis() as i64,
                Err(before) => -(before.duration().as_millis() as i64),
            });
            *FOUND.get() = (m.len() as i64, modified);
            if m.is_dir() { 2 } else if m.is_file() { 1 } else { 3 }
        }
        Err(e) => tell(Err(e)),
    }
}

fn read(p: &[u8], binary: bool) -> Done<Vec<u8>> {
    if path(p).is_dir() {
        return Err(Problem { code: "IS_A_FOLDER", ..problem(p, "is a folder") });
    }
    let mut out = Vec::new();
    File::open(path(p)).at(p)?.read_to_end(&mut out).at(p)?;
    if !binary && out.contains(&0) {
        return Err(problem(p, "is not text: it has a zero byte (readBytes takes any file)"));
    }
    // replacing what is not UTF-8 would change the file when it is written back
    if !binary && std::str::from_utf8(&out).is_err() {
        return Err(problem(p, "is not UTF-8 text (readBytes takes any file)"));
    }
    Ok(out)
}
/// To `fogu_io_text`.
fn keep(read: Done<Vec<u8>>) -> i64 {
    tell(read.map(|text| unsafe { TEXT.get() }.0 = text))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_read(p: Str) -> i64 {
    keep(FILES.run(Effect::Reads, &[bytes(p)], |a| read(a[0], false)))
}
/// A file with any bytes; `fogu_io_data` gives them.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_read_bytes(p: Str) -> i64 {
    keep(FILES.run(Effect::Reads, &[bytes(p)], |a| read(a[0], true)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_data() -> i64 {
    runtime::bytes::new(&std::mem::take(&mut TEXT.get().0))
}

/// The lines of what was read, without their endings.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_split_lines() {
    let line = |l: &[u8]| {
        let l = l.strip_suffix(b"\n").map_or(l, |l| l.strip_suffix(b"\r").unwrap_or(l));
        Buffer(l.to_vec())
    };
    *ITEMS.get() = TEXT.get().0.split_inclusive(|c| *c == b'\n').map(line).collect();
}

fn write(p: &[u8], data: &[u8], append: bool) -> Done {
    let mut options = OpenOptions::new();
    options.create(true).append(append).write(true).truncate(!append);
    options.open(path(p)).and_then(|mut f| f.write_all(data)).at(p)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_write(p: Str, data: i64, append: i64) -> i64 {
    let job = if append != 0 { |a: &[&[u8]]| write(a[0], a[1], true) } else { |a: &[&[u8]]| write(a[0], a[1], false) };
    tell(FILES.run(Effect::Changes, &[bytes(p), view(data)], job))
}

/// What was written to the file, or the names in the folder, are on the disk when it returns.
fn sync(p: &[u8]) -> Done {
    #[cfg(windows)]
    {
        if path(p).is_dir() {
            return Ok(()); // the system does it by itself for the names
        }
        OpenOptions::new().write(true).open(path(p)).and_then(|f| f.sync_all()).at(p)
    }
    #[cfg(any(unix, target_os = "wasi"))]
    {
        use std::os::fd::AsRawFd;
        let f = File::open(path(p)).at(p)?;
        // on macOS, fsync leaves the data in the memory of the disk; not every file system has the other
        #[cfg(target_vendor = "apple")]
        if unsafe { libc::fcntl(f.as_raw_fd(), libc::F_FULLFSYNC) } == 0 {
            return Ok(());
        }
        if unsafe { libc::fsync(f.as_raw_fd()) } == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        // some file systems do not do it for folders
        if e.raw_os_error() == Some(libc::EINVAL) && path(p).is_dir() { Ok(()) } else { Err(e).at(p) }
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_fsync(p: Str) -> i64 {
    tell(FILES.run(Effect::Changes, &[bytes(p)], |a| sync(a[0])))
}

/// The file has the old text or the new one, never a part: also if the power goes.
/// The file that a link leads to, which may not exist yet.
fn behind_links(p: &[u8]) -> Done<Vec<u8>> {
    let mut at = p.to_vec();
    // as many as the systems follow
    for _ in 0..40 {
        let Ok(to) = fs::read_link(path(&at)) else { return Ok(at) };
        at = path_text(path(&at).parent().map_or(to.clone(), |folder| folder.join(to)));
    }
    Err(io::Error::from_raw_os_error(libc::ELOOP)).at(p)
}

fn write_atomic(p: &[u8], data: &[u8], private: bool) -> Done {
    // the file that a link names changes, as with `writeText`; what is private goes in a new file in the place of the link,
    // because who made the link could read the other one
    let real = if private { p.to_vec() } else { behind_links(p)? };
    let p = &real[..];
    let start = p.iter().rposition(|c| is_slash(*c) || (cfg!(windows) && *c == b':')).map_or(0, |n| n + 1);
    let (folder, file) = p.split_at(start);
    if file.is_empty() {
        return Err(problem(if p.is_empty() { b"''" } else { p }, "is not the name of a file"));
    }
    if path(p).is_dir() {
        return Err(io::Error::from_raw_os_error(libc::EISDIR)).at(p);
    }
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|e| problem(p, e.to_string()))?;
    // in the same folder, or the rename would be a copy; no one can know the name and put a link there.
    // Without the name of the file, which may be as long as the system lets it
    let temporary = [folder, format!(".fogu-{:016x}", u64::from_ne_bytes(random)).as_bytes()].concat();
    // what a link points to does not say who can read what is private
    let old = fs::metadata(path(p)).ok().filter(|_| !private || !fs::symlink_metadata(path(p)).is_ok_and(|m| m.is_symlink()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private || old.is_some() {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    #[cfg(not(unix))]
    let _ = (private, &old);
    let mut new = options.open(path(&temporary)).at(&temporary)?;
    let replace = || {
        new.write_all(data).at(&temporary)?;
        drop(new);
        #[cfg(unix)]
        if let Some(old) = old {
            let _ = fs::set_permissions(path(&temporary), old.permissions());
        }
        sync(&temporary)?;
        fs::rename(path(&temporary), path(p)).at(p)
    };
    if let Err(e) = replace() {
        let _ = fs::remove_file(path(&temporary));
        return Err(e);
    }
    sync(if folder.is_empty() { b"." } else { folder })
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_write_atomic(p: Str, data: i64, private: i64) -> i64 {
    let job: fn(&[&[u8]]) -> Done = if private != 0 { |a| write_atomic(a[0], a[1], true) } else { |a| write_atomic(a[0], a[1], false) };
    tell(FILES.run(Effect::Changes, &[bytes(p), view(data)], job))
}

fn names(p: &[u8]) -> Done<Vec<Vec<u8>>> {
    let entries = fs::read_dir(path(p)).at(p)?;
    let mut names = entries.map(|e| Ok(path_text(e.at(p)?.file_name()))).collect::<Done<Vec<_>>>()?;
    names.sort();
    Ok(names)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_list(p: Str) -> i64 {
    let found = FILES.run(Effect::Reads, &[bytes(p)], |a| names(a[0]));
    ITEMS.get().clear();
    tell(found.map(|names| ITEMS.get().extend(names.into_iter().map(Buffer))))
}

/// Does the name match, with `*` and `?`? Only the last `*` is tried again, so the time does not grow with their number.
fn matches(pattern: &[u8], name: &[u8]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star = None;
    while n < name.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p + 1, n));
                p += 1;
                continue;
            }
            Some(b'?') => {
                n += name[n + 1..].iter().take_while(|c| **c & 0xC0 == 0x80).count() + 1;
                p += 1;
                continue;
            }
            Some(c) if *c == name[n] => {
                (p, n) = (p + 1, n + 1);
                continue;
            }
            _ => {}
        }
        // the `*` takes one more byte
        let Some((after, from)) = star else { return false };
        star = Some((after, from + 1));
        (p, n) = (after, from + 1);
    }
    pattern[p..].iter().all(|c| *c == b'*')
}

/// What a search found, and the first place where it could not look.
#[derive(Default)]
struct Search {
    found: Vec<Vec<u8>>,
    problem: Option<Problem>,
}

/// Nothing is there, or no name can be that: it is not a problem of a search.
fn is_absent(e: &io::Error) -> bool {
    #[cfg(any(unix, target_os = "wasi"))]
    let other = [libc::ELOOP, libc::ENAMETOOLONG];
    #[cfg(not(any(unix, target_os = "wasi")))]
    let other = [123, 206]; // ERROR_INVALID_NAME, ERROR_FILENAME_EXCED_RANGE
    matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) || e.raw_os_error().is_some_and(|c| other.contains(&c))
}

impl Search {
    /// The answer about `p`, or nothing if it is not there or cannot be known; then the problem is kept.
    fn look<T>(&mut self, p: &[u8], answer: io::Result<T>) -> Option<T> {
        match answer {
            Ok(v) => return Some(v),
            Err(e) if is_absent(&e) => {}
            Err(e) => {
                self.problem.get_or_insert_with(|| Err::<(), _>(e).at(p).unwrap_err());
            }
        }
        None
    }

    fn names(&mut self, p: &[u8]) -> Vec<Vec<u8>> {
        let Some(entries) = self.look(p, fs::read_dir(path(p))) else { return Vec::new() };
        let mut names: Vec<_> = entries.filter_map(|e| self.look(p, e)).map(|e| path_text(e.file_name())).collect();
        names.sort();
        names
    }

    /// Adds what matches the parts of the pattern, inside the folder `at` ("" or with its `/`).
    fn glob(&mut self, at: &[u8], parts: &[&[u8]]) {
        let Some((part, rest)) = parts.split_first() else { return };
        if !part.iter().any(|c| matches!(c, b'*' | b'?')) {
            return self.go_on(at, part, rest);
        }
        let names = self.names(if at.is_empty() { b"." } else { at });
        let visible = |name: &&Vec<u8>| name[0] != b'.' || part[0] == b'.';
        if *part != b"**" {
            names.iter().filter(visible).filter(|n| matches(part, n)).for_each(|n| self.go_on(at, n, rest));
            return;
        }
        // no folder, and then each one: links are not followed, or it might not end
        self.glob(at, if rest.is_empty() { &[b"*"] } else { rest });
        for name in names.iter().filter(visible) {
            let full = [at, name].concat();
            if self.look(&full, fs::symlink_metadata(path(&full))).is_some_and(|m| m.is_dir()) {
                self.glob(&[&full, &b"/"[..]].concat(), parts);
            }
        }
    }

    fn go_on(&mut self, at: &[u8], name: &[u8], rest: &[&[u8]]) {
        let full = [at, name].concat();
        if !rest.is_empty() {
            self.glob(&[&full, &b"/"[..]].concat(), rest);
        } else if self.look(&full, fs::symlink_metadata(path(&full))).is_some() {
            self.found.push(full);
        }
    }
}
fn find(pattern: &[u8]) -> Search {
    let (root, rest) = pattern.split_at(root_length(pattern));
    let parts: Vec<&[u8]> = rest.split(|c| is_slash(*c)).filter(|p| !p.is_empty() && *p != b".").collect();
    let mut search = Search::default();
    search.glob(root, &parts);
    search.found.sort();
    search.found.dedup();
    search
}
/// The paths that match, in the items. 0 if the search could not look in some place: the problem says which.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_glob(pattern: Str) -> i64 {
    let search = FILES.run(Effect::Reads, &[bytes(pattern)], |a| find(a[0]));
    *ITEMS.get() = search.found.into_iter().map(Buffer).collect();
    tell(search.problem.map_or(Ok(()), Err))
}

fn make_folders(p: &[u8]) -> Done {
    if p.is_empty() {
        return Err(problem(b"''", "is not a name"));
    }
    for end in (root_length(p) + 1).min(p.len())..=p.len() {
        if end < p.len() && !is_slash(p[end]) {
            continue;
        }
        let part = path(&p[..end]);
        let made = fs::create_dir(&part);
        if !part.is_dir() {
            made.at(&p[..end])?;
        }
    }
    Ok(())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_mkdir(p: Str) -> i64 {
    tell(make_folders(bytes(p)))
}

/// A link to a folder is not one: it is removed without entering it.
fn is_own_folder(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}
fn remove(p: &[u8]) -> Done {
    let target = path(p);
    if is_own_folder(&target) {
        return fs::remove_dir(target).at(p);
    }
    let removed = fs::remove_file(&target);
    #[cfg(windows)] // there a link to a folder is removed as a folder
    let removed = removed.or_else(|e| fs::remove_dir(&target).map_err(|_| e));
    removed.at(p)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_remove(p: Str) -> i64 {
    tell(remove(bytes(p)))
}

fn remove_all(p: &[u8]) -> Done {
    if is_own_folder(&path(p)) {
        for name in names(p)? {
            remove_all(&[p, b"/", &name].concat())?;
        }
    }
    remove(p)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_remove_all(p: Str) -> i64 {
    tell(FILES.run(Effect::Changes, &[bytes(p)], |a| remove_all(a[0])))
}

fn copy(from: &[u8], to: &[u8]) -> Done {
    let (source, target) = (path(from), path(to));
    if source.is_dir() {
        return Err(problem(from, "is a folder"));
    }
    let input = File::open(&source).at(from)?;
    if let (Ok(a), Ok(b)) = (fs::canonicalize(&source), fs::canonicalize(&target)) {
        if a == b || same_file(&a, &b) {
            return Err(problem(to, "is the same file"));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mode = input.metadata().at(from)?.permissions().mode() & 0o777;
        let mut output = OpenOptions::new().write(true).create(true).truncate(true).mode(mode).open(&target).at(to)?;
        io::copy(&mut &input, &mut output).at(to)?;
    }
    #[cfg(not(unix))]
    {
        drop(input);
        fs::copy(&source, &target).at(from)?;
    }
    Ok(())
}
/// Two names of one file.
fn same_file(_a: &Path, _b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
        id(_a).is_some() && id(_a) == id(_b)
    }
    #[cfg(target_os = "wasi")]
    {
        let id = |p: &Path| {
            let p = std::ffi::CString::new(path_text(p)).ok()?;
            let mut found: libc::stat = unsafe { std::mem::zeroed() };
            (unsafe { libc::stat(p.as_ptr(), &mut found) } == 0).then_some((found.st_dev, found.st_ino))
        };
        id(_a).is_some() && id(_a) == id(_b)
    }
    #[cfg(not(any(unix, target_os = "wasi")))]
    false
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_copy(from: Str, to: Str) -> i64 {
    tell(FILES.run(Effect::Changes, &[bytes(from), bytes(to)], |a| copy(a[0], a[1])))
}

#[no_mangle]
pub unsafe extern "C" fn fogu_io_move(from: Str, to: Str) -> i64 {
    let (from, to) = (bytes(from), bytes(to));
    tell(match fs::rename(path(from), path(to)) {
        // another disk: only for files
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices && path(from).is_file() => {
            FILES.run(Effect::Changes, &[from, to], |a| copy(a[0], a[1]).and_then(|_| remove(a[0])))
        }
        moved => moved.at(from),
    })
}

// ---- paths ----

fn is_slash(c: u8) -> bool {
    c == b'/' || (cfg!(windows) && c == b'\\')
}
/// "/", "C:/" or nothing
fn root_length(p: &[u8]) -> usize {
    let slash = |i: usize| p.get(i).is_some_and(|c| is_slash(*c));
    if cfg!(windows) && p.len() > 1 && p[0].is_ascii_alphabetic() && p[1] == b':' {
        return if slash(2) { 3 } else { 2 };
    }
    slash(0).into()
}

/// Resolves "." and ".." by name, and writes "/".
#[no_mangle]
pub unsafe extern "C" fn fogu_io_normalize(p: Str) {
    let p = bytes(p);
    let (root, rest) = p.split_at(root_length(p));
    let absolute = root.last().is_some_and(|c| is_slash(*c));
    let mut parts: Vec<&[u8]> = Vec::new();
    for part in rest.split(|c| is_slash(*c)) {
        match part {
            b"" | b"." => {}
            b".." if parts.last().is_some_and(|last| *last != b"..") => drop(parts.pop()),
            b".." if absolute => {}
            _ => parts.push(part),
        }
    }
    let mut out: Vec<u8> = root.iter().map(|c| if is_slash(*c) { b'/' } else { *c }).collect();
    out.extend(parts.join(&b'/'));
    set_text(if out.is_empty() { b"." } else { &out[..] });
}

#[no_mangle]
pub unsafe extern "C" fn fogu_io_is_absolute(p: Str) -> i64 {
    let p = bytes(p);
    p[..root_length(p)].last().is_some_and(|c| is_slash(*c)).into()
}

/// What comes before the last part, with its slashes, and the last part without those after it.
fn split(p: &[u8]) -> (&[u8], &[u8]) {
    let root = root_length(p);
    let end = p[root..].iter().rposition(|c| !is_slash(*c)).map_or(root, |n| root + n + 1);
    let start = p[root..end].iter().rposition(|c| is_slash(*c)).map_or(root, |n| root + n + 1);
    (&p[..start], &p[start..end])
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_dirname(p: Str) {
    let before = split(bytes(p)).0;
    let root = root_length(before);
    let end = before[root..].iter().rposition(|c| !is_slash(*c)).map_or(root, |n| root + n + 1);
    set_text(if end == 0 { b"." } else { &before[..end] });
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_basename(p: Str) {
    set_text(split(bytes(p)).1);
}
/// The name, and the extension with its dot; a name like ".profile" has none.
fn extension(p: &[u8]) -> (&[u8], &[u8]) {
    let last = split(p).1;
    let dot = last.iter().rposition(|c| *c == b'.').filter(|dot| *dot > 0 && last != b"..");
    last.split_at(dot.unwrap_or(last.len()))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_extname(p: Str) {
    set_text(extension(bytes(p)).1);
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_stem(p: Str) {
    set_text(extension(bytes(p)).0);
}

#[no_mangle]
pub unsafe extern "C" fn fogu_io_cwd() {
    set_text(std::env::current_dir().map_or(b".".to_vec(), path_text));
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_chdir(p: Str) -> i64 {
    tell(std::env::set_current_dir(path(bytes(p))).at(bytes(p)))
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_temp_dir() {
    let folder = match std::env::var_os("TMPDIR") {
        _ if cfg!(windows) => std::env::temp_dir().into(),
        Some(folder) if !folder.is_empty() => folder,
        _ => OsString::from("/tmp"),
    };
    let text = path_text(folder);
    let root = root_length(&text);
    let end = text[root..].iter().rposition(|c| *c != b'/').map_or(root, |n| root + n + 1);
    set_text(&text[..end]);
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_real(p: Str) -> i64 {
    tell(fs::canonicalize(path(bytes(p))).at(bytes(p)).map(|real| {
        let text = path_text(real);
        // what Windows puts before the drive, and few programs accept
        let plain = text.strip_prefix(b"//?/").filter(|t| cfg!(windows) && t.get(1) == Some(&b':'));
        set_text(plain.unwrap_or(&text));
    }))
}

/// The place of a path, with what exists of it resolved.
fn resolved(p: &Path) -> Option<PathBuf> {
    let full = std::path::absolute(p).ok()?;
    let mut out = PathBuf::new();
    for part in full.components() {
        match part {
            std::path::Component::ParentDir => drop(out.pop()),
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
        if let Ok(real) = fs::canonicalize(&out) {
            out = real;
        } else if fs::symlink_metadata(&out).is_ok() {
            return None; // a link to nothing, or a cycle
        }
    }
    Some(out)
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_is_inside(base: Str, p: Str) -> i64 {
    match (resolved(&path(bytes(base))), resolved(&path(bytes(p)))) {
        (Some(base), Some(p)) => p.starts_with(base).into(),
        _ => 0,
    }
}

/// Would Windows open a device, or another file, for this name? A part that is a device (`CON`, `NUL`,
/// `COM1`, also with an extension or in any case), that has a ':' (a drive or a stream of a file), or that
/// ends in a dot or a space, which Windows drops.
fn unsafe_on_windows(name: &[u8]) -> bool {
    name.split(|c| *c == b'/' || *c == b'\\').any(|part| {
        if matches!(part, b"" | b"." | b"..") {
            return false;
        }
        if part.contains(&b':') || part.ends_with(b".") || part.ends_with(b" ") {
            return true;
        }
        let stem = part.split(|c| *c == b'.').next().unwrap_or_default();
        let stem = &stem[..stem.iter().rposition(|c| *c != b' ').map_or(0, |n| n + 1)];
        let stem = stem.to_ascii_uppercase();
        match &stem[..] {
            b"CON" | b"PRN" | b"AUX" | b"NUL" | b"CONIN$" | b"CONOUT$" => true,
            // COM0 to COM9 and LPT0 to LPT9, also with ¹, ² or ³
            [b'C', b'O', b'M', rest @ ..] | [b'L', b'P', b'T', rest @ ..] => {
                matches!(rest, [b'0'..=b'9'] | [0xC2, 0xB9 | 0xB2 | 0xB3])
            }
            _ => false,
        }
    })
}
/// 1 if `safeJoin` must refuse the name on this system: only Windows has such names.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_windows_name(name: Str) -> i64 {
    (cfg!(windows) && unsafe_on_windows(bytes(name))).into()
}

// ---- the program and the environment ----

/// 1 if it exists, and its value is the text.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_env(key: Str) -> i64 {
    let key = bytes(key);
    // the system has no names with these
    let value = if key.is_empty() || key.contains(&b'=') { None } else { std::env::var_os(name(key)) };
    let found = value.is_some();
    #[cfg(any(unix, target_os = "wasi"))]
    set_text(value.map(path_text).unwrap_or_default());
    #[cfg(not(any(unix, target_os = "wasi")))]
    set_text(value.unwrap_or_default().to_string_lossy().as_bytes());
    found.into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_set_env(key: Str, value: Str) {
    let key = bytes(key);
    if !key.is_empty() && !key.contains(&b'=') {
        std::env::set_var(name(key), name(bytes(value)));
    }
}

/// `fogu jit` gives the arguments after `--`: the others are its own.
static GIVEN_ARGS: Global<Option<Vec<OsString>>> = Global::new(None);
pub fn set_program_args(args: Option<Vec<OsString>>) {
    unsafe { *GIVEN_ARGS.get() = args }
}

/// Rust does not know them in a static program for Linux, whose `main` is not its own.
#[cfg(target_os = "linux")]
fn system_args() -> Vec<OsString> {
    let all = fs::read("/proc/self/cmdline").unwrap_or_default();
    let all = all.strip_suffix(b"\0").unwrap_or(&all);
    all.split(|c| *c == 0).skip(1).map(name).collect()
}
#[cfg(not(target_os = "linux"))]
fn system_args() -> Vec<OsString> {
    std::env::args_os().skip(1).collect()
}

#[no_mangle]
pub unsafe extern "C" fn fogu_io_args() {
    let args = GIVEN_ARGS.get().clone().unwrap_or_else(system_args);
    #[cfg(any(unix, target_os = "wasi"))]
    let text = |a: OsString| path_text(a);
    #[cfg(not(any(unix, target_os = "wasi")))]
    let text = |a: OsString| a.to_string_lossy().into_owned().into_bytes();
    *ITEMS.get() = args.into_iter().map(|a| Buffer(text(a))).collect();
}

#[cfg(not(target_os = "wasi"))]
#[no_mangle]
pub extern "C" fn fogu_io_pid() -> i64 {
    std::process::id().into()
}
/// WASI gives no number to a program: this one is different each time that it runs, which is what names of files need.
#[cfg(target_os = "wasi")]
#[no_mangle]
pub extern "C" fn fogu_io_pid() -> i64 {
    static OWN: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OWN.get_or_init(|| getrandom::u32().map_or(1, |n| i64::from(n >> 1).max(1)))
}
#[no_mangle]
pub extern "C" fn fogu_io_cores() -> i64 {
    std::thread::available_parallelism().map_or(1, |n| n.get() as i64)
}
#[no_mangle]
pub extern "C" fn fogu_io_os() -> Str {
    if cfg!(windows) { c"windows" } else if cfg!(target_os = "macos") { c"macos" } else if cfg!(target_family = "wasm") { c"wasi" } else { c"linux" }.as_ptr()
}
#[no_mangle]
pub extern "C" fn fogu_io_arch() -> Str {
    if cfg!(target_arch = "aarch64") {
        c"aarch64"
    } else if cfg!(target_arch = "arm") {
        c"arm"
    } else if cfg!(target_arch = "wasm32") {
        c"wasm32"
    } else {
        c"x86_64"
    }
    .as_ptr()
}

static INPUT: Global<(Vec<u8>, bool)> = Global::new((Vec::new(), false));

/// Would a read of the input not wait?
fn input_ready() -> bool {
    #[cfg(unix)]
    unsafe {
        let mut wanted = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        // an error or the end is also an answer
        libc::poll(&mut wanted, 1, 0) != 0
    }
    #[cfg(not(unix))]
    true
}

/// Takes from the input a part (0), a line (1), everything (2) or everything with any bytes (3) to `fogu_io_text`.
/// 0: not here yet, 1: done, 2: the input ended.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_stdin_take(what: i64) -> i64 {
    let (held, ended) = INPUT.get();
    // what was read before, for a part or a line, may be enough
    let mut seen = 0;
    loop {
        let found = match what {
            1 => held[seen..].iter().position(|c| *c == b'\n').map(|i| seen + i + 1),
            // a character may have arrived only in part
            0 => Some(match std::str::from_utf8(held) {
                Err(e) if e.error_len().is_none() => e.valid_up_to(),
                _ => held.len(),
            })
            .filter(|n| *n > 0),
            _ => None,
        };
        // the text of the program could not have it, and without it would be another text
        if what != 3 && held[seen..].contains(&0) {
            die("the input is not text: it has a zero byte (stdin.readBytes takes any input)");
        }
        seen = held.len();
        if let Some(n) = found.or((*ended && !held.is_empty()).then_some(held.len())) {
            let mut taken: Vec<u8> = held.drain(..n).collect();
            if what == 1 {
                if taken.last() == Some(&b'\n') {
                    taken.pop();
                }
                if taken.last() == Some(&b'\r') {
                    taken.pop();
                }
            }
            set_text(taken);
            return 1;
        }
        if *ended {
            set_text(b"");
            return 2;
        }
        fogu_flush();
        if !input_ready() {
            return 0;
        }
        let mut part = [0; 16 * 1024];
        match io::stdin().lock().read(&mut part) {
            Ok(n) if n > 0 => held.extend_from_slice(&part[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            _ => *ended = true,
        }
    }
}
/// 0 the input, 1 the output, 2 the errors.
#[no_mangle]
pub extern "C" fn fogu_io_is_terminal(stream: i64) -> i64 {
    use std::io::IsTerminal;
    match stream {
        0 => io::stdin().is_terminal(),
        1 => io::stdout().is_terminal(),
        _ => io::stderr().is_terminal(),
    }
    .into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_print(text: Str, to_error: i64) {
    let stream = if to_error != 0 { Stream::Error } else { Stream::Out };
    fogu_flush();
    stream.write(bytes(text));
    stream.flush();
}
#[no_mangle]
pub extern "C" fn fogu_io_exit(code: i64) {
    worker::finish();
    // the system only keeps 8 bits, and what is not 0 never says that all went well
    let code = if code != 0 && code & 255 == 0 { 255 } else { code };
    if code == 0 {
        finish_output();
    }
    fogu_flush();
    runtime::handle::report_pending();
    crate::base::test::exiting(code);
    unsafe { libc::exit((code & 255) as c_int) }
}

/// A name with the value after it, for each variable.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_environment() {
    let items = ITEMS.get();
    items.clear();
    for (key, value) in std::env::vars_os() {
        for part in [key, value] {
            let mut item = Buffer::new();
            item.set(part.to_string_lossy().as_bytes());
            items.push(item);
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_io_unset_env(key: Str) {
    let key = bytes(key);
    if !key.is_empty() && !key.contains(&b'=') {
        std::env::remove_var(name(key));
    }
}
/// The file of this program.
#[no_mangle]
pub unsafe extern "C" fn fogu_io_exec_path() {
    set_text(std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default().as_bytes());
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn windows_names() {
        for name in ["con", "CON", "con.txt", "Aux.tar.gz", "nul", "prn", "com1", "COM9.log", "lpt0", "Lpt9", "com\u{b9}", "lpt\u{b3}.x",
            "conin$", "CONOUT$", "con .txt", "x/prn/y", "x\\nul", "a.", "a ", "a. ", "x/y.", "b./c", "a:b", "C:x", "C:/x"] {
            assert!(super::unsafe_on_windows(name.as_bytes()), "{name}");
        }
        for name in ["console.txt", "com10", "comx", "lpt", "a.b", ".profile", "x/./y", "../x", "nul-x", "x.con", "con_x", "\u{e9}", ""] {
            assert!(!super::unsafe_on_windows(name.as_bytes()), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn who_can_read_what_is_replaced() {
        let folder = std::env::temp_dir().join(format!("fogu-atomic-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let file = folder.join("a");
        let name = path_text(file.clone());
        let mode = || fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert!(write_atomic(&name, b"one", true).is_ok());
        assert_eq!(mode(), 0o600);
        for old in [0o640, 0o600, 0o644] {
            fs::set_permissions(&file, fs::Permissions::from_mode(old)).unwrap();
            for private in [true, false] {
                assert!(write_atomic(&name, b"two", private).is_ok());
                assert_eq!(mode(), old);
            }
        }
        assert_eq!(fs::read(&file).unwrap(), b"two");
        // a link to a file that everyone reads
        let link = folder.join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(write_atomic(&path_text(link.clone()), b"secret", true).is_ok());
        assert_eq!(fs::symlink_metadata(&link).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!((fs::read(&link).unwrap(), fs::read(&file).unwrap()), (b"secret".to_vec(), b"two".to_vec()));
        fs::remove_file(&link).unwrap();
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1, "the temporary file stays");
        fs::remove_dir_all(&folder).unwrap();
    }
}
