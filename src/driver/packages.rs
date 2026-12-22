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
use std::path::{Component, Path, PathBuf};
use std::process::Command;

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

fn write_lock(root: &Path, lock: &Lock) -> Result<(), String> {
    let file = root.join(LOCK);
    let packages = Json::Object(lock.iter().map(|(name, l)| (name.clone(), l.json())).collect());
    let json = object([("lockfileVersion", Json::Number("1".into())), ("packages", packages)]);
    std::fs::write(&file, json.pretty()).map_err(|e| format!("{}: {e}", file.display()))
}

const HOME: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

/// `~/.fogu`, or `FOGU_HOME`.
fn home() -> Result<PathBuf, String> {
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
    run(tar.args(["-xzf", "package.tar.gz", "-C", "files"]).current_dir(dir))?;
    check_links(&files).map_err(|e| format!("invalid archive: {e}"))?;
    let top = std::fs::read_dir(&files).map_err(|e| e.to_string())?.flatten();
    let top: Vec<_> = top.filter(|e| !e.file_name().to_string_lossy().starts_with("._")).collect();
    match &top[..] {
        [one] if one.file_type().is_ok_and(|t| t.is_dir()) => Ok(one.path()),
        _ => Ok(files),
    }
}

/// A link to something outside the package would give that file to the program. Each link is read both as
/// text and as the system follows it: `a/b -> ../..` and `a/c -> b/..` are both inside as text, and `a/c` is not.
fn check_links(root: &Path) -> Result<(), String> {
    fn visit(root: &Path, real: &Path, dir: &Path) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
        for e in std::fs::read_dir(dir).map_err(fail)? {
            let e = e.map_err(fail)?;
            let kind = e.file_type().map_err(fail)?;
            if kind.is_dir() {
                visit(root, real, &e.path())?;
            } else if kind.is_symlink() {
                let target = std::fs::read_link(e.path()).map_err(fail)?;
                let mut depth = dir.strip_prefix(root).map_or(0, |d| d.components().count()) as i64;
                let written = target.components().all(|c| {
                    depth += match c {
                        Component::Normal(_) => 1,
                        Component::CurDir => 0,
                        Component::ParentDir => -1,
                        Component::RootDir | Component::Prefix(_) => return false,
                    };
                    depth >= 0
                });
                // a link to nothing gives nothing
                let followed = super::canonicalize(&e.path()).map_or(true, |to| to.starts_with(real));
                if !written || !followed {
                    return Err(format!("the link {} goes out of the package", e.file_name().to_string_lossy()));
                }
            }
        }
        Ok(())
    }
    let real = super::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    visit(root, &real, root)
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

/// The checksum of the names and contents of the files in a folder, as Fogu 0.8 writes it.
fn integrity(dir: &Path) -> Result<String, String> {
    fn visit(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let kind = e.file_type()?;
            if kind.is_dir() {
                visit(&e.path(), out)?;
            } else if kind.is_file() {
                out.push(e.path());
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    visit(dir, &mut files).map_err(|e| format!("{}: {e}", dir.display()))?;
    // folder by folder, which is not the order of the texts
    files.sort();
    let mut hash = Sha256::new();
    for file in files {
        let name = file.strip_prefix(dir).expect("a file of the folder").to_string_lossy().replace('\\', "/");
        let content = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update((content.len() as u64).to_le_bytes());
        hash.update(&content);
    }
    Ok(format!("sha256-{}", hex(hash)))
}

/// Refuses a package whose files are not what `fogu.lock` says: `expected` is the checksum of the lock, the one
/// that `fogu audit` compares. Every command that compiles the code of a package comes here first.
///
/// The files are read and summed each time. Their dates and sizes prove nothing, because who changes a file
/// can keep both; and a note that a folder was already verified would be one more file that who writes in the
/// store can write.
fn verify(name: &str, folder: &Path, expected: &str) -> Result<(), String> {
    let repair = format!("to repair: delete {} and run 'fogu install'", folder.display());
    if !expected.starts_with("sha256-") {
        return Err(format!("package '{name}': {LOCK} has no checksum for it, so its files cannot be verified\n  run 'fogu install', which writes it"));
    }
    // the checksum does not see links, and what is inside the package is in it
    check_links(folder).map_err(|e| format!("package '{name}' is not what {LOCK} says: {e}\n  {repair}"))?;
    let now = integrity(folder).map_err(|e| format!("package '{name}': {e}"))?;
    if now != expected {
        return Err(format!(
            "package '{name}' is not what {LOCK} says: its files changed after it was installed\n  {LOCK}: {expected}\n  {}: {now}\n  {repair}\n  (if it is {LOCK} that changed, restore it)",
            folder.display()
        ));
    }
    Ok(())
}

impl Locked {
    /// The folder to compile from, after `verify`: the copy that the project has in `fogu_modules/`, or the
    /// store. A `link:` is a folder of the user, with no checksum.
    fn verified(&self, root: &Path, name: &str) -> Result<PathBuf, String> {
        let own = root.join(MODULES).join(name);
        let folder = if own.is_dir() { own } else { self.folder(name)? };
        if !folder.is_dir() {
            return Err(format!("package '{name}' is not installed: run 'fogu install'"));
        }
        if self.commit != LINKED {
            verify(name, &folder, &self.integrity)?;
        }
        Ok(folder)
    }
}

/// Puts the package in the store. With `pinned`, exactly that version. `base`: where the local paths begin.
fn fetch(name: &str, spec: &str, base: &Path, pinned: Option<&Locked>) -> Result<Locked, String> {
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
        return Ok(new);
    }
    let tmp = Temporary::new()?;
    // a folder is always compared with its copy: it may have changed
    let copied = match &source {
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
            let sum = integrity(&files)?;
            if pinned.is_some_and(|l| l.integrity != sum) {
                return Err(format!("the local package '{name}' changed since it was installed: run 'fogu update {name}' to use what it has now ({})", from.display()));
            }
            new.commit = sum.trim_start_matches("sha256-").to_string();
            Some(files)
        }
        _ => None,
    };
    if let Some(l) = pinned {
        (new.commit, new.version) = (l.commit.clone(), l.version.clone());
    }
    let there = !new.commit.is_empty() && new.folder(name)?.is_dir();
    let files = match &source {
        Source::Git { url, version } => {
            new.resolved = url.clone();
            let mut commit = pinned.map(|l| l.commit.clone());
            if commit.is_none() {
                (commit, new.version) = resolve(url, version)?;
            }
            new.commit = commit.clone().unwrap_or_default();
            if there || (commit.is_some() && new.folder(name)?.is_dir()) {
                None
            } else {
                new.commit = clone(url, version, commit, &tmp.0)?;
                Some(tmp.0.clone())
            }
        }
        Source::Archive { url } => {
            new.resolved = url.clone();
            if there {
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
                Some(unpack(&file, &tmp.0)?)
            }
        }
        _ => copied,
    };
    let folder = new.folder(name)?;
    if let Some(files) = files.filter(|_| !folder.is_dir()) {
        std::fs::create_dir_all(folder.parent().expect("the store")).map_err(|e| format!("{}: {e}", folder.display()))?;
        // another `fogu` may have put it there meanwhile: the files are the same
        std::fs::rename(&files, &folder).or_else(|e| if folder.is_dir() { Ok(()) } else { Err(format!("{}: {e}", folder.display())) })?;
    }
    new.integrity = integrity(&folder)?;
    let expected = match &source {
        Source::Copy { .. } => Some(format!("sha256-{}", new.commit)),
        _ => pinned.map(|l| l.integrity.clone()).filter(|i| !i.is_empty()),
    };
    if expected.is_some_and(|e| e != new.integrity) {
        return Err(format!("'{name}' is not what {LOCK} says, or was changed in the store: delete {} and run 'fogu install'", folder.display()));
    }
    Ok(new)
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
        let mut locked = fetch(&name, &spec, &base, pinned).map_err(context)?;
        let package = project::read_package(&locked.folder(&name)?, &name).map_err(context)?;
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
}

