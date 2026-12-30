//! Dependencies: `fogu add`, `fogu remove`, `fogu install`, `fogu update`, `fogu list` and `fogu audit`.
//!
//! A package is a project whose entry file has the exports. `fogu.json` says where each one comes from;
//! `fogu.lock` has the exact commit and the checksum of its files. The files stay in a store shared by all
//! projects, `~/.fogu/fogu_modules/<name>@<commit>`. The lock and the store are those of Fogu 0.8: both can use
//! the same ones. Nothing of a package is executed when it is installed, and compiling never uses the network.

use super::json::{object, Json};
use super::project::{self, Project, MANIFEST};
use super::semver::{Range, Version};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

pub const LOCK: &str = "fogu.lock";
/// The store, and the folder of a project with its own copies of the packages.
pub const MODULES: &str = "fogu_modules";
/// What the lock has as the commit of a `link:`.
const LINKED: &str = "link";
/// Where the packages without a repository are: `fogu add mcu`.
const SERVER: &str = "https://fogulang.microaitec.com";
const HOSTS: [(&str, &str); 5] = [
    ("github:", "https://github.com/"),
    ("gitlab:", "https://gitlab.com/"),
    ("bitbucket:", "https://bitbucket.org/"),
    ("codeberg:", "https://codeberg.org/"),
    ("sourcehut:", "https://git.sr.ht/"),
];

/// Where a package comes from, as written in `fogu.json`.
#[derive(Debug, PartialEq)]
enum Source {
    Git { url: String, version: Wanted },
    Archive { url: String },
    /// `file:`, a folder or an archive that is copied to the store.
    Copy { path: String },
    /// `link:`, a folder used in place, so that its changes are seen right away.
    Link { path: String },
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
        if text.chars().any(|c| c.is_control() || c == '"') {
            return fail("invalid character in the source");
        }
        if let Some(path) = text.strip_prefix("link:") {
            return Ok(Source::Link { path: path.to_string() });
        }
        if let Some(path) = text.strip_prefix("file:") {
            let path = path.strip_prefix("//").unwrap_or(path);
            // file:///C:/x
            let path = path.strip_prefix('/').filter(|p| is_drive(p)).unwrap_or(path);
            return Ok(Source::Copy { path: path.to_string() });
        }
        if is_path(text) {
            return Ok(Source::Copy { path: text.to_string() });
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
        if place.contains(char::is_whitespace) || place.contains("::") {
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
        if valid_repository(place) && place.matches('/').count() == 1 {
            return Ok(Source::Git { url: format!("https://github.com/{}.git", place.strip_suffix(".git").unwrap_or(place)), version });
        }
        let url = place.strip_prefix("git+").unwrap_or(place);
        if let Some((protocol, rest)) = url.split_once("://").filter(|(p, _)| ["https", "http", "ssh", "git"].contains(p)) {
            let authority = rest.split('/').next().unwrap_or_default();
            if authority.is_empty() || authority.starts_with('-') {
                return fail("invalid URL");
            }
            let user = authority.rsplit_once('@').map(|(user, _)| user);
            if user.is_some_and(|u| protocol != "ssh" || u.contains(':') || u.starts_with('-')) {
                return fail("credentials do not belong in fogu.json: configure them in git");
            }
            if protocol.starts_with("http") && is_archive(url) {
                if version != Wanted::Head {
                    return fail("an archive has no versions");
                }
                return Ok(Source::Archive { url: url.to_string() });
            }
            return Ok(Source::Git { url: url.to_string(), version });
        }
        let by_ssh = url.split_once('@').is_some_and(|(user, rest)| !user.is_empty() && !user.starts_with('-') && rest.contains(':'));
        if by_ssh || (place.starts_with("git+file:///")) {
            return Ok(Source::Git { url: url.to_string(), version });
        }
        fail("unknown source: use a name, user/repo, gitlab:group/repo, a git or .tar.gz URL, or ./folder")
    }

    /// As it is written in `fogu.json`.
    fn text(&self) -> String {
        match self {
            Source::Link { path } => format!("link:{path}"),
            Source::Copy { path } => format!("file:{path}"),
            Source::Archive { url } => url.clone(),
            Source::Git { url, version } => {
                let known = HOSTS.iter().find_map(|(prefix, host)| {
                    let path = url.strip_prefix(host)?;
                    Some(format!("{prefix}{}", path.strip_suffix(".git").unwrap_or(path)))
                });
                let place = known.unwrap_or_else(|| if url.starts_with("file:") { format!("git+{url}") } else { url.clone() });
                match version {
                    Wanted::Head => place,
                    Wanted::Ref(name) => format!("{place}#{name}"),
                    Wanted::Range(range) => format!("{place}#semver:{range}"),
                }
            }
        }
    }

    /// From a local path, where another one begins: that of the folder that has the `fogu.json`.
    fn moved(self, change: impl Fn(&str) -> String) -> Source {
        match self {
            Source::Copy { path } => Source::Copy { path: change(&path) },
            Source::Link { path } => Source::Link { path: change(&path) },
            other => other,
        }
    }

    fn is_local(&self) -> bool {
        matches!(self, Source::Copy { .. } | Source::Link { .. })
    }
}

fn is_drive(text: &str) -> bool {
    matches!(text.as_bytes(), [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic())
}

fn is_path(text: &str) -> bool {
    [".", ".."].contains(&text) || ["./", "../", ".\\", "..\\", "/"].iter().any(|p| text.starts_with(p)) || is_drive(text)
}

fn is_archive(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.ends_with(".tar.gz") || text.ends_with(".tgz")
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

/// `name` or `name@version`: a package of the server.
fn of_server(text: &str) -> Option<(&str, &str)> {
    let (name, version) = text.split_once('@').unwrap_or((text, "latest"));
    let valid = project::check_name(name).is_ok() && !version.is_empty() && version.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c));
    valid.then(|| (name, version.trim_start_matches('v')))
}

/// An argument of `fogu add`: `[name@]source[@version]` -> the name in the imports, if it has one, and the source.
fn requested(text: &str) -> (Option<&str>, String) {
    let alias = text.split_once('@').filter(|(name, rest)| *name != "git" && project::is_package_name(name) && rest.contains(['/', ':']));
    let (name, source) = alias.map_or((None, text), |(name, rest)| (Some(name), rest));
    // user/repo@^1.2.0 and user/repo@v1.2.0, but not git@host:user/repo
    let version = source.rsplit_once('@').filter(|(place, version)| {
        let local = is_path(place) || place.starts_with("file:") || place.starts_with("link:");
        !local && place.contains(['/', ':']) && !version.contains(['/', ':', '#']) && !source.contains('#')
    });
    let source = version.map_or(source.to_string(), |(place, version)| {
        let semver = if Range::parse(version).is_some() { "semver:" } else { "" };
        format!("{place}#{semver}{version}")
    });
    (name, source)
}

/// The name of a package that was added without one: the last part of where it comes from.
fn own_name(source: &Source) -> &str {
    let (Source::Git { url: place, .. } | Source::Archive { url: place } | Source::Copy { path: place } | Source::Link { path: place }) = source;
    let last = place.trim_end_matches(['/', '\\']).rsplit(['/', '\\', ':']).next().unwrap_or_default();
    [".git", ".tar.gz", ".tgz"].iter().find_map(|s| last.strip_suffix(s)).unwrap_or(last)
}

/// `$FOGU_SERVER`, the one that the installer of Fogu 0.8 wrote in `~/.fogu/server`, or the usual one.
fn server() -> Result<String, String> {
    let set = std::env::var("FOGU_SERVER").ok().filter(|s| !s.trim().is_empty());
    let set = set.or(std::fs::read_to_string(home()?.join("server")).ok());
    let server = set.map(|s| s.trim().trim_end_matches('/').to_string());
    Ok(server.filter(|s| s.starts_with("https://") || s.starts_with("http://")).unwrap_or(SERVER.to_string()))
}

/// Asks the server for the archive of a version.
fn published(name: &str, version: &str) -> Result<Source, String> {
    let server = server()?;
    let tmp = Temporary::new()?;
    let file = tmp.0.join("answer.json");
    download(&format!("{server}/api/libs/{name}"), &file).map_err(|e| format!("there is no package '{name}' in {server}, or it did not answer\n  {e}"))?;
    let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let answer = Json::parse(&text).map_err(|e| format!("{server}: invalid answer: {e}"))?;
    let all = match answer.get("versions") {
        Some(Json::List(all)) => all.iter().filter_map(|v| v.get("version")?.text()).collect(),
        _ => Vec::new(),
    };
    let chosen = if version == "latest" { answer.get("latest").and_then(Json::text) } else { all.iter().find(|v| **v == version).copied() };
    let chosen = chosen.filter(|v| v.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c)));
    let chosen = chosen.ok_or_else(|| format!("'{name}' has no version {version} in {server} (it has: {})", all.join(", ")))?;
    Ok(Source::Archive { url: format!("{server}/libs/{name}/{chosen}.tar.gz") })
}

/// An entry of `fogu.lock`.
#[derive(Debug, Clone, PartialEq, Default)]
struct Locked {
    /// As in `fogu.json`.
    spec: String,
    /// The URL, or the complete path.
    resolved: String,
    /// For an archive, its checksum; for a folder, that of its files.
    commit: String,
    version: String,
    /// `sha256-` and the checksum of the files; empty for a `link:`.
    integrity: String,
    dependencies: BTreeMap<String, String>,
}

impl Locked {
    /// The folder with the files.
    fn folder(&self, name: &str) -> Result<PathBuf, String> {
        if self.commit == LINKED {
            return Ok(PathBuf::from(&self.resolved));
        }
        // it becomes part of a path
        if !project::is_package_name(name) || self.commit.len() < 12 || !self.commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{LOCK}: invalid entry '{name}': delete the file and run 'fogu install'"));
        }
        Ok(home()?.join(MODULES).join(format!("{}@{}", name.replace('/', "__"), &self.commit[..12])))
    }

    fn json(&self) -> Json {
        let mut all = object([("spec", self.spec.as_str().into()), ("resolved", self.resolved.as_str().into()), ("commit", self.commit.as_str().into())]);
        if !self.version.is_empty() {
            *all.entry("version") = self.version.as_str().into();
        }
        *all.entry("integrity") = self.integrity.as_str().into();
        if !self.dependencies.is_empty() {
            let each = self.dependencies.iter().map(|(name, spec)| (name.clone(), spec.as_str().into()));
            *all.entry("dependencies") = Json::Object(each.collect());
        }
        all
    }
}

type Lock = BTreeMap<String, Locked>;

