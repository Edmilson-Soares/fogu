//! Files inside the program, for `fogu:embedded`. What the source names, `embedded.text("a.txt")`, is read while the
//! program is compiled; `"embed"` in `fogu.json` and `--embed` choose files for `embedded.project()`.
//!
//! The archive, which `crates/fogu-std/src/base/embedded.rs` reads, has numbers of 8 bytes (little endian): how many
//! files; for each one, where its name is, its length, where its content is, its length; and then the names and the
//! contents. The files are in the order of their names, which start with the number of who asked and `/`.

use super::project;
use crate::frontend::modules::Files;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

/// All the files of a program: more is for a file beside it.
const MOST: u64 = 256 << 20;
/// What a folder or a pattern leaves out; a file with its own name always goes in.
const LEFT_OUT: [&str; 3] = ["node_modules", super::packages::MODULES, "target"];

/// The patterns of `--embed`.
pub static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Where the files of a module are.
pub struct Place<'a> {
    /// The folder of the source.
    pub folder: &'a Path,
    /// What it may not leave: its project or its package.
    pub root: &'a Path,
    /// A package that was verified: its files are those of its checksum.
    pub files: Option<&'a dyn Files>,
}

#[derive(Default)]
pub struct Archive {
    files: BTreeMap<String, Arc<Vec<u8>>>,
    /// The same file, asked twice, is there once.
    read: BTreeMap<PathBuf, Arc<Vec<u8>>>,
    asked: BTreeMap<String, usize>,
    size: u64,
    project: Option<usize>,
}

/// The parts of `path` inside `root`, without `.` and `..`.
fn inside(place: &Place, path: &str) -> Result<PathBuf, String> {
    if path.contains(['\\', '\0']) {
        return Err(format!("'{path}': the parts of the path are separated by '/'"));
    }
    if path.is_empty() || Path::new(path).is_absolute() || path.starts_with('/') {
        return Err(format!("'{path}': the path starts at the folder of this file"));
    }
    let mut parts: Vec<&std::ffi::OsStr> = Vec::new();
    let folder = place.folder.strip_prefix(place.root).unwrap_or(Path::new(""));
    for part in folder.components().chain(Path::new(path).components()) {
        match part {
            Component::Normal(part) => parts.push(part),
            Component::CurDir => {}
            Component::ParentDir if parts.pop().is_some() => {}
            _ => return Err(format!("'{path}' is outside the project ({})", place.root.display())),
        }
    }
    Ok(parts.iter().collect())
}

/// With `/`, on every system.
fn name_of(path: &Path) -> Result<String, String> {
    let parts: Option<Vec<&str>> = path.components().map(|c| c.as_os_str().to_str()).collect();
    parts.map(|p| p.join("/")).ok_or_else(|| format!("{}: the name is not text", path.display()))
}

fn left_out(name: &str) -> bool {
    name.starts_with('.') || LEFT_OUT.contains(&name)
}

impl Archive {
    pub fn is_empty(&self) -> bool {
        self.asked.is_empty()
    }

    fn content(&mut self, place: &Place, path: &Path, shown: &str) -> Result<Arc<Vec<u8>>, String> {
        let key = place.root.join(path);
        if let Some(content) = self.read.get(&key) {
            return Ok(content.clone());
        }
        let content = match place.files {
            Some(files) => files.bytes(&name_of(path)?)?,
            None => {
                // a link may point to a file that was not meant to travel in the program
                let real = super::canonicalize(&key).map_err(|e| format!("cannot read '{shown}': {e}"))?;
                if !real.starts_with(place.root) {
                    return Err(format!("'{shown}' is a link to a file outside the project ({})", real.display()));
                }
                let size = std::fs::metadata(&real).map_err(|e| format!("cannot read '{shown}': {e}"))?.len();
                self.fits(size, shown)?;
                Arc::new(std::fs::read(&real).map_err(|e| format!("cannot read '{shown}': {e}"))?)
            }
        };
        self.fits(content.len() as u64, shown)?;
        self.size += content.len() as u64;
        self.read.insert(key, content.clone());
        Ok(content)
    }

    fn fits(&self, size: u64, shown: &str) -> Result<(), String> {
        if self.size + size > MOST {
            return Err(format!("'{shown}' does not fit: the files inside a program have at most {} MiB", MOST >> 20));
        }
        Ok(())
    }

