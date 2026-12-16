//! Dependencies: `fogu add`, `fogu remove`, `fogu install`, `fogu update` and `fogu list`.
//!
//! A package is a project (a folder with `fogu.toml`) whose entry file has the exports. `fogu.toml` says
//! where each one comes from; `fogu.lock` has the exact commit and the checksum of its files. The files
//! stay in a store shared by all projects, `~/.fogu/packages/<name>@<commit>`. Nothing of a package is
//! executed when it is installed, and compiling never uses the network.

use super::project::{self, Project};
use super::semver::{Range, Version};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const LOCK: &str = "fogu.lock";
const HOSTS: [(&str, &str); 4] = [
    ("github:", "https://github.com/"),
    ("gitlab:", "https://gitlab.com/"),
    ("bitbucket:", "https://bitbucket.org/"),
    ("codeberg:", "https://codeberg.org/"),
];

/// Where a package comes from, as written in `fogu.toml`.
#[derive(Debug, PartialEq)]
enum Source {
    Git { url: String, version: Wanted },
    Archive { url: String },
    /// Used in place, so that its changes are seen right away.
    Folder { path: String },
}

#[derive(Debug, PartialEq)]
enum Wanted {
    /// The default branch.
    Head,
    /// A branch, a tag or a commit.
    Ref(String),
    Range(String),
}

impl Source {
    fn parse(text: &str) -> Result<Source, String> {
        let fail = |why: &str| Err(format!("'{text}': {why}"));
        if text.chars().any(|c| c.is_control() || c.is_whitespace() && c != ' ' || "\"\\".contains(c)) {
            return fail("invalid character in the source");
        }
        if text.starts_with("./") || text.starts_with("../") {
            return Ok(Source::Folder { path: text.to_string() });
        }
        let (place, version) = match text.split_once('#') {
            None => (text, Wanted::Head),
            Some((place, version)) => match version.strip_prefix("semver:") {
                Some(range) if Range::parse(range).is_some() => (place, Wanted::Range(range.to_string())),
                Some(_) => return fail("invalid version range"),
                None if valid_ref(version) => (place, Wanted::Ref(version.to_string())),
                None => return fail("invalid branch, tag or commit"),
            },
        };
        if place.contains(' ') {
            return fail("invalid character in the source");
        }
        for (prefix, host) in HOSTS {
            if let Some(path) = place.strip_prefix(prefix) {
                if !valid_repository(path) {
                    return fail(&format!("expected {prefix}user/repo"));
                }
                return Ok(Source::Git { url: format!("{host}{}.git", path.strip_suffix(".git").unwrap_or(path)), version });
            }
        }
        let remote = ["https://", "ssh://"].iter().find_map(|p| place.strip_prefix(p));
        if let Some(rest) = remote {
            let authority = rest.split('/').next().unwrap_or_default();
            if authority.is_empty() || authority.starts_with('-') {
                return fail("invalid URL");
            }
            let user = authority.rsplit_once('@').map(|(user, _)| user);
            if user.is_some_and(|u| place.starts_with("https://") || u.contains(':') || u.starts_with('-')) {
                return fail("credentials do not belong in fogu.toml: configure them in git");
            }
            if place.starts_with("https://") && (place.ends_with(".tar.gz") || place.ends_with(".tgz")) {
                if version != Wanted::Head {
                    return fail("an archive has no versions");
                }
                return Ok(Source::Archive { url: place.to_string() });
            }
            return Ok(Source::Git { url: place.to_string(), version });
        }
        if place.starts_with("git@") && place.contains(':') {
            return Ok(Source::Git { url: place.to_string(), version });
        }
        if let Some(url) = place.strip_prefix("git+").filter(|u| u.starts_with("file:///")) {
            return Ok(Source::Git { url: url.to_string(), version });
        }
        fail("unknown source: use user/repo, gitlab:group/repo, a git or .tar.gz URL (https, ssh), or ./folder")
    }

    /// The repository without the version: two versions of one package have the same place.
    fn place(&self) -> &str {
        match self {
            Source::Git { url, .. } | Source::Archive { url } => url,
            Source::Folder { path } => path,
        }
    }
}

fn valid_ref(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(['-', '/'])
        && !text.contains("..")
        && text.chars().all(|c| c.is_alphanumeric() || "-_./+".contains(c))
}

