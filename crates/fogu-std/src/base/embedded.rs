//! `fogu:embedded`: the files that the compiler put inside the program. The archive is what
//! `src/driver/embedded.rs` writes; it is only read, by any core.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};
use std::path::PathBuf;
use std::sync::Mutex;

per_thread! { static NAME: Buffer = Buffer::new(); }

#[derive(Clone, Copy)]
struct Archive(*const u8);

impl Archive {
    unsafe fn number(self, at: usize) -> usize {
        u64::from_le_bytes(self.0.add(at).cast::<[u8; 8]>().read()) as usize
    }
    unsafe fn count(self) -> usize {
        self.number(0)
    }
    /// The name of a file (`part` 0) or its content (1).
    unsafe fn part<'a>(self, i: usize, part: usize) -> &'a [u8] {
        let at = 8 + 32 * i + 16 * part;
        std::slice::from_raw_parts(self.0.add(self.number(at)), self.number(at + 8))
    }
    /// The first file whose name is not before `name`.
    unsafe fn place(self, name: &[u8]) -> usize {
        let (mut low, mut high) = (0, self.count());
        while low < high {
            let middle = low + (high - low) / 2;
            if self.part(middle, 0) < name { low = middle + 1 } else { high = middle }
        }
        low
    }
}

/// The number of the file with this name, or -1.
#[no_mangle]
pub unsafe extern "C" fn fogu_embedded_find(archive: *const u8, name: Str) -> i64 {
    let (archive, name) = (Archive(archive), bytes(name));
    let at = archive.place(name);
    if at < archive.count() && archive.part(at, 0) == name { at as i64 } else { -1 }
}

/// The number of the first file whose name is not before this one; it may be after the last.
#[no_mangle]
pub unsafe extern "C" fn fogu_embedded_from(archive: *const u8, name: Str) -> i64 {
    Archive(archive).place(bytes(name)) as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_embedded_count(archive: *const u8) -> i64 {
    Archive(archive).count() as i64
}

#[no_mangle]
pub unsafe extern "C" fn fogu_embedded_name(archive: *const u8, i: i64) -> Str {
    let name = NAME.get();
    name.set(Archive(archive).part(i as usize, 0));
    name.pointer()
}

#[no_mangle]
pub unsafe extern "C" fn fogu_embedded_size(archive: *const u8, i: i64) -> i64 {
    Archive(archive).part(i as usize, 1).len() as i64
}

/// A new value with the content.
#[no_mangle]
pub unsafe extern "C" fn fogu_embedded_data(archive: *const u8, i: i64) -> i64 {
    crate::runtime::bytes::new(Archive(archive).part(i as usize, 1))
}

/// Has the content no zero, and is it UTF-8?
#[no_mangle]
pub unsafe extern "C" fn fogu_embedded_is_text(archive: *const u8, i: i64) -> i64 {
    let content = Archive(archive).part(i as usize, 1);
    (!content.contains(&0) && std::str::from_utf8(content).is_ok()) as i64
}

per_thread! { static OUT: Buffer = Buffer::new(); }
per_thread! { static PROBLEM: Buffer = Buffer::new(); }

/// The folder of this run for `asset`, which only this user can open and which goes away with the program.
static FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);

extern "C" fn remove_folder() {
    // only the folder that `folder` made, by its name
    if let Some(made) = FOLDER.try_lock().ok().and_then(|mut f| f.take()) {
        let _ = std::fs::remove_dir_all(made);
    }
}

fn folder(kept: &mut Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(made) = kept {
        return Ok(made.clone());
    }
    let mut random = [0u8; 12];
    getrandom::fill(&mut random).map_err(|e| e.to_string())?;
    let name: String = random.iter().map(|b| format!("{b:02x}")).collect();
    // Rust knows no such folder in WebAssembly
    let made = if cfg!(target_family = "wasm") { PathBuf::from("/tmp") } else { std::env::temp_dir() };
    let made = made.join(format!("fogu-embedded-{name}"));
    #[allow(unused_mut)]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    // it fails if the name is already there, also as a link
    builder.create(&made).map_err(|e| format!("{}: {e}", made.display()))?;
    *kept = Some(made.clone());
    unsafe { libc::atexit(remove_folder) };
    Ok(made)
}

unsafe fn extract(archive: Archive, mount: &str, path: &str) -> Result<PathBuf, String> {
    let path = path.trim_end_matches('/');
    let wanted = format!("{mount}{path}");
    let below = if path.is_empty() || wanted.ends_with('/') { wanted.clone() } else { format!("{wanted}/") };
    let mut found = Vec::new();
    for i in archive.place(wanted.as_bytes())..archive.count() {
        let name = archive.part(i, 0);
        if name == wanted.as_bytes() || name.starts_with(below.as_bytes()) {
            found.push(i);
        } else if !name.starts_with(wanted.as_bytes()) {
            break;
        }
    }
    if found.is_empty() {
        return Err(format!("embedded: there is no '{path}'"));
    }
    // one at a time: another core may want the same file
    let mut kept = FOLDER.lock().unwrap_or_else(|e| e.into_inner());
    let root = folder(&mut kept)?;
    for i in found {
        // the compiler wrote these names: they have no `..`
        let out = root.join(String::from_utf8_lossy(archive.part(i, 0)).as_ref());
        if out.exists() {
            continue;
        }
        let failed = |e: std::io::Error| format!("{}: {e}", out.display());
        std::fs::create_dir_all(out.parent().unwrap_or(&root)).map_err(failed)?;
        std::fs::write(&out, archive.part(i, 1)).map_err(failed)?;
    }
    Ok(root.join(wanted.trim_end_matches('/')))
}

/// Writes a file or a folder of `mount` to the disk: its path is `fogu_embedded_out`. 0 if it could not.
#[no_mangle]
pub unsafe extern "C" fn fogu_embedded_extract(archive: *const u8, mount: Str, path: Str) -> i64 {
    let (mount, path) = (String::from_utf8_lossy(bytes(mount)), String::from_utf8_lossy(bytes(path)));
    match extract(Archive(archive), &mount, &path) {
        Ok(made) => {
            // paths are written with '/' in Fogu, also on Windows
            let made = made.to_string_lossy().into_owned();
            OUT.get().set(if cfg!(windows) { made.replace('\\', "/") } else { made });
            1
        }
        Err(e) => {
            PROBLEM.get().set(e);
            0
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_embedded_out() -> Str {
    OUT.get().pointer()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_embedded_problem() -> Str {
    PROBLEM.get().pointer()
}