    /// Who asked for `what`: the same question has the same number.
    fn number(&mut self, what: String) -> (usize, bool) {
        let next = self.asked.len();
        let n = *self.asked.entry(what).or_insert(next);
        (n, n == next)
    }

    /// One file. Its name in the archive is only the number.
    pub fn file(&mut self, place: &Place, path: &str, text: bool) -> Result<usize, String> {
        let at = inside(place, path)?;
        let there = match place.files {
            Some(files) => files.has(&name_of(&at)?),
            None => place.root.join(&at).is_file(),
        };
        if !there {
            let folder = place.files.is_none() && place.root.join(&at).is_dir();
            return Err(if folder { format!("'{path}' is a folder: use 'folder'") } else { format!("there is no file '{path}'") });
        }
        let content = self.content(place, &at, path)?;
        if text && (content.contains(&0) || std::str::from_utf8(&content).is_err()) {
            return Err(format!("'{path}' is not text (UTF-8): use 'bytes'"));
        }
        let (n, new) = self.number(format!("file {}", place.root.join(&at).display()));
        if new {
            self.files.insert(format!("{n}/"), content);
        }
        Ok(n)
    }

    /// The files of a folder, by their names from it.
    pub fn folder(&mut self, place: &Place, path: &str) -> Result<usize, String> {
        let at = inside(place, path)?;
        let mut found = Vec::new();
        list(place, &at, &mut found)?;
        if found.is_empty() {
            let file = place.files.map_or_else(|| place.root.join(&at).is_file(), |f| name_of(&at).is_ok_and(|n| f.has(&n)));
            return Err(if file { format!("'{path}' is a file: use 'text' or 'bytes'") } else { format!("there is no folder '{path}', or it has no files") });
        }
        let (n, new) = self.number(format!("folder {}", place.root.join(&at).display()));
        if new {
            for file in found {
                let name = name_of(file.strip_prefix(&at).unwrap_or(&file))?;
                let content = self.content(place, &file, &name_of(&file)?)?;
                self.files.insert(format!("{n}/{name}"), content);
            }
        }
        Ok(n)
    }

    /// A file or a folder, to be written to the disk by its name: the second value is that of a file.
    pub fn asset(&mut self, place: &Place, path: &str) -> Result<(usize, String), String> {
        let at = inside(place, path)?;
        let file = match place.files {
            Some(files) => files.has(&name_of(&at)?),
            None => place.root.join(&at).is_file(),
        };
        if !file {
            return Ok((self.folder(place, path)?, String::new()));
        }
        let name = name_of(Path::new(at.file_name().unwrap_or_default()))?;
        let content = self.content(place, &at, path)?;
        let (n, new) = self.number(format!("asset {}", place.root.join(&at).display()));
        if new {
            self.files.insert(format!("{n}/{name}"), content);
        }
        Ok((n, name))
    }

    /// The files that `fogu.json` and `--embed` choose, by their names from the project.
    pub fn project(&mut self, folder: &Path) -> Result<usize, String> {
        if let Some(n) = self.project {
            return Ok(n);
        }
        let found = project::find(folder)?;
        let root = super::canonicalize(found.as_ref().map_or(folder, |p| &p.root)).map_err(|e| format!("{}: {e}", folder.display()))?;
        let mut patterns = found.map_or(Vec::new(), |p| p.embed);
        patterns.extend(ASKED.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned());
        if patterns.is_empty() {
            return Err(format!("no files were chosen: add \"embed\": [\"public\"] to {}, or --embed public", project::MANIFEST));
        }
        let place = Place { folder: &root, root: &root, files: None };
        let (n, _) = self.number("project".into());
        for pattern in &patterns {
            let mut chosen = Vec::new();
            if pattern.contains(['*', '?']) {
                let parts: Vec<&str> = pattern.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
                if pattern.starts_with('/') || parts.contains(&"..") {
                    return Err(format!("embed: '{pattern}' is outside the project"));
                }
                let mut all = Vec::new();
                list(&place, Path::new(""), &mut all)?;
                for file in all {
                    let name = name_of(&file)?;
                    if matches(&parts, &name.split('/').collect::<Vec<_>>()) {
                        chosen.push(file);
                    }
                }
            } else {
                let at = inside(&place, pattern).map_err(|e| format!("embed: {e}"))?;
                if root.join(&at).is_file() { chosen.push(at) } else { list(&place, &at, &mut chosen)? }
            }
            if chosen.is_empty() {
                return Err(format!("embed: '{pattern}' has no files"));
            }
            for file in chosen {
                let name = name_of(&file)?;
                let content = self.content(&place, &file, &name)?;
                self.files.insert(format!("{n}/{name}"), content);
            }
        }
        self.project = Some(n);
        Ok(n)
    }