fn valid_repository(path: &str) -> bool {
    let part = |p: &str| !p.is_empty() && !p.starts_with(['-', '.']) && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    path.contains('/') && path.split('/').all(part)
}

/// An argument of `fogu add`: `[name@]source[@version]` -> the name in the imports and the source for `fogu.toml`.
fn requested(text: &str) -> Result<(String, String), String> {
    let mut alias = None;
    let mut source = text.to_string();
    if !text.starts_with("git@") {
        if let Some((name, rest)) = text.split_once('@').filter(|(name, _)| project::check_name(name).is_ok()) {
            alias = Some(name.to_string());
            source = rest.to_string();
        }
    }
    let prefixed = HOSTS.iter().any(|(p, _)| source.starts_with(p));
    let local = source.starts_with('.') || source.starts_with('/');
    if !prefixed && !local && !source.contains(':') {
        let place = source.split(['@', '#']).next().unwrap_or_default();
        if !valid_repository(place) {
            return Err(format!("'{text}': there is no package registry: use user/repo, a git URL or ./folder"));
        }
        source = format!("github:{source}");
    }
    if source.starts_with('/') {
        return Err(format!("'{text}': use a path relative to the project, ./folder or ../folder"));
    }
    // user/repo@^1.2.0 and user/repo@v1.2.0
    if !local && HOSTS.iter().any(|(p, _)| source.starts_with(p)) {
        if let Some((place, version)) = source.clone().split_once('@') {
            let semver = if Range::parse(version).is_some() { "semver:" } else { "" };
            source = format!("{place}#{semver}{version}");
        }
    }
    let parsed = Source::parse(&source)?;
    let name = match alias {
        Some(name) => name,
        None => {
            let last = parsed.place().trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or_default();
            let name = [".git", ".tar.gz", ".tgz"].iter().find_map(|s| last.strip_suffix(s)).unwrap_or(last);
            if project::check_name(name).is_err() {
                return Err(format!("'{name}' cannot be a package name: choose one with 'fogu add name@{text}'"));
            }
            name.to_string()
        }
    };
    Ok((name, source))
}

/// An entry of `fogu.lock`.
#[derive(Debug, Clone, PartialEq, Default)]
struct Locked {
    source: String,
    /// Only of a git package.
    commit: String,
    /// Of the files of the package; empty for a local folder.
    sha256: String,
}

impl Locked {
    /// The folder with the files.
    fn folder(&self, name: &str, root: &Path) -> Result<PathBuf, String> {
        if let Source::Folder { path } = Source::parse(&self.source)? {
            return Ok(root.join(path));
        }
        let id = if self.commit.is_empty() { &self.sha256 } else { &self.commit };
        // it becomes part of a path
        if id.len() < 40 || self.sha256.len() != 64 || !(id.clone() + &self.sha256).bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{LOCK}: invalid entry '{name}': delete the file and run 'fogu install'"));
        }
        Ok(store()?.join(format!("{name}@{id}")))
    }
}

type Lock = BTreeMap<String, Locked>;