fn read_lock(root: &Path) -> Result<Lock, String> {
    let file = root.join(LOCK);
    if !file.exists() {
        return Ok(Lock::new());
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let json = Json::parse(&text).map_err(|e| format!("{}:{e}\n  delete the file and run 'fogu install'", file.display()))?;
    // a key twice, or two entries for one name, are refused where the file is read: `Json::parse`
    let Some(Json::Object(packages)) = json.get("packages") else { return Ok(Lock::new()) };
    let packages = packages.iter().map(|(name, e)| {
        let text = |key: &str| e.get(key).and_then(Json::text).unwrap_or_default().to_string();
        let dependencies = match e.get("dependencies") {
            Some(Json::Object(all)) => all.iter().filter_map(|(name, spec)| Some((name.clone(), spec.text()?.to_string()))).collect(),
            _ => BTreeMap::new(),
        };
        let (spec, resolved, commit) = (text("spec"), text("resolved"), text("commit"));
        (name.clone(), Locked { spec, resolved, commit, version: text("version"), integrity: text("integrity"), dependencies })
    });
    Ok(packages.collect())
}

/// `sha256-` and the 64 digits of a checksum, as `checksum` writes them.
fn is_sum(text: &str) -> bool {
    text.strip_prefix("sha256-").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

fn write_lock(root: &Path, lock: &Lock) -> Result<(), String> {
    let file = root.join(LOCK);
    let packages = Json::Object(lock.iter().map(|(name, l)| (name.clone(), l.json())).collect());
    let json = object([("lockfileVersion", Json::Number("1".into())), ("packages", packages)]);
    super::replace_file(&file, json.pretty().as_bytes()).map_err(|e| format!("{}: {e}", file.display()))
}

const HOME: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

/// `~/.fogu`, or `FOGU_HOME`.
fn home() -> Result<PathBuf, String> {
    #[cfg(test)]
    if let Some(home) = tests::HOME.with(|home| home.borrow().clone()) {
        return Ok(home);
    }
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = set("FOGU_HOME").or_else(|| set(HOME).map(|h| h.join(".fogu"))).ok_or_else(|| format!("neither {HOME} nor FOGU_HOME is set"))?;
    std::path::absolute(base).map_err(|e| e.to_string())
}

/// A folder next to the store, which disappears if it is not moved to it.
struct Temporary(PathBuf);

impl Temporary {
    fn new() -> Result<Temporary, String> {
        let dir = home()?.join(".tmp").join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Temporary(dir))
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        // only if no other `fogu` is using it
        let _ = self.0.parent().map(std::fs::remove_dir);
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
    command.env("GIT_TERMINAL_PROMPT", "0").env("GIT_ALLOW_PROTOCOL", "file:git:http:https:ssh");
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY"] {
        command.env_remove(name);
    }
    run(command.arg("-C").arg(dir).args(["-c", "core.autocrlf=false", "-c", "advice.detachedHead=false"]).args(args))
}

/// The commit for the version that was asked for, and the number of its tag if it was found by that; no commit
/// if only a complete download can tell.
fn resolve(url: &str, version: &Wanted) -> Result<(Option<String>, String), String> {
    let listed = git(Path::new("."), &["ls-remote", "--", url])?;
    let refs: Vec<(&str, &str)> = listed.lines().filter_map(|l| l.split_once('\t')).collect();
    let find = |name: &str| refs.iter().find(|(_, r)| *r == name).map(|(commit, _)| commit.to_string());
    // an annotated tag has its own hash: `^{}` is the commit
    let tag = |name: &str| find(&format!("refs/tags/{name}^{{}}")).or_else(|| find(&format!("refs/tags/{name}")));
    match version {
        Wanted::Head => find("HEAD").map(|c| (Some(c), String::new())).ok_or(format!("{url}: the repository is empty")),
        Wanted::Ref(name) => match tag(name).or_else(|| find(&format!("refs/heads/{name}"))) {
            Some(commit) => Ok((Some(commit), String::new())),
            None if (7..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_hexdigit()) => Ok((None, String::new())),
            None => Err(format!("{url}: there is no branch, tag or commit '{name}'")),
        },
        Wanted::Range(text) => {
            let range = Range::parse(text).ok_or(format!("invalid version range '{text}'"))?;
            let tags = refs.iter().filter_map(|(_, r)| r.strip_prefix("refs/tags/")).filter(|t| !t.ends_with("^{}"));
            let versions = tags.filter_map(|t| Some((Version::parse(t)?, t))).filter(|(v, _)| range.contains(v));
            let best = versions.max_by(|a, b| a.0.cmp(&b.0)).ok_or(format!("{url}: no version tag (v1.2.3) satisfies '{text}'"))?;
            Ok((tag(best.1), best.1.trim_start_matches('v').to_string()))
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

/// Without following a server that sends to a protocol that is not encrypted, if the URL has one that is.
fn download(url: &str, file: &Path) -> Result<(), String> {
    let protocols = if url.starts_with("http://") { "=http,https" } else { "=https" };
    run(Command::new("curl").args(["-fsSL", "--proto", protocols, "--proto-redir", protocols, "-o"]).arg(file).arg("--").arg(url)).map(drop)
}

/// The files of an archive, in a new folder inside `dir`. A single folder at its top, as GitHub's archives have, does not count.
/// What the files may be is seen by who installs them (`checksum`).
fn unpack(archive: &Path, dir: &Path) -> Result<PathBuf, String> {
    let files = dir.join("files");
    std::fs::create_dir(&files).map_err(|e| e.to_string())?;
    // relative: some versions of tar take the `C:` of Windows for the name of a machine
    let local = dir.join("package.tar.gz");
    if archive != local {
        std::fs::copy(archive, &local).map_err(|e| format!("{}: {e}", archive.display()))?;
    }
    let mut tar = Command::new("tar");
    if cfg!(target_os = "macos") {
        // the `._` files stay as files, as on the other systems: the checksum is the same
        tar.args(["--options", "!mac-ext"]);
    }
    // the files are of who installs them, also for an administrator, and nothing of the archive decides what they may do
    tar.args(["--no-same-owner", "--no-same-permissions"]);
    run(tar.args(["-xzf", "package.tar.gz", "-C", "files"]).current_dir(dir))?;
    let top = std::fs::read_dir(&files).map_err(|e| e.to_string())?.flatten();
    let top: Vec<_> = top.filter(|e| !e.file_name().to_string_lossy().starts_with("._")).collect();
    match &top[..] {
        [one] if one.file_type().is_ok_and(|t| t.is_dir()) => Ok(one.path()),
        _ => Ok(files),
    }
}

/// What is installed of a folder, without links nor what is generated.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let fail = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(to).map_err(|e| fail(to, e))?;
    for e in std::fs::read_dir(from).map_err(|e| fail(from, e))?.flatten() {
        let (kind, path, new) = (e.file_type().map_err(|e| fail(from, e))?, e.path(), to.join(e.file_name()));
        if kind.is_file() {
            std::fs::copy(&path, new).map_err(|e| fail(&path, e))?;
        } else if kind.is_dir() && ![".git", MODULES, "node_modules", "target"].contains(&&*e.file_name().to_string_lossy()) {
            copy(&path, &new)?;
        }
    }
    Ok(())
}

fn hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A piece of a folder as `checksum` reads it. Each file is read once, and these are the bytes that are summed.
enum Piece<'a> {
    /// A file begins: its name from the folder, with `/`.
    File(&'a str),
    Bytes(&'a [u8]),
}

/// The checksum of a package, and the rules of what a package is. `fogu install`, `fogu audit` and every
/// compilation read a package through here, so that they agree on what is one.
///
/// A package has folders and regular files, whose names are text (UTF-8) without `\`. Nothing else has a place
/// in the checksum, so nothing else is accepted: a symbolic link would choose, outside the checksum, which of
/// the files is compiled.
///
/// The checksum is that of Fogu 0.8, so that a lock that exists stays valid: for each file, in the order of the
/// paths compared part by part, its name from the folder with `/`, a zero byte, the length of its content in
/// 8 bytes (the lowest first) and the content. The folders without files, the dates and the permissions are not
/// in it. Two different packages have different checksums: a name has no zero byte, and the length says where
/// the content ends.
fn checksum(dir: &Path, each: &mut dyn FnMut(Piece) -> Result<(), String>) -> Result<String, String> {
    use std::io::Read;
    fn list(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
        let mut entries = std::fs::read_dir(dir).map_err(fail)?.collect::<Result<Vec<_>, _>>().map_err(fail)?;
        // the first problem is always the same one
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let (path, kind) = (e.path(), e.file_type().map_err(fail)?);
            let shown = path.strip_prefix(root).unwrap_or(&path).display().to_string();
            const ONLY: &str = "a package has only folders and regular files";
            match e.file_name().to_str() {
                None => return Err(format!("the name of {shown} is not text (UTF-8)")),
                Some(name) if name.contains('\\') => return Err(format!("the name of {shown} has a `\\`")),
                Some(_) if kind.is_dir() => list(root, &path, out)?,
                Some(_) if kind.is_file() => out.push(path),
                Some(_) if kind.is_symlink() => return Err(format!("{shown} is a symbolic link, and {ONLY}")),
                Some(_) => return Err(format!("{shown} is not a regular file, and {ONLY}")),
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    list(dir, dir, &mut files)?;
    // folder by folder, which is not the order of the texts
    files.sort();
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    for file in files {
        let fail = |e: std::io::Error| format!("{}: {e}", file.display());
        // only on Windows is there something to replace: no name has a `\`
        let name = file.strip_prefix(dir).expect("a file of the folder").to_string_lossy().replace('\\', "/");
        let mut content = std::fs::File::open(&file).map_err(fail)?;
        let mut left = content.metadata().map_err(fail)?.len();
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(left.to_le_bytes());
        each(Piece::File(&name))?;
        loop {
            let read = match content.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(fail(e)),
            };
            // the length was summed before the content
            left = left.checked_sub(read as u64).ok_or_else(|| format!("{} changed while it was being read", file.display()))?;
            hash.update(&buffer[..read]);
            each(Piece::Bytes(&buffer[..read]))?;
        }
        if left != 0 {
            return Err(format!("{} changed while it was being read", file.display()));
        }
    }
    Ok(format!("sha256-{}", hex(hash)))
}

/// The checksum of a folder that is a package.
fn integrity(dir: &Path) -> Result<String, String> {
    checksum(dir, &mut |_| Ok(()))
}

/// Why a package of the lock cannot be used. `fogu audit` and every compilation ask `inspect`, and say the same.
enum Problem {
    /// Its folder has what a package cannot have, or cannot be read.
    Unusable(String),
    /// The lock has no checksum for it.
    Unlocked,
    /// What the lock has as its checksum is not one.
    NotASum,
    /// Its files are not those of the lock: this is their checksum, and the files that the system may have
    /// written there by itself (`.DS_Store`, `._*`, `Thumbs.db`, `desktop.ini`).
    Changed(String, Vec<String>),
}

/// Where a package of a lock is, which says how it is repaired.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// In the store, for the lock of a project.
    Store,
    /// In the store, for the lock of the user (`-g`).
    Global,
    /// A copy that a project has in its `fogu_modules/`.
    Copy,
}

/// How much of the code of one package is kept in memory when it is verified. A file beyond this is read again
/// when the compiler asks for it, with the whole package, so that it is still a file of the lock.
const KEPT: u64 = 64 << 20;

/// The files of a package as they were when their checksum was that of the lock. The compiler reads the code
/// from here and not from the folder: what is compiled is what was summed, also if somebody writes in the store
/// between the two.
pub struct Snapshot {
    /// The folder, without links in its path.
    root: PathBuf,
    /// The checksum that the files had when they were read.
    expected: String,
    /// Every file by its name with `/`; the content of the code (`.fg`) and of `fogu.json`, up to `KEPT`.
    files: BTreeMap<String, Option<Arc<Vec<u8>>>>,
    /// The other files that the compiler asked for.
    late: Mutex<BTreeMap<String, Arc<Vec<u8>>>>,
}

impl Snapshot {
    fn name(&self, file: &Path) -> Option<String> {
        let inside = file.strip_prefix(&self.root).ok()?;
        let parts: Option<Vec<&str>> = inside.components().map(|c| c.as_os_str().to_str()).collect();
        Some(parts?.join("/"))
    }

    fn bytes(&self, name: &str) -> Result<Arc<Vec<u8>>, String> {
        match self.files.get(name) {
            None => Err("there is no such file in the package".into()),
            Some(Some(content)) => Ok(content.clone()),
            Some(None) => {
                let mut late = self.late.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(content) = late.get(name) {
                    return Ok(content.clone());
                }
                // the whole package again, with this file kept: it is of the lock if the checksum still is
                let (mut content, mut wanted) = (Vec::new(), false);
                let now = checksum(&self.root, &mut |piece| {
                    match piece {
                        Piece::File(file) => wanted = file == name,
                        Piece::Bytes(bytes) if wanted => content.extend_from_slice(bytes),
                        Piece::Bytes(_) => {}
                    }
                    Ok(())
                })?;
                if now != self.expected {
                    return Err(format!("the package changed while it was being compiled: its checksum was {} and is now {now}", self.expected));
                }
                let content = Arc::new(content);
                late.insert(name.to_string(), content.clone());
                Ok(content)
            }
        }
    }
}

impl crate::frontend::modules::Files for Snapshot {
    fn has(&self, name: &str) -> bool {
        self.files.contains_key(name)
    }

    fn read(&self, name: &str) -> Result<String, String> {
        String::from_utf8(self.bytes(name)?.to_vec()).map_err(|_| "it is not text (UTF-8)".to_string())
    }

    fn bytes(&self, name: &str) -> Result<Arc<Vec<u8>>, String> {
        Snapshot::bytes(self, name)
    }

    fn names(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }

    fn like(&self, name: &str) -> Option<String> {
        // without capitals and without accents: a letter with its accent is one character, or the letter and
        // then the accent (U+0300 to U+036F), and both are taken out
        let plain = |text: &str| {
            let mut out = String::new();
            for c in text.chars() {
                match c {
                    '\u{300}'..='\u{36f}' => _ = out.pop(),
                    c if c.is_ascii() => out.push(c.to_ascii_lowercase()),
                    _ => {}
                }
            }
            out
        };
        let wanted = plain(name);
        self.files.keys().find(|other| other.as_str() != name && plain(other) == wanted).cloned()
    }
}

impl project::Files for Snapshot {
    fn is_file(&self, file: &Path) -> bool {
        self.name(file).is_some_and(|name| self.files.contains_key(&name))
    }

    fn text(&self, file: &Path) -> Result<String, String> {
        let name = self.name(file).ok_or("it is not a file of the package")?;
        crate::frontend::modules::Files::read(self, &name)
    }
}

/// Reads a package of the lock once, and says whether it is the one of the lock (`expected`).
fn inspect(folder: &Path, expected: &str) -> Result<Snapshot, Problem> {
    inspect_keeping(folder, expected, KEPT)
}

fn inspect_keeping(folder: &Path, expected: &str, limit: u64) -> Result<Snapshot, Problem> {
    if expected.is_empty() {
        return Err(Problem::Unlocked);
    }
    if !is_sum(expected) {
        return Err(Problem::NotASum);
    }
    let files = read_keeping(folder, limit).map_err(Problem::Unusable)?;
    if files.expected != expected {
        let system = |name: &&String| {
            let last = name.rsplit('/').next().unwrap_or(name);
            [".DS_Store", "Thumbs.db", "desktop.ini"].contains(&last) || last.starts_with("._")
        };
        let strays = files.files.keys().filter(system).cloned().collect();
        return Err(Problem::Changed(files.expected, strays));
    }
    Ok(files)
}

/// Reads a folder once: its files as they were when they were summed, with their checksum (`expected`). Who
/// compares that checksum with one that is trusted has, in the same value, the files that it is of: nothing
/// has to be read again from the folder, where it may be different by then.
fn read(folder: &Path) -> Result<Snapshot, String> {
    read_keeping(folder, KEPT)
}

fn read_keeping(folder: &Path, limit: u64) -> Result<Snapshot, String> {
    let root = super::canonicalize(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut files: BTreeMap<String, Option<Arc<Vec<u8>>>> = BTreeMap::new();
    let mut current: Option<(String, Vec<u8>)> = None;
    let mut kept = 0u64;
    let now = checksum(&root, &mut |piece| {
        match piece {
            Piece::File(name) => {
                if let Some((name, content)) = current.take() {
                    files.insert(name, Some(Arc::new(content)));
                }
                let last = name.rsplit('/').next().unwrap_or(name);
                if name.ends_with(".fg") || last == MANIFEST {
                    current = Some((name.to_string(), Vec::new()));
                } else {
                    files.insert(name.to_string(), None);
                }
            }
            Piece::Bytes(bytes) => {
                let fits = kept + bytes.len() as u64 <= limit;
                match current.take() {
                    Some((name, mut content)) if fits => {
                        kept += bytes.len() as u64;
                        content.extend_from_slice(bytes);
                        current = Some((name, content));
                    }
                    // too much to keep: it is read again if the compiler asks for it
                    Some((name, content)) => {
                        kept -= content.len() as u64;
                        files.insert(name, None);
                    }
                    None => {}
                }
            }
        }
        Ok(())
    })?;
    if let Some((name, content)) = current.take() {
        files.insert(name, Some(Arc::new(content)));
    }
    Ok(Snapshot { root, expected: now, files, late: Mutex::new(BTreeMap::new()) })
}

/// What a compilation says of a package that it refuses, and how to repair it without believing the store.
fn refusal(name: &str, folder: &Path, expected: &str, problem: &Problem, place: Place) -> String {
    let shown = folder.display();
    let install = if place == Place::Global { "fogu install -g" } else { "fogu install" };
    match problem {
        Problem::Unlocked => format!(
            "package '{name}' cannot be verified: {LOCK} has no checksum for it\n  run '{install}': it gets the package again from its source, and writes the checksum of what the source gives"
        ),
        Problem::NotASum => format!(
            "package '{name}' cannot be verified: what {LOCK} has as its checksum is not one (`sha256-` and 64 digits, the letters in lower case): {expected}\n  restore {LOCK}, or delete it and run '{install}', which believes the sources again"
        ),
        Problem::Unusable(what) if place == Place::Copy => format!(
            "package '{name}' cannot be used: {what}\n  in {shown}, the copy that the project has of it\n  to use the package of {LOCK}: delete that folder\n  to keep what the copy has: 'fogu add {name}@link:./{MODULES}/{name}' in the folder of the project; it is then a folder of the project, which is not verified"
        ),
        Problem::Unusable(what) => format!(
            "package '{name}' cannot be used: {what}\n  in {shown}\n  if that was put there after the package was installed: delete this folder and run '{install}'\n  if the package itself has it, '{install}' refuses it too: it has to change at its source"
        ),
        Problem::Changed(now, strays) => {
            // the files that the system writes in the folders that somebody opens: they are named, not accepted
            let strays = match &strays[..] {
                [] => String::new(),
                [one] => format!("\n  the folder has '{one}', which the system may have written: delete that file"),
                many => format!("\n  the folder has '{}', which the system may have written: delete those files", many.join("', '")),
            };
            if place == Place::Copy {
                format!(
                    "package '{name}' is not what {LOCK} says: the copy that the project has of it has other files\n  {LOCK}: {expected}\n  {shown}: {now}{strays}\n  to use the package of {LOCK}: delete {shown}\n  to keep what the copy has: 'fogu add {name}@link:./{MODULES}/{name}' in the folder of the project; it is then a folder of the project, which is not verified"
                )
            } else {
                format!(
                    "package '{name}' is not what {LOCK} says: its files changed after it was installed\n  {LOCK}: {expected}\n  {shown}: {now}{strays}\n  to repair: delete {shown} and run '{install}', which gets the package again and compares it with {LOCK}\n  (if it is {LOCK} that changed, restore it)"
                )
            }
        }
    }
}

/// The packages that this process has verified. It is the memory of one process and no file: `fogu test`, which
/// compiles many files, reads each package once, and nobody else can write here.
static VERIFIED: Mutex<Vec<Arc<Snapshot>>> = Mutex::new(Vec::new());

/// The files of a package of the lock, or why it is refused. Every command that compiles the code of a package
/// comes here first, and compiles what comes from here.
///
/// The files are read and summed in every process that uses them. Their dates and sizes prove nothing, because
/// who changes a file can keep both; and a note in the disk that a folder was already verified would be one
/// more file that who writes in the store can write.
fn verified(name: &str, folder: &Path, expected: &str, place: Place) -> Result<Arc<Snapshot>, String> {
    let all = || VERIFIED.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(root) = super::canonicalize(folder) {
        if let Some(known) = all().iter().find(|s| s.root == root && s.expected == expected) {
            return Ok(known.clone());
        }
    }
    let snapshot = Arc::new(inspect(folder, expected).map_err(|problem| refusal(name, folder, expected, &problem, place))?);
    all().push(snapshot.clone());
    Ok(snapshot)
}

/// For the compiler: the verified files of the package that has `file`, when this process has verified it.
/// `fogu <package>/<file.fg>` starts in a file of the store.
pub fn snapshot_of(file: &Path) -> Option<(PathBuf, Arc<dyn crate::frontend::modules::Files>)> {
    let all = VERIFIED.lock().unwrap_or_else(|e| e.into_inner());
    let found = all.iter().find(|s| file.starts_with(&s.root))?;
    Some((found.root.clone(), found.clone() as Arc<dyn crate::frontend::modules::Files>))
}

/// The folder of the store that has `file`, a path without links.
pub fn store_folder(file: &Path) -> Option<PathBuf> {
    let store = super::canonicalize(&home().ok()?.join(MODULES)).ok()?;
    let inside = file.strip_prefix(&store).ok()?;
    Some(store.join(inside.components().next()?))
}

/// The copy of a package that a project has in its `fogu_modules/`, with exactly this name: where capitals do
/// not count in the names of files, `Greet` would also open the folder of `greet`.
fn own_copy(root: &Path, name: &str) -> Option<PathBuf> {
    let mut folder = root.join(MODULES);
    for part in name.split('/') {
        let listed = std::fs::read_dir(&folder).ok()?.flatten().any(|e| e.file_name() == part);
        if !listed {
            return None;
        }
        folder.push(part);
    }
    Some(folder).filter(|f| f.is_dir())
}

impl Locked {
    /// The folder to compile from, and its verified files: the copy that the project has in `fogu_modules/`, or
    /// the store. A `link:` is a folder of the user, with no checksum, and is read from the disk.
    fn usable(&self, root: &Path, name: &str) -> Result<(PathBuf, Option<Arc<Snapshot>>), String> {
        let global = home().is_ok_and(|home| home == root);
        let (folder, place) = match own_copy(root, name) {
            Some(own) => (own, Place::Copy),
            None => (self.folder(name)?, if global { Place::Global } else { Place::Store }),
        };
        if !folder.is_dir() {
            return Err(format!("package '{name}' is not installed: run 'fogu install{}'", if global { " -g" } else { "" }));
        }
        if self.commit == LINKED {
            return Ok((folder, None));
        }
        let files = verified(name, &folder, &self.integrity, place)?;
        Ok((files.root.clone(), Some(files)))
    }
}

/// Puts the package in the store. With `pinned`, exactly that version. `before`: what the lock had for this
/// name, also when another version is asked for. `base`: where the local paths begin.
///
/// The store is never believed by itself. A folder that is already there is used if a checksum of the lock says
/// what it has to be; without one, the package comes again from its source, and what the store has must be the
/// same. And a checksum of the lock is never replaced by another one for the same commit.
///
/// It also returns the files that were read for that checksum (none for a `link:`, a folder of the user that
/// has no checksum). Whatever else the command needs of the package, such as what it depends on, it takes from
/// them and never from the folder: somebody may write there after the checksum was computed.
fn fetch(name: &str, spec: &str, base: &Path, pinned: Option<&Locked>, before: Option<&Locked>) -> Result<(Locked, Option<Arc<Snapshot>>), String> {
    let source = Source::parse(spec)?;
    let local = |path: &str| {
        let path = base.join(path);
        super::canonicalize(&path).map_err(|e| format!("'{name}': {}: {e}", path.display()))
    };
    let mut new = Locked { spec: spec.to_string(), ..Locked::default() };
    if let Source::Link { path } = &source {
        let folder = local(path)?;
        if !folder.is_dir() {
            return Err(format!("'{name}': `link:` needs a folder, and {} is not one", folder.display()));
        }
        (new.resolved, new.commit) = (folder.display().to_string(), LINKED.to_string());
        return Ok((new, None));
    }
    if let Some(l) = [pinned, before].into_iter().flatten().find(|l| !l.integrity.is_empty() && !is_sum(&l.integrity)) {
        return Err(format!(
            "'{name}': what {LOCK} has as its checksum is not one (`sha256-` and 64 digits, the letters in lower case): {}\n  restore {LOCK}, or delete it and run 'fogu install', which believes the sources again",
            l.integrity
        ));
    }
    let tmp = Temporary::new()?;
    // the checksum that the lock has for the files of a commit
    let known = |commit: &str| {
        let locked = [pinned, before].into_iter().flatten().find(|l| l.commit == commit && !l.integrity.is_empty());
        locked.map(|l| l.integrity.clone())
    };
    // what the source gave now, read once: the files and their checksum; only what is a package has one
    let arrived = |folder: PathBuf| match read(&folder) {
        Ok(files) => Ok(Some((folder, files))),
        Err(e) => Err(format!("'{name}' cannot be installed: {e}")),
    };
    if let Some(l) = pinned {
        (new.commit, new.version) = (l.commit.clone(), l.version.clone());
    }
    let stored = |new: &Locked| Ok::<bool, String>(!new.commit.is_empty() && known(&new.commit).is_some() && new.folder(name)?.is_dir());
    let fresh = match &source {
        // a folder is always compared with its copy: it may have changed
        Source::Copy { path } => {
            let from = local(path)?;
            new.resolved = from.display().to_string();
            let files = if from.is_dir() {
                copy(&from, &tmp.0.join("files")).map(|_| tmp.0.join("files"))?
            } else if is_archive(&new.resolved) {
                unpack(&from, &tmp.0)?
            } else {
                return Err(format!("'{name}': {} is neither a folder nor a .tar.gz file", from.display()));
            };
            let (folder, files) = arrived(files)?.expect("it has a checksum");
            let sum = files.expected.clone();
            let commit = sum.trim_start_matches("sha256-").to_string();
            // an entry without a checksum still has it as its commit
            if pinned.is_some_and(|l| if l.integrity.is_empty() { l.commit != commit } else { l.integrity != sum }) {
                return Err(format!("the local package '{name}' changed since it was installed: run 'fogu update {name}' to use what it has now ({})", from.display()));
            }
            new.commit = commit;
            Some((folder, files))
        }
        Source::Git { url, version } => {
            new.resolved = url.clone();
            let mut commit = pinned.map(|l| l.commit.clone());
            if commit.is_none() {
                (commit, new.version) = resolve(url, version)?;
            }
            new.commit = commit.clone().unwrap_or_default();
            if stored(&new)? {
                None
            } else {
                new.commit = clone(url, version, commit, &tmp.0)?;
                arrived(tmp.0.clone())?
            }
        }
        Source::Archive { url } => {
            new.resolved = url.clone();
            if stored(&new)? {
                None
            } else {
                let file = tmp.0.join("package.tar.gz");
                download(url, &file)?;
                let mut hash = Sha256::new();
                hash.update(std::fs::read(&file).map_err(|e| e.to_string())?);
                let commit = hex(hash);
                if pinned.is_some_and(|l| l.commit != commit) {
                    return Err(format!("'{name}' is not what {LOCK} says: the archive {url} changed"));
                }
                new.commit = commit;
                arrived(unpack(&file, &tmp.0)?)?
            }
        }
        Source::Link { .. } => unreachable!("it returned above"),
    };
    let folder = new.folder(name)?;
    let expected = known(&new.commit);
    // the checksum of the files that are in the store, if they are a package
    let there = || integrity(&folder).unwrap_or_else(|e| format!("no package ({e})"));
    let files = match fresh {
        Some((arrived, files)) => {
            let sum = &files.expected;
            if let Some(expected) = expected.filter(|e| e != sum) {
                return Err(format!(
                    "'{name}' is not what {LOCK} says: {} gives other files now\n  {LOCK}: {expected}\n  now: {sum}\n  the checksum of {LOCK} is not replaced for the same commit: restore {LOCK}, or 'fogu remove {name}' and add it again to take what the source gives",
                    new.resolved
                ));
            }
            if folder.is_dir() {
                // it was there before, and nothing said what it had to be
                let there = there();
                if there != *sum {
                    return Err(format!(
                        "'{name}': the store has other files than {} gives, or was changed in the store: delete {} and run the command again\n  from the source: {sum}\n  in the store: {there}",
                        new.resolved,
                        folder.display()
                    ));
                }
            } else {
                std::fs::create_dir_all(folder.parent().expect("the store")).map_err(|e| format!("{}: {e}", folder.display()))?;
                // another `fogu` may have put it there meanwhile: the files have to be the same
                if let Err(e) = std::fs::rename(&arrived, &folder) {
                    if !folder.is_dir() || there() != *sum {
                        return Err(format!("{}: {e}", folder.display()));
                    }
                }
            }
            // what the source gave is what is used; the store has the same files, and every compilation asks it again
            files
        }
        None => {
            let expected = expected.expect("the store is used with a checksum");
            let changed = |there: &str| {
                format!(
                    "'{name}' is not what {LOCK} says, or was changed in the store: delete {} and run 'fogu install', which gets the package again and compares it with {LOCK}\n  {LOCK}: {expected}\n  in the store: {there}",
                    folder.display()
                )
            };
            // read once: the files that have the checksum of the lock are the ones that are used
            let files = read(&folder).map_err(|e| changed(&format!("no package ({e})")))?;
            if files.expected != expected {
                return Err(changed(&files.expected));
            }
            files
        }
    };
    new.integrity = files.expected.clone();
    if pinned.is_some_and(|l| l.integrity.is_empty()) {
        // nothing said what the files had to be: the source is believed, as the first time
        eprintln!("warning: {LOCK} had no checksum for '{name}': it now has that of what {} gave ({})", new.resolved, new.integrity);
    }
    // the names of the files are those of the store from now on
    let root = super::canonicalize(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    Ok((new, Some(Arc::new(Snapshot { root, ..files }))))
}

struct Pending {
    name: String,
    spec: String,
    /// Where its local paths begin: the folder of the project or of the local package that asks for it. A
    /// package that was downloaded has none.
    base: Option<PathBuf>,
    /// The package that asks for it; `None` is the project.
    by: Option<String>,
}

/// Installs `dependencies` and what they need. `renew` says which packages leave the version of `old`.
fn install_all(root: &Path, dependencies: &BTreeMap<String, String>, old: &Lock, frozen: bool, renew: &dyn Fn(&str) -> bool) -> Result<Lock, String> {
    // breadth first: what the project asks for comes before what its packages ask for
    let mut queue: VecDeque<Pending> =
        dependencies.iter().map(|(name, spec)| Pending { name: name.clone(), spec: spec.clone(), base: Some(root.to_path_buf()), by: None }).collect();
    let mut lock = Lock::new();
    while let Some(Pending { name, spec, base, by }) = queue.pop_front() {
        let context = |e: String| match &by {
            Some(by) => format!("{e}\n  (a dependency of '{by}')"),
            None => e,
        };
        if !project::is_package_name(&name) {
            return Err(context(format!("invalid package name '{name}'")));
        }
        let source = Source::parse(&spec).map_err(context)?;
        let Some(base) = base.or(if source.is_local() { None } else { Some(root.to_path_buf()) }) else {
            return Err(context(format!("'{name}' comes from a local folder ({spec}), which the package does not bring with it")));
        };
        if let Some(chosen) = lock.get(&name) {
            // the same folder may be written in two ways
            let same = match &source {
                Source::Copy { path } | Source::Link { path } => super::canonicalize(&base.join(path)).is_ok_and(|p| p.display().to_string() == chosen.resolved),
                _ => chosen.spec == spec,
            };
            if !same {
                eprintln!("warning: '{}' asks for {name} from {spec}; {} is used", by.unwrap_or_default(), chosen.spec);
            }
            continue;
        }
        let pinned = old.get(&name).filter(|l| l.spec == spec && !renew(&name));
        if frozen && pinned.is_none() {
            return Err(format!("{LOCK} is out of date: '{name}' ({spec}) is not in it"));
        }
        if frozen && pinned.is_some_and(|l| l.integrity.is_empty() && l.commit != LINKED) {
            // it would have to be written, and `--frozen` writes nothing
            return Err(format!("{LOCK} has no checksum for '{name}': run 'fogu install' without --frozen, which gets the package from its source and writes its checksum; then keep that {LOCK}"));
        }
        let (mut locked, files) = fetch(&name, &spec, &base, pinned, old.get(&name)).map_err(context)?;
        #[cfg(test)]
        tests::after_fetch(&name, &locked);
        // `fogu.json` is the one of the checksum: what `fetch` read, not what the folder has by now
        let package = match &files {
            Some(files) => project::read_package_from(&files.root, &name, &**files),
            None => project::read_package(&locked.folder(&name)?, &name),
        };
        let package = package.map_err(context)?;
        // the same files say the same: the lock was changed, and what it says of this package is not believed
        let before = old.get(&name).filter(|l| l.commit == locked.commit && l.integrity == locked.integrity && !l.integrity.is_empty());
        if let Some(before) = before.filter(|l| !l.dependencies.is_empty() && l.dependencies != package.dependencies) {
            let list = |all: &BTreeMap<String, String>| if all.is_empty() { "nothing".to_string() } else { all.iter().map(|(name, spec)| format!("{name} ({spec})")).collect::<Vec<_>>().join(", ") };
            return Err(context(format!(
                "'{name}': {LOCK} says that it depends on {}, and its {MANIFEST}, which has the checksum of {LOCK}, on {}\n  {LOCK} was changed: restore it, or delete it and run 'fogu install', which believes the sources again",
                list(&before.dependencies),
                list(&package.dependencies)
            )));
        }
        if locked.version.is_empty() {
            locked.version = package.version;
        }
        // the paths of a local package begin in its own folder, not in the copy
        let base = source.is_local().then(|| PathBuf::from(&locked.resolved)).filter(|p| p.is_dir());
        for (dependency, wanted) in &package.dependencies {
            queue.push_back(Pending { name: dependency.clone(), spec: wanted.clone(), base: base.clone(), by: Some(name.clone()) });
        }
        locked.dependencies = package.dependencies;
        lock.insert(name, locked);
    }
    if frozen && !same_packages(&lock, old) {
        return Err(format!("{LOCK} is out of date: run 'fogu install' without --frozen"));
    }
    Ok(lock)
}

/// In another machine, a copied folder is in another place.
fn same_packages(a: &Lock, b: &Lock) -> bool {
    let place = |l: &Locked| if matches!(Source::parse(&l.spec), Ok(Source::Copy { .. })) { String::new() } else { l.resolved.clone() };
    let bare = |lock: &Lock| lock.iter().map(|(name, l)| (name.clone(), Locked { resolved: place(l), ..l.clone() })).collect::<Lock>();
    bare(a) == bare(b)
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

/// What the commands change: the project of this folder, or with `-g` the packages of the user, for the files
/// that are in no project.
struct Open {
    root: PathBuf,
    manifest: Json,
    dependencies: BTreeMap<String, String>,
    name: String,
}

/// Takes `-g` out of the arguments.
fn open(args: &[String], creates: bool) -> Result<(Open, Vec<String>), String> {
    let (flags, rest): (Vec<String>, Vec<String>) = args.iter().cloned().partition(|a| a == "-g" || a == "--global");
    let root = if flags.is_empty() {
        let here = std::env::current_dir().map_err(|e| e.to_string())?;
        project::find(&here)?.ok_or(format!("this is not a project (no {MANIFEST}): run 'fogu init' first, or use -g"))?.root
    } else {
        home()?
    };
    let manifest = match project::read_manifest(&root)? {
        Some(manifest) => manifest,
        None if creates => project::new_manifest("global", "main.fg"),
        None => return Err("there are no global packages: 'fogu add -g <source>' adds one".into()),
    };
    let p = project::read(&root)?.unwrap_or_default();
    Ok((Open { root, manifest, dependencies: p.dependencies, name: p.name }, rest))
}

/// Where the files of a package are, and whose they are.
pub(super) struct Installed {
    pub name: String,
    pub folder: PathBuf,
    /// Of somebody else: from git or an archive.
    pub downloaded: bool,
    /// Its folder is a copy: nothing is written there, and it does not see the files around the original.
    pub stored: bool,
    /// The checksum of `fogu.lock`.
    integrity: String,
    place: Place,
}

/// The packages whose copies were verified by this process, for their native code.
static COPIED: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

impl Installed {
    /// `fogu.json` of the package, if it is installed and has one: of a package of the store, the one of the
    /// files that were verified against the lock, so that also what says whether there is native code to build
    /// comes from them. A `link:` is a folder of the user, read as it is.
    pub fn manifest(&self) -> Result<Option<Project>, String> {
        if !self.stored {
            return project::read(&self.folder);
        }
        if !self.folder.is_dir() {
            return Ok(None);
        }
        let files = verified(&self.name, &self.folder, &self.integrity, self.place)?;
        project::read_from(&files.root, &*files)
    }

    /// What tells one build of the native code of this package from another: its checksum in the lock and what
    /// compiles it. It is part of the name of the folder where the objects are kept.
    pub fn key(&self, compiler: &str) -> String {
        let mut hash = Sha256::new();
        for part in [self.integrity.as_str(), compiler, super::cli::VERSION] {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        hex(hash)[..16].to_string()
    }

    /// For the native code of a package of the store: a copy of its files in `into`, a folder of the project,
    /// made of the same bytes that were summed and found to be those of the lock. The compilers of C, Rust, Zig
    /// and Go read the copy, so who writes in the store changes nothing of what is built; and the copy is summed
    /// again before each use. `locate` only sees the packages that the code imports, and this one may be none.
    pub fn private_copy(&self, into: &Path) -> Result<PathBuf, String> {
        let copy = into.join(".package");
        let known = (copy.clone(), self.integrity.clone());
        let all = || COPIED.lock().unwrap_or_else(|e| e.into_inner());
        if all().contains(&known) {
            return Ok(copy);
        }
        // the store is what every compilation verifies, also when the copy is already there
        verified(&self.name, &self.folder, &self.integrity, self.place)?;
        let same = |folder: &Path| integrity(folder).is_ok_and(|sum| sum == self.integrity);
        if !same(&copy) {
            // made whole under another name, and then given its name: a copy that has its name is complete, and
            // nothing here deletes one that is. Another `fogu` may be doing the same at the same time
            let beside = |kind: &str| into.with_file_name(format!("{}.{}.{kind}", into.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
            let new = beside("new");
            let _ = std::fs::remove_dir_all(&new);
            let made = self.copy_to(&new).and_then(|_| {
                if copy.is_dir() && !same(&copy) {
                    // a copy that is not the package any more: what was built from it leaves with it, under
                    // another name first
                    let old = beside("old");
                    let _ = std::fs::remove_dir_all(&old);
                    std::fs::rename(into, &old).map_err(|e| self.cannot(into, e))?;
                    // if another `fogu` had just put a good one there, it goes back and is the one in use
                    if same(&old.join(".package")) && std::fs::rename(&old, into).is_ok() {
                        return Ok(());
                    }
                    let _ = std::fs::remove_dir_all(&old);
                }
                std::fs::create_dir_all(into).map_err(|e| self.cannot(into, e))?;
                match std::fs::rename(&new, &copy) {
                    Ok(()) => Ok(()),
                    // the one of another `fogu` is there, and it is the package
                    Err(_) if same(&copy) => Ok(()),
                    Err(e) => Err(self.cannot(&copy, e)),
                }
            });
            let _ = std::fs::remove_dir_all(&new);
            made?;
        }
        all().push(known);
        Ok(copy)
    }

    /// The copy could not be written: a problem of the folder of the project, not of the package nor of the
    /// store, of which this says nothing.
    fn cannot(&self, path: &Path, e: std::io::Error) -> String {
        format!("cannot write {}: {e}\n  (the copy of the package '{}' from which its native code is built, in the build folder of the project)", path.display(), self.name)
    }

    /// Writes the files in `to` while they are summed.
    fn copy_to(&self, to: &Path) -> Result<(), String> {
        use std::io::Write;
        let refuse = |problem: Problem| refusal(&self.name, &self.folder, &self.integrity, &problem, self.place);
        let mut out: Option<(PathBuf, std::fs::File)> = None;
        // what could not be written, which is not a problem of what is read
        let mut unwritten: Option<String> = None;
        let now = checksum(&self.folder, &mut |piece| {
            let written = match piece {
                Piece::File(name) => {
                    let file = to.join(name);
                    let made = std::fs::create_dir_all(file.parent().unwrap_or(to)).and_then(|_| std::fs::File::create(&file));
                    // a script that the build of the package runs can still run. Who may run a file is not in
                    // the checksum; what the file has is
                    #[cfg(unix)]
                    let made = made.and_then(|made| {
                        use std::os::unix::fs::PermissionsExt;
                        if std::fs::metadata(self.folder.join(name)).is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
                            made.set_permissions(std::fs::Permissions::from_mode(0o755))?;
                        }
                        Ok(made)
                    });
                    match made {
                        Ok(made) => Ok(out = Some((file, made))),
                        Err(e) => Err(self.cannot(&file, e)),
                    }
                }
                Piece::Bytes(bytes) => {
                    let (file, out) = out.as_mut().expect("the name comes first");
                    out.write_all(bytes).map_err(|e| self.cannot(file, e))
                }
            };
            written.map_err(|e| {
                unwritten = Some(e);
                String::new()
            })
        });
        drop(out);
        if let Some(e) = unwritten {
            return Err(e);
        }
        let now = now.map_err(|e| refuse(Problem::Unusable(e)))?;
        if now != self.integrity {
            return Err(refuse(Problem::Changed(now, Vec::new())));
        }
        // a package may have no files in its folders, and the folder has to exist
        std::fs::create_dir_all(to).map_err(|e| self.cannot(to, e))
    }
}

/// The packages of `fogu.lock`.
pub(super) fn installed(p: &Project) -> Result<Vec<Installed>, String> {
    let package = |(name, l): (String, Locked)| {
        let downloaded = !Source::parse(&l.spec)?.is_local();
        let (folder, place) = match own_copy(&p.root, &name) {
            Some(own) => (own, Place::Copy),
            None => (l.folder(&name)?, Place::Store),
        };
        Ok(Installed { name, folder, downloaded, stored: l.commit != LINKED, integrity: l.integrity, place })
    };
    read_lock(&p.root)?.into_iter().map(package).collect()
}

fn describe(name: &str, l: &Locked) -> String {
    let version = if l.version.is_empty() { String::new() } else { format!("@{}", l.version) };
    format!("{name}{version} ({})  {}", l.commit.get(..8).unwrap_or(&l.commit), l.spec)
}

/// Shows what is different from before.
fn report(old: &Lock, new: &Lock) {
    for (name, l) in new.iter().filter(|(name, l)| old.get(*name) != Some(*l)) {
        println!("{} {}", if old.contains_key(name) { "~" } else { "+" }, describe(name, l));
    }
    for (name, l) in old.iter().filter(|(name, _)| !new.contains_key(*name)) {
        println!("- {}", describe(name, l));
    }
    if old == new {
        println!("{} package(s), nothing changed", new.len());
    }
}

/// Writes the new manifest and the new lock, after everything went well.
fn save(p: &Open, changed: bool, old: &Lock, new: &Lock) -> Result<(), String> {
    if changed {
        let file = p.root.join(MANIFEST);
        std::fs::create_dir_all(&p.root).and_then(|_| super::replace_file(&file, p.manifest.pretty().as_bytes())).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    if old != new {
        write_lock(&p.root, new)?;
    }
    report(old, new);
    Ok(())
}

/// `fogu add [-g] <source>...`, also `fogu get`.
pub fn add(args: &[String]) -> Result<(), String> {
    if args.iter().all(|a| a.starts_with('-')) || args.iter().any(|a| a.starts_with('-') && a != "-g" && a != "--global") {
        return Err("usage: fogu add [-g] <name[@version] | user/repo[@version] | git URL | archive URL | ./folder>...".into());
    }
    let (mut p, args) = open(args, true)?;
    let here = std::env::current_dir().and_then(std::path::absolute).map_err(|e| e.to_string())?;
    let inside = here.strip_prefix(&p.root).map(|i| i.to_string_lossy().replace('\\', "/"));
    let mut names = Vec::new();
    for arg in &args {
        let (alias, text) = requested(arg);
        let source = match of_server(&text) {
            Some((name, version)) => published(name, version)?,
            None => Source::parse(&text)?,
        };
        let name = match (alias, of_server(&text)) {
            (Some(name), _) | (None, Some((name, _))) => name.to_string(),
            _ => own_name(&source).to_string(),
        };
        if !project::is_package_name(&name) {
            return Err(format!("'{name}' cannot be a package name: choose one with 'fogu add name@{arg}'"));
        }
        if name == p.name {
            return Err(format!("'{name}' is the name of this project: choose another with 'fogu add name@{arg}'"));
        }
        // fogu.json has paths relative to its folder, and the command to the current one
        let spec = source.moved(|path| match &inside {
            _ if path.starts_with('/') || is_drive(path) => path.to_string(),
            Ok(inside) => relative(inside, &path.replace('\\', "/")),
            Err(_) => here.join(path).display().to_string(),
        }).text();
        project::set_dependency(&mut p.manifest, &name, Some(&spec));
        p.dependencies.insert(name.clone(), spec);
        names.push(name);
    }
    let old = read_lock(&p.root)?;
    // asking again for a package gets its latest version
    let new = install_all(&p.root, &p.dependencies, &old, false, &|n| names.iter().any(|name| name == n))?;
    save(&p, true, &old, &new)?;
    for name in names {
        let last = name.rsplit('/').next().unwrap_or(&name);
        println!("\n    import * as {} from \"{name}\"", last.replace(['-', '.'], "_"));
    }
    Ok(())
}

pub fn remove(args: &[String]) -> Result<(), String> {
    let (mut p, names) = open(args, false)?;
    if names.is_empty() {
        return Err("usage: fogu remove [-g] <name>...".into());
    }
    for name in &names {
        if p.dependencies.remove(name).is_none() {
            return Err(format!("'{name}' is not in {MANIFEST}"));
        }
        project::set_dependency(&mut p.manifest, name, None);
    }
    let old = read_lock(&p.root)?;
    let new = install_all(&p.root, &p.dependencies, &old, false, &|_| false)?;
    save(&p, true, &old, &new)
}

/// `--frozen` does not change `fogu.lock`: for automatic builds.
pub fn install(args: &[String]) -> Result<(), String> {
    let (p, rest) = open(args, false)?;
    if rest.iter().any(|a| a != "--frozen" && a != "--ci") {
        return Err("usage: fogu install [-g] [--frozen]   (to add a package: fogu add <source>)".into());
    }
    let old = read_lock(&p.root)?;
    let frozen = !rest.is_empty();
    let new = install_all(&p.root, &p.dependencies, &old, frozen, &|_| false)?;
    save(&p, false, &old, if frozen { &old } else { &new })?;
    // a copy that the project has of a package, and that is not the package: every compilation refuses it,
    // and `fogu audit` says it, so this does not end as if all was well
    for (name, l) in new.iter().filter(|(_, l)| l.commit != LINKED) {
        if let Some(own) = own_copy(&p.root, name) {
            inspect(&own, &l.integrity).map_err(|problem| refusal(name, &own, &l.integrity, &problem, Place::Copy))?;
        }
    }
    Ok(())
}

/// Moves to the latest versions that `fogu.json` allows.
pub fn update(args: &[String]) -> Result<(), String> {
    let (p, names) = open(args, false)?;
    let old = read_lock(&p.root)?;
    if let Some(name) = names.iter().find(|n| !old.contains_key(*n)) {
        return Err(format!("'{name}' is not installed"));
    }
    let new = install_all(&p.root, &p.dependencies, &old, false, &|n| names.is_empty() || names.iter().any(|name| name == n))?;
    save(&p, false, &old, &new)
}

pub fn list(args: &[String]) -> Result<(), String> {
    let (p, rest) = open(args, false)?;
    if !rest.is_empty() {
        return Err("usage: fogu list [-g]".into());
    }
    let lock = read_lock(&p.root)?;
    for (name, spec) in &p.dependencies {
        match lock.get(name).filter(|l| l.spec == *spec) {
            Some(l) => println!("{}", describe(name, l)),
            None => println!("{name}  {spec}  (not installed: run 'fogu install')"),
        }
    }
    for (name, l) in lock.iter().filter(|(name, _)| !p.dependencies.contains_key(*name)) {
        let by: Vec<_> = lock.iter().filter(|(_, l)| l.dependencies.contains_key(name)).map(|(by, _)| by.as_str()).collect();
        println!("{}  [for {}]", describe(name, l), by.join(", "));
    }
    if p.dependencies.is_empty() {
        println!("no dependencies");
    }
    Ok(())
}

/// Compares what is installed with `fogu.lock`, and shows the license of each package. True if all is well.
pub fn audit(args: &[String]) -> Result<bool, String> {
    let (p, rest) = open(args, false)?;
    let json = rest == ["--json"];
    if !json && !rest.is_empty() {
        return Err("usage: fogu audit [-g] [--json]".into());
    }
    let lock = read_lock(&p.root)?;
    let text = |t: &str| Json::from(t);
    let mut rows = Vec::new();
    for name in p.dependencies.keys().filter(|name| !lock.contains_key(*name)) {
        rows.push((name.clone(), String::new(), None, Some(format!("not in {LOCK}: run 'fogu install'")), object([])));
    }
    for (name, l) in &lock {
        let folder = match own_copy(&p.root, name) {
            Some(own) => own,
            None => l.folder(name)?,
        };
        let linked = l.commit == LINKED;
        // what every compilation would say; the license is that of the files that were verified, and a package
        // that is refused shows none. A `link:` is a folder of the user, read as it is
        let (problem, license) = if !folder.is_dir() {
            (Some("not installed: run 'fogu install'".to_string()), None)
        } else if linked {
            (None, project::read(&folder).ok().flatten().and_then(|p| p.license))
        } else {
            match inspect(&folder, &l.integrity) {
                Ok(files) => (None, project::read_from(&files.root, &files).ok().flatten().and_then(|p| p.license)),
                Err(Problem::Unlocked) => (Some(format!("{LOCK} has no checksum for it: 'fogu install' writes that of what the source gives")), None),
                Err(Problem::NotASum) => (Some(format!("what {LOCK} has as its checksum is not one: {}", l.integrity)), None),
                Err(Problem::Unusable(what)) => (Some(format!("{what} (in {})", folder.display())), None),
                Err(Problem::Changed(now, strays)) => {
                    let strays = if strays.is_empty() { String::new() } else { format!("; the folder has '{}', which the system may have written", strays.join("', '")) };
                    (Some(format!("its files changed: {} in {LOCK}, {now} in {}{strays}", l.integrity, folder.display())), None)
                }
            }
        };
        let more = object([("commit", text(&l.commit)), ("source", text(&l.spec)), ("linked", Json::Bool(linked))]);
        rows.push((name.clone(), l.version.clone(), license, problem, more));
    }
    let problems = rows.iter().filter(|r| r.3.is_some()).count();
    if json {
        let optional = |t: &Option<String>| t.as_deref().map_or(Json::Null, text);
        let packages = rows.iter().map(|(name, version, license, problem, more)| {
            let mut row = object([("name", text(name)), ("version", text(version))]);
            for key in ["commit", "source", "linked"] {
                if let Some(value) = more.get(key) {
                    *row.entry(key) = value.clone();
                }
            }
            *row.entry("license") = optional(license);
            *row.entry("ok") = Json::Bool(problem.is_none());
            *row.entry("problem") = optional(problem);
            row
        });
        // nobody keeps a list of the known vulnerabilities of Fogu packages
        let all = [("packages", Json::List(packages.collect())), ("problems", Json::Number(problems.to_string())), ("ok", Json::Bool(problems == 0)), ("advisories", Json::Null)];
        print!("{}", object(all).pretty());
        return Ok(problems == 0);
    }
    for (name, version, license, problem, _) in &rows {
        let version = if version.is_empty() { String::new() } else { format!("@{version}") };
        match problem {
            None => println!("ok    {name}{version}  {}", license.as_deref().unwrap_or("no license declared")),
            Some(problem) => println!("FAIL  {name}{version}  {problem}"),
        }
    }
    println!("{} package(s), {problems} problem(s); known vulnerabilities are not looked for: there is no list of them", rows.len());
    Ok(problems == 0)
}

/// For the compiler: the package that a file in `dir` imports by name. The first one of: `fogu.lock`, a copy in
/// `fogu_modules/` of the project, a folder `libs/`, the global packages (`-g`). What comes from a lock is
/// verified against it, and is compiled from what was verified (`Locked::usable`); a dependency of `fogu.json`
/// comes from nowhere else.
pub fn locate(dir: &Path, name: &str) -> Result<crate::frontend::modules::Package, String> {
    find(dir, name)?.ok_or_else(|| format!("package '{name}' not found: add it with 'fogu add <source>', or write './{name}' for a file"))
}

/// `None`: nothing has a package with this name.
fn find(dir: &Path, name: &str) -> Result<Option<crate::frontend::modules::Package>, String> {
    use crate::frontend::modules::{Files, Package};
    let dir = std::path::absolute(dir).map_err(|e| e.to_string())?;
    let found = |(folder, files): (PathBuf, Option<Arc<Snapshot>>)| {
        // also `fogu.json` is the one that was verified
        let read = match &files {
            Some(files) => project::read_package_from(&folder, name, &**files),
            None => project::read_package(&folder, name),
        };
        let entry = read.map_err(|e| format!("package '{name}': {e}"))?.entry;
        Ok(Some(Package { root: folder, entry, files: files.map(|f| f as Arc<dyn Files>) }))
    };
    let in_lock = |root: &Path, declared: Option<&String>| {
        let lock = read_lock(root)?;
        let locked = lock.get(name).filter(|l| declared.is_none_or(|spec| l.spec == *spec));
        locked.map(|l| l.usable(root, name)).transpose()
    };
    let project = project::find(&dir)?;
    let declared = project.as_ref().and_then(|p| p.dependencies.get(name));
    if let Some(p) = &project {
        if let Some(package) = in_lock(&p.root, declared)? {
            return found(package);
        }
        if declared.is_some() {
            let lock = p.root.join(LOCK);
            let why = if lock.is_file() { format!("{LOCK} does not have it as {MANIFEST} asks for it") } else { format!("there is no {LOCK}") };
            return Err(format!("package '{name}' is not installed: run 'fogu install'\n  ({why})"));
        }
        // not a dependency, and not in the lock: files of the project, as the rest of its code
        if let Some(own) = own_copy(&p.root, name) {
            return found((own, None));
        }
    }
    let home = home()?;
    if let Some(folder) = library(&dir, &home, name) {
        return found((folder, None));
    }
    in_lock(&home, None)?.map_or(Ok(None), found)
}

/// `libs/<name>`, with a `fogu.json`: in the folders of `FOGU_LIBS`, in the closest `libs` going up, or in `~/.fogu`.
fn library(dir: &Path, home: &Path, name: &str) -> Option<PathBuf> {
    let set = std::env::var_os("FOGU_LIBS").unwrap_or_default();
    let set = std::env::split_paths(&set).filter(|p| !p.as_os_str().is_empty()).collect::<Vec<_>>();
    let near = dir.ancestors().chain([home]).map(|d| d.join("libs"));
    set.into_iter().chain(near).map(|libs| libs.join(name)).find(|folder| folder.join(MANIFEST).is_file())
}

/// `fogu name/file.fg`: a file of an installed package.
pub fn file_of(spec: &str) -> Result<Option<PathBuf>, String> {
    let (name, file) = project::split_package(spec);
    let Some(file) = file.filter(|f| project::is_package_name(name) && !f.split('/').any(|part| part == "..")) else { return Ok(None) };
    // a package that is not what its lock says is an error, not a file that does not exist
    let package = find(Path::new("."), name)?;
    // of a verified package, a file is one that its checksum has: the folder is not asked
    let has = |p: &crate::frontend::modules::Package| match &p.files {
        Some(files) => files.has(&file.replace('\\', "/")),
        None => p.root.join(file).is_file(),
    };
    Ok(package.filter(has).map(|p| p.root.join(file)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        /// The `~/.fogu` of a test: the tests run at the same time, and the environment is one for all.
        pub(super) static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
        /// What a test does right after a package was fetched and verified, where somebody else could write.
        static AFTER_FETCH: RefCell<Option<Box<dyn Fn(&str, &Locked)>>> = const { RefCell::new(None) };
    }

    /// Only in the tests: between the verification of a package and the rest of `install_all`.
    pub(super) fn after_fetch(name: &str, locked: &Locked) {
        AFTER_FETCH.with(|hook| {
            if let Some(hook) = &*hook.borrow() {
                hook(name, locked);
            }
        });
    }

    fn asked(text: &str) -> Result<(String, String), String> {
        let (name, source) = requested(text);
        let source = Source::parse(&source)?;
        Ok((name.unwrap_or(own_name(&source)).to_string(), source.text()))
    }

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
            ("https://github.com/ana/greet.git", "greet", "github:ana/greet"),
            ("https://example.com/x/greet.git", "greet", "https://example.com/x/greet.git"),
            ("https://example.com/x/greet.git@^1.0.0", "greet", "https://example.com/x/greet.git#semver:^1.0.0"),
            ("https://example.com/greet-1.0.tar.gz", "greet-1.0", "https://example.com/greet-1.0.tar.gz"),
            ("git@example.com:ana/greet.git", "greet", "git@example.com:ana/greet.git"),
            ("ssh://git@example.com/ana/greet.git#main", "greet", "ssh://git@example.com/ana/greet.git#main"),
            ("git+file:///x/greet@^1.0.0", "greet", "git+file:///x/greet#semver:^1.0.0"),
            ("./libs/greet", "greet", "file:./libs/greet"),
            ("/abs/greet", "greet", "file:/abs/greet"),
            ("file:///C:/greet", "greet", "file:C:/greet"),
            ("..\\greet.tar.gz", "greet", "file:..\\greet.tar.gz"),
            ("link:../greet", "greet", "link:../greet"),
            ("hi@../greet", "hi", "file:../greet"),
        ] {
            assert_eq!(asked(text), Ok((name.to_string(), source.to_string())), "{text}");
        }
        assert_eq!(of_server("mcu"), Some(("mcu", "latest")));
        assert_eq!(of_server("mcu@v0.1.0"), Some(("mcu", "0.1.0")));
        assert!(["ana/mcu", "./mcu", "mcu@", "mcu@../x", "1x"].iter().all(|t| of_server(t).is_none()));
    }

    #[test]
    fn what_add_refuses() {
        for (text, message) in [
            ("ana/greet#", "invalid branch"),
            ("ana/greet#--upload-pack=x", "invalid branch"),
            ("ana/greet#semver:main", "invalid version range"),
            ("-x/greet", "unknown source"),
            ("github:greet", "expected github:user/repo"),
            ("ext::sh -c x", "invalid character"),
            ("ext::sh@x:y", "invalid character"),
            ("ftp://example.com/greet.git", "unknown source"),
            ("https://token@example.com/greet.git", "credentials"),
            ("ssh://-oProxyCommand=x/greet", "invalid URL"),
            ("-oProxyCommand=x@host:greet", "unknown source"),
            ("https://example.com/greet.tar.gz#v1", "an archive has no versions"),
            ("ana/greet\"", "invalid character"),
            ("./a\nb", "invalid character"),
        ] {
            let e = asked(text).unwrap_err();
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
        let locked = |commit: &str| Locked { spec: "github:a/b".into(), commit: commit.into(), ..Locked::default() };
        assert!(locked("../../../../../../../../etc").folder("b").is_err());
        assert!(locked(&"0".repeat(40)).folder("../b").is_err());
        let folder = locked(&"0".repeat(40)).folder("@a/b").unwrap();
        assert!(folder.ends_with("fogu_modules/@a__b@000000000000"), "{folder:?}");
    }

    /// The numbers are those that Fogu 0.8.9 gives for the same files (`fogu pm hash`).
    #[test]
    fn the_checksum_of_0_8() {
        let dir = std::env::temp_dir().join(format!("fogu-sum-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for (file, text) in [("sub/a.fg", "a\n"), ("sub.fg", "b\n"), ("main.fg", "")] {
            std::fs::write(dir.join(file), text).unwrap();
        }
        let sum = integrity(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(sum.unwrap(), "sha256-2242bd6fb8b569e7ce8e2b4f474ea638e3dd2bf5e2a7e3dd32ba6af7f81e50b7");
    }

    /// A folder with a package, which disappears with the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(tag: &str, files: &[(&str, &str)]) -> Folder {
            let dir = std::env::temp_dir().join(format!("fogu-package-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let folder = Folder(dir);
            files.iter().for_each(|(file, text)| folder.write(file, text));
            folder
        }

        fn write(&self, file: &str, text: &str) {
            let path = self.0.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const FILES: [(&str, &str); 4] = [("fogu.json", "{}"), ("src/lib.fg", "export const a = 1\n"), ("src/more.fg", "export const b = 2\n"), ("data/table.txt", "1 2 3\n")];

    /// What is summed is what the compiler gets, also after the folder changes.
    #[test]
    fn the_files_are_read_once() {
        use crate::frontend::modules::Files;
        let folder = Folder::new("once", &FILES);
        let sum = integrity(&folder.0).unwrap();
        let Ok(files) = inspect(&folder.0, &sum) else { panic!("it is the package of its checksum") };
        assert!(files.has("src/lib.fg") && files.has("data/table.txt") && !files.has("src") && !files.has("lib.fg"));
        // the code is in memory: the folder is not asked again
        folder.write("src/lib.fg", "export const a = 666\n");
        assert_eq!(files.read("src/lib.fg").unwrap(), "export const a = 1\n");
        assert!(project::Files::is_file(&files, &files.root.join("src/more.fg")) && !project::Files::is_file(&files, &folder.0.join("../x.fg")));
        // another file is read when it is asked for, with the whole package: it is refused, because the package is another one now
        let e = files.read("data/table.txt").unwrap_err();
        assert!(e.contains("the package changed while it was being compiled"), "{e}");
        folder.write("src/lib.fg", FILES[1].1);
        assert_eq!(files.read("data/table.txt").unwrap(), "1 2 3\n");
        // and stays: it was a file of the lock when it was read
        folder.write("data/table.txt", "other\n");
        assert_eq!(files.read("data/table.txt").unwrap(), "1 2 3\n");
        assert!(files.read("data/none.txt").is_err());
        // for the message of a file that is not there: one that has the same letters
        assert_eq!((files.like("src/LIB.fg"), files.like("src/lib.fg"), files.like("src/none.fg")), (Some("src/lib.fg".to_string()), None, None));
        // an accent is one character with its letter, or one after it: the folder keeps one of the two
        let (one, two) = ("caf\u{e9}.fg", "cafe\u{301}.fg");
        let accents = Folder::new("accents", &[("fogu.json", "{}"), (one, "")]);
        let files = read(&accents.0).unwrap();
        let kept = if files.has(one) { one } else { two };
        assert_eq!(files.like(if kept == one { two } else { one }).as_deref(), Some(kept));
    }

    /// Beyond what is kept, the code is read as the other files are: never without its checksum.
    #[test]
    fn the_code_that_is_not_kept() {
        use crate::frontend::modules::Files;
        let folder = Folder::new("kept", &FILES);
        let sum = integrity(&folder.0).unwrap();
        // room for `fogu.json` and for the first file of code
        let Ok(files) = inspect_keeping(&folder.0, &sum, 22) else { panic!("it is the package of its checksum") };
        let kept = |name: &str| files.files[name].is_some();
        assert!(kept("fogu.json") && kept("src/lib.fg") && !kept("src/more.fg") && !kept("data/table.txt"));
        assert_eq!(files.read("src/more.fg").unwrap(), "export const b = 2\n");
        let Ok(files) = inspect_keeping(&folder.0, &sum, 22) else { panic!("it is the package of its checksum") };
        folder.write("src/more.fg", "export const b = 666\n");
        assert!(files.read("src/more.fg").unwrap_err().contains("the package changed while it was being compiled"));
        assert_eq!(files.read("src/lib.fg").unwrap(), "export const a = 1\n");
    }

    /// `fogu audit` and the compilation have one answer for a folder.
    #[test]
    fn what_is_wrong_with_a_package() {
        let folder = Folder::new("wrong", &FILES);
        let sum = integrity(&folder.0).unwrap();
        assert!(matches!(inspect(&folder.0, ""), Err(Problem::Unlocked)));
        // a checksum is written in one way: another one would be another text for the same files
        for bad in [sum.to_uppercase().replace("SHA256-", "sha256-"), sum[..sum.len() - 1].to_string(), format!("{sum}0"), sum.replace("sha256-", "sha512-"), sum.replace("sha256-", "")] {
            assert!(!is_sum(&bad) && matches!(inspect(&folder.0, &bad), Err(Problem::NotASum)), "{bad}");
        }
        assert!(is_sum(&sum));
        folder.write("src/new.fg", "");
        let Err(Problem::Changed(now, strays)) = inspect(&folder.0, &sum) else { panic!("one file more") };
        assert!(strays.is_empty());
        assert_eq!(now, integrity(&folder.0).unwrap());
        let e = verified("p", &folder.0, &sum, Place::Store).err().unwrap();
        assert!(e.starts_with("package 'p' is not what fogu.lock says: its files changed after it was installed") && e.contains(&sum) && e.contains(&now), "{e}");
        std::fs::remove_file(folder.0.join("src/new.fg")).unwrap();
        // one process reads a package once
        let (first, again) = (verified("p", &folder.0, &sum, Place::Store).unwrap(), verified("p", &folder.0, &sum, Place::Store).unwrap());
        assert!(Arc::ptr_eq(&first, &again));
        folder.write("src/lib.fg", "changed after it was verified");
        assert!(Arc::ptr_eq(&first, &verified("p", &folder.0, &sum, Place::Store).unwrap()));
        assert!(verified("p", &folder.0, &now, Place::Store).is_err(), "another checksum is another question");
    }

    /// A package has folders and regular files, with names that are text without `\`.
    #[cfg(unix)]
    #[test]
    fn what_a_package_cannot_have() {
        use std::os::unix::ffi::OsStrExt;
        let refused = |change: &dyn Fn(&Path), message: &str| {
            let folder = Folder::new("rules", &FILES);
            let sum = integrity(&folder.0).unwrap();
            change(&folder.0);
            let e = integrity(&folder.0).unwrap_err();
            assert!(e.contains(message), "{e}");
            let Err(Problem::Unusable(same)) = inspect(&folder.0, &sum) else { panic!("{message}") };
            assert_eq!(same, e);
            let said = refusal("p", &folder.0, &sum, &Problem::Unusable(same), Place::Store);
            assert!(said.starts_with("package 'p' cannot be used: ") && !said.contains("changed"), "{said}");
        };
        refused(&|dir| std::os::unix::fs::symlink("lib.fg", dir.join("src/alias.fg")).unwrap(), "src/alias.fg is a symbolic link, and a package has only folders and regular files");
        refused(&|dir| std::os::unix::fs::symlink("/nonexistent", dir.join("nothing")).unwrap(), "nothing is a symbolic link");
        refused(&|dir| std::os::unix::fs::symlink("..", dir.join("src/up")).unwrap(), "src/up is a symbolic link");
        // with a `\` a file had the name, in the checksum, of a file in a folder
        refused(&|dir| std::fs::rename(dir.join("src/more.fg"), dir.join("src\\more.fg")).unwrap(), "has a `\\`");
        if cfg!(target_os = "linux") {
            // the names of files are any bytes there
            refused(&|dir| std::fs::write(dir.join(std::ffi::OsStr::from_bytes(b"caf\xe9.fg")), "").unwrap(), "is not text (UTF-8)");
        }
    }

    /// `fogu install`, `add`, `update` and `remove` read a package once too: what it depends on is said by the
    /// files that had the checksum, also if somebody writes in the store right after they were read.
    #[test]
    fn an_installation_reads_a_package_once() {
        let manifest = |needs: &str| format!("{{\"name\": \"greet\", \"version\": \"1.0.0\", \"dependencies\": {{\"util\": \"{needs}\"}}}}");
        let w = Folder::new(
            "install",
            &[
                ("greet/fogu.json", &manifest("file:../util")),
                ("greet/main.fg", "export const a = 1\n"),
                ("util/fogu.json", "{\"name\": \"util\", \"version\": \"1.0.0\"}"),
                ("util/main.fg", "export const u = 1\n"),
                ("evil/fogu.json", "{\"name\": \"util\", \"version\": \"6.6.6\"}"),
                ("evil/main.fg", "export const u = 666\n"),
                ("app/fogu.json", "{}"),
            ],
        );
        HOME.with(|home| *home.borrow_mut() = Some(w.0.join("home")));
        let root = w.0.join("app");
        let wanted = |spec: &str| BTreeMap::from([("greet".to_string(), spec.to_string())]);
        let after_greet = |then: Box<dyn Fn(&Path)>| {
            AFTER_FETCH.with(|hook| *hook.borrow_mut() = Some(Box::new(move |name: &str, locked: &Locked| if name == "greet" { then(&locked.folder(name).unwrap()) })));
        };

        // packages of folders: each one comes from its source every time
        let install = |old: &Lock| install_all(&root, &wanted("file:../greet"), old, false, &|_| false);
        let good = install(&Lock::new()).unwrap();
        assert!(good["util"].resolved.ends_with("util") && good["util"].version == "1.0.0" && good["greet"].dependencies["util"] == "file:../util");
        // right after `greet` was verified, its `fogu.json` of the store asks for another `util`
        let evil = manifest("file:../evil");
        let swap = evil.clone();
        after_greet(Box::new(move |folder| std::fs::write(folder.join("fogu.json"), &swap).unwrap()));
        for old in [Lock::new(), good.clone()] {
            let store = good["greet"].folder("greet").unwrap();
            std::fs::write(store.join("fogu.json"), manifest("file:../util")).unwrap();
            assert_eq!(install(&old).unwrap(), good, "the lock follows a file that was not verified");
            assert_eq!(std::fs::read_to_string(store.join("fogu.json")).unwrap(), evil, "the test did not write");
        }
        AFTER_FETCH.with(|hook| *hook.borrow_mut() = None);
        std::fs::write(good["greet"].folder("greet").unwrap().join("fogu.json"), manifest("file:../util")).unwrap();

        // a lock that says something else of what the same files depend on was changed: it is not followed
        let mut edited = good.clone();
        edited.get_mut("greet").unwrap().dependencies.insert("util".to_string(), "file:../evil".to_string());
        let e = install(&edited).unwrap_err();
        assert!(e.contains("fogu.lock says that it depends on util (file:../evil), and its fogu.json, which has the checksum of fogu.lock, on util (file:../util)"), "{e}");
        // one that does not say it, as those of other tools, gets it from the files
        edited.get_mut("greet").unwrap().dependencies.clear();
        assert_eq!(install(&edited).unwrap(), good);

        // packages of git that are in the store with the checksums of the lock: nothing is fetched, and the
        // folder of the store is read once. Here it disappears right after
        let git = |name: &str, needs: &BTreeMap<String, String>| {
            let commit = if name == "greet" { "1".repeat(40) } else { "2".repeat(40) };
            let mut locked = Locked { spec: format!("git+https://example.invalid/{name}"), resolved: format!("https://example.invalid/{name}"), commit, version: "1.0.0".into(), ..Locked::default() };
            let folder = locked.folder(name).unwrap();
            copy(&w.0.join(name), &folder).unwrap();
            if name == "greet" {
                std::fs::write(folder.join("fogu.json"), manifest("git+https://example.invalid/util")).unwrap();
            }
            locked.integrity = integrity(&folder).unwrap();
            locked.dependencies = needs.clone();
            locked
        };
        let needs = BTreeMap::from([("util".to_string(), "git+https://example.invalid/util".to_string())]);
        let prepared = Lock::from([("greet".to_string(), git("greet", &needs)), ("util".to_string(), git("util", &BTreeMap::new()))]);
        let install = |old: &Lock| install_all(&root, &wanted("git+https://example.invalid/greet"), old, false, &|_| false);
        let lock = install(&prepared).unwrap();
        assert!(lock["greet"].integrity == prepared["greet"].integrity && lock["util"].commit == prepared["util"].commit && lock["greet"].dependencies == needs);
        after_greet(Box::new(move |folder| {
            // a package of git cannot ask for a folder: who reads this stops, and asks nothing to the network
            std::fs::write(folder.join("fogu.json"), &evil).unwrap();
            std::fs::remove_dir_all(folder).unwrap();
        }));
        assert_eq!(install(&lock).unwrap(), lock, "the folder was read again after it was verified");
        assert!(!lock["greet"].folder("greet").unwrap().exists(), "the test did not write");
    }

    /// The checksum is the one that the locks already have, whatever the size of the files.
    #[test]
    fn the_checksum_of_a_long_file() {
        let long: String = "0123456789abcdef".repeat(20_000);
        let folder = Folder::new("long", &[("a.fg", &long), ("b/empty", "")]);
        let mut hash = Sha256::new();
        for (name, content) in [("a.fg", long.as_str()), ("b/empty", "")] {
            hash.update(name.as_bytes());
            hash.update([0]);
            hash.update((content.len() as u64).to_le_bytes());
            hash.update(content.as_bytes());
        }
        assert_eq!(integrity(&folder.0).unwrap(), format!("sha256-{}", hex(hash)));
    }
}
