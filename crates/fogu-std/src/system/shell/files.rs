//! What the commands do with files, and the names that `*` and `?` stand for.

use super::commands::{fail, ok};
use super::{home, resolve, Ctx, Out};
use crate::system::reason;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The options of a command, as `-la`, `-n 5` or `-n5`, and the rest.
pub struct Flags {
    pub set: Vec<char>,
    pub values: HashMap<char, String>,
    pub rest: Vec<String>,
}

/// An option that is not known is an error: without what it asks for, the result would be another one.
pub fn flags(command: &str, args: &[String], with_value: &str, alone: &str) -> Result<Flags, String> {
    let mut f = Flags { set: Vec::new(), values: HashMap::new(), rest: Vec::new() };
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let Some(letters) = a.strip_prefix('-').filter(|l| !l.is_empty()) else {
            f.rest.push(a.clone());
            continue;
        };
        if letters == "-" {
            f.rest.extend(args.cloned());
            break;
        }
        // head -5
        if with_value.contains('n') && letters.bytes().all(|c| c.is_ascii_digit()) {
            f.values.insert('n', letters.to_string());
            continue;
        }
        for (at, c) in letters.char_indices() {
            if with_value.contains(c) {
                let value = &letters[at + c.len_utf8()..];
                let value = if value.is_empty() { args.next().cloned() } else { Some(value.to_string()) };
                f.values.insert(c, value.ok_or_else(|| format!("{command}: '-{c}' needs a value"))?);
                break;
            }
            if !alone.contains(c) {
                return Err(format!("{command}: the option '{a}' is not known"));
            }
            f.set.push(c);
        }
    }
    Ok(f)
}

/// What `rm` never removes, because a variable that is empty is enough to write it by mistake. The paths have no links.
fn precious(p: &Path, home: Option<&Path>, cwd: &Path) -> Option<&'static str> {
    if p.parent().is_none() {
        return Some("the root of the disk");
    }
    if home.is_some_and(|h| h.starts_with(p)) {
        return Some("the folder of the user, or has it inside");
    }
    cwd.starts_with(p).then_some("the current folder, or has it inside")
}

pub fn remove(f: &Flags, ctx: &Ctx) -> Result<Out, String> {
    let (recursive, force) = (f.set.contains(&'r') || f.set.contains(&'R'), f.set.contains(&'f'));
    let real = |p: &Path| p.canonicalize().ok();
    let (home, cwd) = (home().and_then(|h| real(Path::new(&h))), real(&ctx.cwd).ok_or("rm: the current folder does not exist")?);
    for t in &f.rest {
        let p = resolve(&ctx.cwd, t);
        let kind = match p.symlink_metadata() {
            Ok(m) => m.file_type(),
            Err(e) if force && e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return fail(1, format!("rm: '{t}': {}", reason(&e))),
        };
        let removed = if kind.is_dir() {
            if !recursive {
                return fail(1, format!("rm: '{t}' is a folder: it needs -r"));
            }
            let Some(place) = real(&p) else { return fail(1, format!("rm: '{t}': its place is not known")) };
            if let Some(what) = precious(&place, home.as_deref(), &cwd) {
                return fail(1, format!("rm: '{t}' was not removed: it is {what}"));
            }
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };
        if let Err(e) = removed {
            return fail(1, format!("rm: '{t}': {}", reason(&e)));
        }
    }
    ok("")
}

/// Is `p`, which may not exist, inside this folder?
pub fn inside(p: &Path, folder: &Path) -> bool {
    let up = p.ancestors().find_map(|a| a.canonicalize().ok());
    matches!((up, folder.canonicalize()), (Some(p), Ok(f)) if p.starts_with(&f))
}

/// A link stays a link.
pub fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    let kind = from.symlink_metadata()?.file_type();
    #[cfg(unix)]
    if kind.is_symlink() {
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
    }
    if !kind.is_dir() {
        return std::fs::copy(from, to).map(|_| ());
    }
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        copy_all(&e.path(), &to.join(e.file_name()))?;
    }
    Ok(())
}