    /// The bytes that go into the program.
    pub fn pack(&self) -> Vec<u8> {
        let mut out = (self.files.len() as u64).to_le_bytes().to_vec();
        let names: usize = self.files.keys().map(String::len).sum();
        let mut name_at = 8 + 32 * self.files.len();
        let mut at = name_at + names;
        let mut places: BTreeMap<*const Vec<u8>, usize> = BTreeMap::new();
        let mut contents: Vec<&[u8]> = Vec::new();
        for (name, content) in &self.files {
            let place = *places.entry(Arc::as_ptr(content)).or_insert_with(|| {
                contents.push(content);
                at += content.len();
                at - content.len()
            });
            for n in [name_at, name.len(), place, content.len()] {
                out.extend((n as u64).to_le_bytes());
            }
            name_at += name.len();
        }
        self.files.keys().for_each(|name| out.extend(name.as_bytes()));
        contents.into_iter().for_each(|c| out.extend(c));
        out
    }
}

/// Every file under `at`, from the root, without what `left_out` says. Links to folders are not followed.
fn list(place: &Place, at: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if let Some(files) = place.files {
        let folder = name_of(at)?;
        let folder = if folder.is_empty() { folder } else { folder + "/" };
        let inside = files.names().into_iter().filter(|n| n.strip_prefix(folder.as_str()).is_some_and(|rest| !rest.split('/').any(left_out)));
        out.extend(inside.map(PathBuf::from));
        return Ok(());
    }
    let folder = place.root.join(at);
    if !folder.is_dir() {
        return Ok(());
    }
    if !super::canonicalize(&folder).is_ok_and(|real| real.starts_with(place.root)) {
        return Err(format!("'{}' is a link to a folder outside the project", at.display()));
    }
    let failed = |e: std::io::Error| format!("cannot read the folder '{}': {e}", at.display());
    let mut entries = std::fs::read_dir(&folder).map_err(failed)?.collect::<Result<Vec<_>, _>>().map_err(failed)?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        if left_out(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let path = at.join(entry.file_name());
        let kind = entry.file_type().map_err(failed)?;
        if kind.is_dir() {
            list(place, &path, out)?;
        } else if kind.is_file() || (kind.is_symlink() && place.root.join(&path).is_file()) {
            out.push(path);
        }
    }
    Ok(())
}

/// `public/**`, `templates/*.html`: `**` is any number of folders, and at the end every file below.
fn matches(pattern: &[&str], name: &[&str]) -> bool {
    match (pattern.split_first(), name.split_first()) {
        (None, None) => true,
        (Some((&"**", [])), rest) => rest.is_some(),
        (Some((&"**", rest)), _) => (0..=name.len()).any(|n| matches(rest, &name[n..])),
        (Some((part, pattern)), Some((first, name))) => like(part.as_bytes(), first.as_bytes()) && matches(pattern, name),
        _ => false,
    }
}

fn like(pattern: &[u8], text: &[u8]) -> bool {
    match (pattern.split_first(), text.split_first()) {
        (None, None) => true,
        (Some((b'*', rest)), _) => (0..=text.len()).any(|n| like(rest, &text[n..])),
        (Some((b'?', p)), Some((_, t))) => like(p, t),
        (Some((a, p)), Some((b, t))) => a == b && like(p, t),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn patterns() {
        let is = |pattern: &str, name: &str| matches(&pattern.split('/').collect::<Vec<_>>(), &name.split('/').collect::<Vec<_>>());
        assert!(is("public/**", "public/a.txt") && is("public/**", "public/css/a.css") && !is("public/**", "public"));
        assert!(is("**/*.html", "a.html") && is("**/*.html", "x/y/a.html") && !is("*.html", "x/a.html"));
        assert!(is("a?.t*t", "ab.txt") && !is("a?.txt", "a.txt"));
    }
}