fn read_lock(root: &Path) -> Result<Lock, String> {
    let file = root.join(LOCK);
    if !file.exists() {
        return Ok(Lock::new());
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut lock = Lock::new();
    for e in project::entries(&text).map_err(|e| format!("{}:{e}", file.display()))? {
        project::check_name(e.section).map_err(|m| format!("{}:{}: {m}", file.display(), e.line))?;
        let locked = lock.entry(e.section.to_string()).or_default();
        match e.key {
            "source" => locked.source = e.value.to_string(),
            "commit" => locked.commit = e.value.to_string(),
            "sha256" => locked.sha256 = e.value.to_string(),
            other => return Err(format!("{}:{}: unknown key '{other}'", file.display(), e.line)),
        }
    }
    Ok(lock)
}

fn write_lock(root: &Path, lock: &Lock) -> Result<(), String> {
    let file = root.join(LOCK);
    let mut text = String::from("# Written by fogu: the exact version of each dependency. Keep it in git.\n");
    for (name, l) in lock {
        text += &format!("\n[{name}]\nsource = \"{}\"\n", l.source);
        for (key, value) in [("commit", &l.commit), ("sha256", &l.sha256)] {
            if !value.is_empty() {
                text += &format!("{key} = \"{value}\"\n");
            }
        }
    }
    let done = if lock.is_empty() && !file.exists() { Ok(()) } else { std::fs::write(&file, text) };
    done.map_err(|e| format!("{}: {e}", file.display()))
}

const HOME: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

/// `~/.fogu/packages`; `FOGU_HOME` replaces `~/.fogu`.
fn store() -> Result<PathBuf, String> {
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = set("FOGU_HOME").or_else(|| set(HOME).map(|h| h.join(".fogu"))).ok_or_else(|| format!("neither {HOME} nor FOGU_HOME is set"))?;
    Ok(std::path::absolute(base).map_err(|e| e.to_string())?.join("packages"))
}

/// A folder in the store that disappears if it is not moved to its final name.
struct Temporary(PathBuf);

impl Temporary {
    fn new(name: &str) -> Result<Temporary, String> {
        let dir = store()?.join(format!(".{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Temporary(dir))
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(command: &mut Command) -> Result<String, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let o = command.output().map_err(|e| format!("cannot run '{program}': {e}"))?;
    if o.status.success() {
        return Ok(String::from_utf8_lossy(&o.stdout).into_owned());
    }
    Err(format!("{program}: {}", String::from_utf8_lossy(&o.stderr).trim()))
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    // the user's credentials are used, but nothing is asked; inside a hook, git sets these variables
    command.env("GIT_TERMINAL_PROMPT", "0");
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY"] {
        command.env_remove(name);
    }
    run(command.arg("-C").arg(dir).args(["-c", "core.autocrlf=false", "-c", "advice.detachedHead=false"]).args(args))
}

/// The commit for the version that was asked for; `None` if only a complete download can tell.
fn resolve(url: &str, version: &Wanted) -> Result<Option<String>, String> {
    let listed = git(Path::new("."), &["ls-remote", "--", url])?;
    let refs: Vec<(&str, &str)> = listed.lines().filter_map(|l| l.split_once('\t')).collect();
    let find = |name: &str| refs.iter().find(|(_, r)| *r == name).map(|(commit, _)| commit.to_string());
    // an annotated tag has its own hash: `^{}` is the commit
    let tag = |name: &str| find(&format!("refs/tags/{name}^{{}}")).or_else(|| find(&format!("refs/tags/{name}")));
    match version {
        Wanted::Head => find("HEAD").map(Some).ok_or(format!("{url}: the repository is empty")),
        Wanted::Ref(name) => match tag(name).or_else(|| find(&format!("refs/heads/{name}"))) {
            Some(commit) => Ok(Some(commit)),
            None if (7..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(None),
            None => Err(format!("{url}: there is no branch, tag or commit '{name}'")),
        },
        Wanted::Range(text) => {
            let range = Range::parse(text).ok_or(format!("invalid version range '{text}'"))?;
            let tags = refs.iter().filter_map(|(_, r)| r.strip_prefix("refs/tags/")).filter(|t| !t.ends_with("^{}"));
            let versions = tags.filter_map(|t| Some((Version::parse(t)?, t))).filter(|(v, _)| range.contains(v));
            let best = versions.max_by(|a, b| a.0.cmp(&b.0)).ok_or(format!("{url}: no version tag (v1.2.3) satisfies '{text}'"))?;
            Ok(tag(best.1))
        }
    }
}

/// Downloads a git package to `dir`, and returns the commit.
fn clone(url: &str, version: &Wanted, commit: Option<String>, dir: &Path) -> Result<String, String> {
    git(dir, &["init", "-q"])?;
    let shallow = |c: &String| git(dir, &["fetch", "-q", "--depth", "1", "--no-tags", "--", url, c]).is_ok();
    // not every server gives a commit by its hash
    let target = match commit {
        Some(c) if shallow(&c) => c,
        other => {
            git(dir, &["fetch", "-q", "--", url, "+refs/heads/*:refs/remotes/origin/*", "+refs/tags/*:refs/tags/*"])?;
            match (other, version) {
                (Some(c), _) => c,
                (None, Wanted::Ref(name)) => name.clone(),
                _ => return Err(format!("{url}: cannot find the version")),
            }
        }
    };
    let commit = git(dir, &["rev-parse", "--verify", "-q", "--end-of-options", &format!("{target}^{{commit}}")])
        .map_err(|_| format!("{url}: there is no commit '{target}'"))?;
    let commit = commit.trim().to_string();
    git(dir, &["checkout", "-q", "--detach", &commit])?;
    std::fs::remove_dir_all(dir.join(".git")).map_err(|e| e.to_string())?;
    Ok(commit)
}

/// Downloads an archive to `dir`; a single folder at its top, as GitHub's archives have, does not count.
fn unpack(url: &str, dir: &Path) -> Result<PathBuf, String> {
    let (file, files) = (dir.join("package.tar.gz"), dir.join("files"));
    std::fs::create_dir(&files).map_err(|e| e.to_string())?;
    run(Command::new("curl").args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "-o"]).arg(&file).arg("--").arg(url))?;
    // relative: some versions of tar take the `C:` of Windows for the name of a machine
    run(Command::new("tar").args(["-xzf", "package.tar.gz", "-C", "files"]).current_dir(dir))?;
    let top: Vec<_> = std::fs::read_dir(&files).map_err(|e| e.to_string())?.flatten().collect();
    match &top[..] {
        [one] if one.file_type().is_ok_and(|t| t.is_dir()) => Ok(one.path()),
        _ => Ok(files),
    }
}

/// Hash of the names and contents of every file in the folder.
fn checksum(dir: &Path) -> Result<String, String> {
    fn visit(dir: &Path, prefix: &str, hash: &mut Sha256) -> std::io::Result<()> {
        let mut entries = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = format!("{prefix}{}", e.file_name().to_string_lossy());
            let kind = e.file_type()?;
            if kind.is_dir() {
                visit(&e.path(), &format!("{name}/"), hash)?;
                continue;
            }
            let (tag, content) = if kind.is_symlink() {
                (b'l', std::fs::read_link(e.path())?.to_string_lossy().into_owned().into_bytes())
            } else {
                (b'f', std::fs::read(e.path())?)
            };
            hash.update([tag]);
            for part in [name.as_bytes(), &content] {
                hash.update((part.len() as u64).to_le_bytes());
                hash.update(part);
            }
        }
        Ok(())
    }
    let mut hash = Sha256::new();
    visit(dir, "", &mut hash).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Puts the package in the store. With `pinned`, exactly that version.
fn fetch(name: &str, text: &str, pinned: Option<&Locked>) -> Result<Locked, String> {
    let source = Source::parse(text)?;
    if let Some(l) = pinned {
        let folder = l.folder(name, Path::new(""))?;
        if folder.is_dir() {
            if checksum(&folder)? != l.sha256 {
                return Err(format!("'{name}' was changed in the store: delete {} and run 'fogu install'", folder.display()));
            }
            return Ok(l.clone());
        }
    }
    let tmp = Temporary::new(name)?;
    let (files, commit) = match &source {
        Source::Git { url, version } => {
            let commit = match pinned {
                Some(l) => Some(l.commit.clone()),
                None => resolve(url, version)?,
            };
            (tmp.0.clone(), clone(url, version, commit, &tmp.0)?)
        }
        Source::Archive { url } => (unpack(url, &tmp.0)?, String::new()),
        Source::Folder { .. } => unreachable!("a folder is used in place"),
    };
    let new = Locked { source: text.to_string(), commit, sha256: checksum(&files)? };
    if let Some(l) = pinned.filter(|l| **l != new) {
        return Err(format!("'{name}' is not what {LOCK} says: expected the checksum {}, got {}", l.sha256, new.sha256));
    }
    let folder = new.folder(name, Path::new(""))?;
    if folder.is_dir() && checksum(&folder)? != new.sha256 {
        return Err(format!("'{name}' was changed in the store: delete {} and run 'fogu install'", folder.display()));
    }
    // another `fogu` may have put it there meanwhile: the files are the same
    if !folder.is_dir() {
        std::fs::rename(&files, &folder).or_else(|e| if folder.is_dir() { Ok(()) } else { Err(format!("{}: {e}", folder.display())) })?;
    }
    Ok(new)
}

/// The manifest of an installed package.
fn package(name: &str, folder: &Path) -> Result<Project, String> {
    if !folder.is_dir() {
        return Err(format!("package '{name}': there is no folder {}", folder.display()));
    }
    project::read(folder)?.ok_or(format!("'{name}' is not a Fogu package: it has no {}", project::MANIFEST))
}

struct Pending {
    name: String,
    source: String,
    /// The package that asks for it; `None` is the project.
    by: Option<String>,
}

/// Installs `dependencies` and what they need. `renew` says which packages leave the version of `old`.
fn install_all(root: &Path, dependencies: &BTreeMap<String, String>, old: &Lock, frozen: bool, renew: &dyn Fn(&str) -> bool) -> Result<Lock, String> {
    let pending = |(name, source): (&String, &String), by: Option<&String>| Pending { name: name.clone(), source: source.clone(), by: by.cloned() };
    // breadth first: what the project asks for comes before what its packages ask for
    let mut queue: VecDeque<Pending> = dependencies.iter().map(|d| pending(d, None)).collect();
    let mut lock = Lock::new();
    while let Some(p) = queue.pop_front() {
        let Pending { name, source, by } = p;
        if let Some(chosen) = lock.get(&name) {
            if chosen.source != source {
                let by = by.unwrap_or_default();
                let same = Source::parse(&chosen.source)?.place() == Source::parse(&source)?.place();
                if !same && !dependencies.contains_key(&name) {
                    return Err(format!(
                        "two different packages are called '{name}': {} and {source} (wanted by '{by}')\n  choose one with 'fogu add {name}@<source>'",
                        chosen.source
                    ));
                }
                eprintln!("warning: '{by}' asks for {name} from {source}; {} is used", chosen.source);
            }
            continue;
        }
        let context = |e: String| match &by {
            Some(by) => format!("{e}\n  (a dependency of '{by}')"),
            None => e,
        };
        let pinned = old.get(&name).filter(|l| l.source == source && !renew(&name));
        let locked = if let Source::Folder { .. } = Source::parse(&source).map_err(context)? {
            Locked { source: source.clone(), ..Locked::default() }
        } else {
            if frozen && pinned.is_none() {
                return Err(format!("{LOCK} is out of date: '{name}' ({source}) is not in it"));
            }
            fetch(&name, &source, pinned).map_err(context)?
        };
        let folder = locked.folder(&name, root)?;
        let manifest = package(&name, &folder).map_err(context)?;
        for (dependency, wanted) in &manifest.dependencies {
            let mut wanted = wanted.clone();
            if let Source::Folder { path } = Source::parse(&wanted).map_err(|e| format!("package '{name}': {e}"))? {
                // a local package may use its neighbours; in another machine the path would mean nothing
                let Source::Folder { path: from } = Source::parse(&source)? else {
                    return Err(format!("package '{name}' depends on the local folder {path}: it cannot be installed"));
                };
                wanted = relative(&from, &path);
            }
            queue.push_back(pending((dependency, &wanted), Some(&name)));
        }
        lock.insert(name, locked);
    }
    if frozen && lock != *old {
        return Err(format!("{LOCK} is out of date: run 'fogu install' without --frozen"));
    }
    Ok(lock)
}

/// `./a/b` + `../c` -> `./a/c`, so that the same folder is always written in the same way.
fn relative(from: &str, path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in from.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let joined = parts.join("/");
    if parts.first() == Some(&"..") { joined } else { format!("./{joined}") }
}

fn current() -> Result<Project, String> {
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    project::find(&here)?.ok_or(format!("this is not a project (no {}): run 'fogu init' first", project::MANIFEST))
}

/// The packages of `fogu.lock`: the name, the folder, and whether it was downloaded.
pub(super) fn installed(p: &Project) -> Result<Vec<(String, PathBuf, bool)>, String> {
    let package = |(name, l): (String, Locked)| {
        let downloaded = !matches!(Source::parse(&l.source)?, Source::Folder { .. });
        Ok((name.clone(), l.folder(&name, &p.root)?, downloaded))
    };
    read_lock(&p.root)?.into_iter().map(package).collect()
}

fn describe(name: &str, l: &Locked) -> String {
    let id = if l.commit.is_empty() { &l.sha256 } else { &l.commit };
    let id = id.get(..12).map(|i| format!(" ({i})")).unwrap_or_default();
    format!("{name}  {}{id}", l.source)
}

/// Shows what is different from before.
fn report(old: &Lock, new: &Lock) {
    let mut changed = false;
    for (name, l) in new.iter().filter(|(name, l)| old.get(*name) != Some(*l)) {
        println!("{} {}", if old.contains_key(name) { "~" } else { "+" }, describe(name, l));
        changed = true;
    }
    for (name, l) in old.iter().filter(|(name, _)| !new.contains_key(*name)) {
        println!("- {}", describe(name, l));
        changed = true;
    }
    if !changed {
        println!("{} package(s), nothing changed", new.len());
    }
}

/// Writes the new manifest and the new lock, after everything went well.
fn save(p: &Project, manifest: Option<String>, old: &Lock, new: &Lock) -> Result<(), String> {
    if let Some(text) = manifest {
        let file = p.root.join(project::MANIFEST);
        std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    if old != new {
        write_lock(&p.root, new)?;
    }
    report(old, new);
    Ok(())
}

fn manifest_text(p: &Project) -> Result<String, String> {
    let file = p.root.join(project::MANIFEST);
    std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))
}

/// `fogu add <source>...`, also `fogu get`.
pub fn add(args: &[String]) -> Result<(), String> {
    if args.is_empty() || args.iter().any(|a| a.starts_with('-')) {
        return Err("usage: fogu add <user/repo[@version] | git URL | archive URL | ./folder>...".into());
    }
    let mut p = current()?;
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut text = manifest_text(&p)?;
    let mut names = Vec::new();
    for arg in args {
        let (name, mut source) = requested(arg)?;
        if name == p.name {
            return Err(format!("'{name}' is the name of this project: choose another with 'fogu add name@{arg}'"));
        }
        // fogu.toml has paths relative to the project, and the command to the current folder
        if let (Source::Folder { path }, Ok(inside)) = (Source::parse(&source)?, here.strip_prefix(&p.root)) {
            source = relative(&inside.to_string_lossy(), &path);
        }
        text = project::set_dependency(&text, &name, Some(&source));
        p.dependencies.insert(name.clone(), source);
        names.push(name);
    }
    let old = read_lock(&p.root)?;
    // asking again for a package gets its latest version
    let new = install_all(&p.root, &p.dependencies, &old, false, &|n| names.iter().any(|name| name == n))?;
    save(&p, Some(text), &old, &new)?;
    for name in names {
        println!("\n    import * as {} from \"{name}\"", name.replace('-', "_"));
    }
    Ok(())
}

pub fn remove(names: &[String]) -> Result<(), String> {
    if names.is_empty() {
        return Err("usage: fogu remove <name>...".into());
    }
    let mut p = current()?;
    let mut text = manifest_text(&p)?;
    for name in names {
        if p.dependencies.remove(name).is_none() {
            return Err(format!("'{name}' is not in {}", project::MANIFEST));
        }
        text = project::set_dependency(&text, name, None);
    }
    let old = read_lock(&p.root)?;
    let new = install_all(&p.root, &p.dependencies, &old, false, &|_| false)?;
    save(&p, Some(text), &old, &new)
}

/// `--frozen` does not change `fogu.lock`: for automatic builds.
pub fn install(args: &[String]) -> Result<(), String> {
    let frozen = match args {
        [] => false,
        [a] if a == "--frozen" => true,
        _ => return Err("usage: fogu install [--frozen]   (to add a package: fogu add <source>)".into()),
    };
    let p = current()?;
    let old = read_lock(&p.root)?;
    let new = install_all(&p.root, &p.dependencies, &old, frozen, &|_| false)?;
    save(&p, None, &old, &new)
}

/// Moves to the latest versions that `fogu.toml` allows.
pub fn update(names: &[String]) -> Result<(), String> {
    let p = current()?;
    let old = read_lock(&p.root)?;
    if let Some(name) = names.iter().find(|n| !old.contains_key(*n)) {
        return Err(format!("'{name}' is not installed"));
    }
    let new = install_all(&p.root, &p.dependencies, &old, false, &|n| names.is_empty() || names.iter().any(|name| name == n))?;
    save(&p, None, &old, &new)
}

pub fn list(args: &[String]) -> Result<(), String> {
    if !args.is_empty() {
        return Err("usage: fogu list".into());
    }
    let p = current()?;
    let lock = read_lock(&p.root)?;
    for (name, source) in &p.dependencies {
        match lock.get(name).filter(|l| l.source == *source) {
            Some(l) => println!("{}", describe(name, l)),
            None => println!("{name}  {source}  (not installed: run 'fogu install')"),
        }
    }
    for (name, l) in lock.iter().filter(|(name, _)| !p.dependencies.contains_key(*name)) {
        println!("{}  [indirect]", describe(name, l));
    }
    if p.dependencies.is_empty() {
        println!("no dependencies");
    }
    Ok(())
}

/// For the compiler: the package that a file of the project in `dir` imports by name.
pub fn locate(dir: &Path, name: &str) -> Result<crate::frontend::modules::Package, String> {
    let unknown = || format!("package '{name}' not found: add it with 'fogu add <source>', or write './{name}' for a file");
    let dir = std::path::absolute(dir).map_err(|e| e.to_string())?;
    let p = project::find(&dir)?.ok_or_else(unknown)?;
    let lock = read_lock(&p.root)?;
    let declared = p.dependencies.get(name);
    let locked = lock.get(name).filter(|l| declared.is_none_or(|source| l.source == *source));
    let Some(locked) = locked else {
        return Err(if declared.is_some() { format!("package '{name}' is not installed: run 'fogu install'") } else { unknown() });
    };
    let folder = locked.folder(name, &p.root)?;
    if !folder.is_dir() {
        return Err(format!("package '{name}' is not installed: run 'fogu install'"));
    }
    let manifest = package(name, &folder)?;
    Ok(crate::frontend::modules::Package { root: folder, entry: manifest.entry })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_add_accepts() {
        for (text, name, source) in [
            ("ana/greet", "greet", "github:ana/greet"),
            ("ana/greet@^1.2.0", "greet", "github:ana/greet#semver:^1.2.0"),
            ("ana/greet@1.2.0", "greet", "github:ana/greet#semver:1.2.0"),
            ("ana/greet@v1.2.0", "greet", "github:ana/greet#v1.2.0"),
            ("ana/greet#main", "greet", "github:ana/greet#main"),
            ("hi@ana/greet@~1.0.0", "hi", "github:ana/greet#semver:~1.0.0"),
            ("hi@github:ana/greet", "hi", "github:ana/greet"),
            ("gitlab:group/sub/greet#v2", "greet", "gitlab:group/sub/greet#v2"),
            ("https://example.com/x/greet.git", "greet", "https://example.com/x/greet.git"),
            ("https://example.com/greet.tar.gz", "greet", "https://example.com/greet.tar.gz"),
            ("git@example.com:ana/greet.git", "greet", "git@example.com:ana/greet.git"),
            ("ssh://git@example.com/ana/greet.git#main", "greet", "ssh://git@example.com/ana/greet.git#main"),
            ("./libs/greet", "greet", "./libs/greet"),
            ("hi@../greet", "hi", "../greet"),
        ] {
            assert_eq!(requested(text), Ok((name.to_string(), source.to_string())), "{text}");
        }
    }

    #[test]
    fn what_add_refuses() {
        for (text, message) in [
            ("greet", "no package registry"),
            ("greet@1.0.0", "no package registry"),
            ("/abs/greet", "relative to the project"),
            ("ana/greet#", "invalid branch"),
            ("ana/greet#--upload-pack=x", "invalid branch"),
            ("-x/greet", "no package registry"),
            ("http://example.com/greet.git", "unknown source"),
            ("ext::sh -c x", "invalid character"),
            ("ext::sh", "unknown source"),
            ("https://token@example.com/greet.git", "credentials"),
            ("ssh://-oProxyCommand=x/greet", "invalid URL"),
            ("ana/fogu.json", "choose one with"),
            ("ana/greet\"", "no package registry"),
            ("./a\nb", "invalid character"),
        ] {
            let e = requested(text).unwrap_err();
            assert!(e.contains(message), "{text}: {e}");
        }
    }

    #[test]
    fn paths_of_neighbours() {
        assert_eq!(relative("./libs/a", "../b"), "./libs/b");
        assert_eq!(relative("../a", "../b"), "../b");
        assert_eq!(relative("", "../../b"), "../../b");
        assert_eq!(relative("src", "./b"), "./src/b");
    }

    #[test]
    fn a_lock_never_leaves_the_store() {
        let bad = Locked { source: "github:a/b".into(), commit: "../../../../../../../../../../../../../../../../etc".into(), sha256: "0".repeat(64) };
        assert!(bad.folder("b", Path::new("/p")).is_err());
    }
}