/// To another disk, it is copied whole before the first one is removed.
pub fn move_to(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            copy_all(from, to)?;
            if from.symlink_metadata()?.is_dir() { std::fs::remove_dir_all(from) } else { std::fs::remove_file(from) }
        }
        done => done,
    }
}

/// A character of a name to look for; `true` if it is a `*` or a `?` that stands for others.
pub type Pattern = Vec<(char, bool)>;

fn matches(pattern: &[(char, bool)], name: &[char]) -> bool {
    // where to go on from when it fails: the last `*`, which takes one more
    let (mut p, mut n, mut back) = (0, 0, None);
    while n < name.len() {
        match pattern.get(p) {
            Some(('*', true)) => {
                back = Some((p, n));
                p += 1;
            }
            Some((c, special)) if *special || *c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => {
                let Some((star, from)) = back else { return false };
                back = Some((star, from + 1));
                p = star + 1;
                n = from + 1;
            }
        }
    }
    pattern[p..].iter().all(|c| *c == ('*', true))
}

/// The names that match, in order. One that starts with a point has to be asked for.
pub fn glob(cwd: &Path, pattern: &Pattern) -> Vec<String> {
    let mut found = vec![String::new()];
    let parts: Vec<&[(char, bool)]> = pattern.split(|c| *c == ('/', false)).collect();
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let end = if last { "" } else { "/" };
        let mut next = Vec::new();
        for before in &found {
            if !part.iter().any(|c| c.1) {
                let name: String = part.iter().map(|c| c.0).collect();
                let path = format!("{before}{name}{end}");
                if resolve(cwd, &path).exists() {
                    next.push(path);
                }
                continue;
            }
            for e in std::fs::read_dir(resolve(cwd, before)).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let hidden = name.starts_with('.') && part.first() != Some(&('.', false));
                if !hidden && (last || e.path().is_dir()) && matches(part, &name.chars().collect::<Vec<_>>()) {
                    next.push(format!("{before}{name}{end}"));
                }
            }
        }
        found = next;
    }
    found.sort();
    found
}

/// The programs of the system are looked for here too.
pub fn runs(p: &PathBuf) -> bool {
    #[cfg(unix)]
    let may = p.metadata().is_ok_and(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0);
    #[cfg(not(unix))]
    let may = true;
    may && p.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_files() {
        let p = |s: &str| s.chars().map(|c| (c, "*?".contains(c))).collect::<Pattern>();
        let m = |a: &str, b: &str| matches(&p(a), &b.chars().collect::<Vec<_>>());
        assert!(m("*.rs", "a.rs") && m("a*b*c", "aXbYbc") && m("?", "é") && m("**", ""));
        assert!(!m("*.rs", "a.r") && !m("?", "") && !m(&"*a".repeat(30), &"a".repeat(29)));
        assert!(!matches(&[('*', false)], &['a']));
    }

    /// Only the answer: nothing is removed here.
    #[test]
    fn what_is_never_removed() {
        let says = |p: &str| precious(Path::new(p), Some(Path::new("/users/ana")), Path::new("/work/app/src")).is_some();
        assert!(["/", "/users", "/users/ana", "/work", "/work/app", "/work/app/src"].iter().all(|p| says(p)));
        assert!(!["/users/ana/old", "/users/rui", "/work/app/src/out", "/work/app2", "/tmp/x"].iter().any(|p| says(p)));
    }

    #[test]
    fn options() {
        let f = |args: &[&str]| flags("x", &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), "nc", "ab");
        let all = f(&["-ab", "-n5", "f", "--", "-z"]).unwrap();
        assert_eq!((all.set, all.values[&'n'].as_str(), all.rest), (vec!['a', 'b'], "5", vec!["f".to_string(), "-z".into()]));
        assert_eq!(f(&["-12"]).unwrap().values[&'n'], "12");
        assert_eq!(f(&["-z"]).err().unwrap(), "x: the option '-z' is not known");
        assert_eq!(f(&["-n"]).err().unwrap(), "x: '-n' needs a value");
    }
}