impl Installed {
    /// Before its native code is built: `locate` only sees the packages that the code imports.
    pub fn verify(&self) -> Result<(), String> {
        if self.stored { verify(&self.name, &self.folder, &self.integrity) } else { Ok(()) }
    }
}

/// The packages of `fogu.lock`.
pub(super) fn installed(p: &Project) -> Result<Vec<Installed>, String> {
    let package = |(name, l): (String, Locked)| {
        let downloaded = !Source::parse(&l.spec)?.is_local();
        let own = p.root.join(MODULES).join(&name);
        let folder = if own.is_dir() { own } else { l.folder(&name)? };
        Ok(Installed { name, folder, downloaded, stored: l.commit != LINKED, integrity: l.integrity })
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
        std::fs::create_dir_all(&p.root).and_then(|_| std::fs::write(&file, p.manifest.pretty())).map_err(|e| format!("{}: {e}", file.display()))?;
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
    save(&p, false, &old, if frozen { &old } else { &new })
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
        let own = p.root.join(MODULES).join(name);
        let folder = if own.is_dir() { own } else { l.folder(name)? };
        let linked = l.commit == LINKED;
        let problem = if !folder.is_dir() {
            Some("not installed: run 'fogu install'".to_string())
        } else if linked || l.integrity.is_empty() {
            None
        } else {
            let now = integrity(&folder)?;
            (now != l.integrity).then(|| format!("its files changed: {} in {LOCK}, {now} in {}", l.integrity, folder.display()))
        };
        let license = project::read(&folder).ok().flatten().and_then(|p| p.license);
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
/// verified against it (`Locked::verified`), and a dependency of `fogu.json` comes from nowhere else.
pub fn locate(dir: &Path, name: &str) -> Result<crate::frontend::modules::Package, String> {
    find(dir, name)?.ok_or_else(|| format!("package '{name}' not found: add it with 'fogu add <source>', or write './{name}' for a file"))
}

/// `None`: nothing has a package with this name.
fn find(dir: &Path, name: &str) -> Result<Option<crate::frontend::modules::Package>, String> {
    let dir = std::path::absolute(dir).map_err(|e| e.to_string())?;
    let found = |folder: PathBuf| {
        let entry = project::read_package(&folder, name).map_err(|e| format!("package '{name}': {e}"))?.entry;
        Ok(Some(crate::frontend::modules::Package { root: folder, entry }))
    };
    let in_lock = |root: &Path, declared: Option<&String>| -> Result<Option<PathBuf>, String> {
        let lock = read_lock(root)?;
        let locked = lock.get(name).filter(|l| declared.is_none_or(|spec| l.spec == *spec));
        locked.map(|l| l.verified(root, name)).transpose()
    };
    let project = project::find(&dir)?;
    let declared = project.as_ref().and_then(|p| p.dependencies.get(name));
    if let Some(p) = &project {
        if let Some(folder) = in_lock(&p.root, declared)? {
            return found(folder);
        }
        if declared.is_some() {
            return Err(format!("package '{name}' is not installed: run 'fogu install'\n  ({LOCK} does not have it as {MANIFEST} asks for it)"));
        }
        // not a dependency: files of the project, as the rest of its code
        let own = p.root.join(MODULES).join(name);
        if own.is_dir() {
            return found(own);
        }
    }
    let home = home()?;
    if let Some(folder) = library(&dir, &home, name) {
        return found(folder);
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
    Ok(package.map(|p| p.root.join(file)).filter(|f| f.is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
