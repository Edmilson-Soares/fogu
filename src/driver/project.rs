//! Projects: `fogu new`, `fogu init` and the `fogu.json` file, which has the format of Fogu 0.8.
//!
//! `fogu.json` says where a program starts, so that `fogu run` needs no file; where its packages come from (see
//! `packages`), the libraries of other languages (`link`, see `native`) and the scripts. What else it has is kept.

use super::interop::{self, Language};
use super::json::{object, Json};
use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = "fogu.json";
/// What this language used before.
const OLD: [&str; 2] = ["fogu.toml", "be.toml"];
const ENTRY: &str = "main.fg";
const LIBRARY: &str = "lib.fg";

#[derive(Debug, Default, PartialEq)]
pub struct Project {
    pub root: PathBuf,
    /// It can be part of a file name.
    pub name: String,
    pub version: String,
    pub license: Option<String>,
    pub entry: PathBuf,
    /// Name in the imports -> where it comes from.
    pub dependencies: BTreeMap<String, String>,
    /// Name of a native library -> where it comes from.
    pub link: BTreeMap<String, String>,
    /// `fogu <name>` -> a command for the shell.
    pub scripts: BTreeMap<String, String>,
    /// For `fogu --compile` (see `service`).
    pub service: Json,
    /// Files that Fogu 0.8 puts inside the executable.
    /// The files for `embedded.project()`.
    pub embed: Vec<String>,
    /// `app`: what the executables show of themselves (see `app`).
    pub app: App,
}

/// `"app": { "name": "My App", "icon": "assets/icon.png" }`
#[derive(Debug, Default, Clone, PartialEq)]
pub struct App {
    /// The name that people see, which may have spaces: `name` is that of the files.
    pub name: Option<String>,
    pub icon: IconSetting,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub enum IconSetting {
    /// The icon of Fogu: no `icon`, or `true`.
    #[default]
    Default,
    /// `false`: none.
    Off,
    /// A `.png` or `.ico` file, relative to the project.
    File(String),
}

impl Project {
    /// The entry of a library is `lib.fg`: it has exports instead of a `main`.
    pub fn is_library(&self) -> bool {
        self.entry.file_name().is_some_and(|f| f == LIBRARY)
    }

    /// The executable that `fogu build` writes: in `build/`, or in a folder of its own for a target.
    pub(super) fn executable(&self, target: Option<&super::target::Target>) -> PathBuf {
        let folder = self.root.join("build");
        let folder = target.map_or(folder.clone(), |t| folder.join(t.name));
        // the name may have a dot
        folder.join(match target.map_or(super::target::host(), |t| t.system).extension() {
            "" => self.name.clone(),
            extension => format!("{}.{extension}", self.name),
        })
    }
}

/// `fogu new [--lib] <path>`: creates the folder and the project in it.
pub fn create(path: &str, library: bool, languages: &[Language]) -> Result<(), String> {
    let root = Path::new(path);
    let name = root.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    check_name(name)?;
    if root.exists() {
        return Err(format!("'{path}' already exists: use 'fogu init' inside it"));
    }
    std::fs::create_dir_all(root).map_err(|e| format!("{path}: {e}"))?;
    write_files(root, name, if library { LIBRARY } else { ENTRY }, library, languages)?;
    println!("created project '{name}'\n\n    cd {path}\n    fogu {}", if library { "test" } else { "run" });
    Ok(())
}

/// `fogu init`: the same in the current folder, without replacing any file. In a terminal it asks for the name
/// and the entry, except with `-y`.
pub fn init(args: &[String], languages: &[Language]) -> Result<(), String> {
    if args.iter().any(|a| !["-y", "--yes", "--lib"].contains(&a.as_str())) {
        return Err("usage: fogu init [-y] [--lib] [--abi c,rust,go,zig] (in the folder of the project)".into());
    }
    let library = args.iter().any(|a| a == "--lib");
    let asks = std::io::stdin().is_terminal() && args.iter().all(|a| a == "--lib");
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    if root.join(MANIFEST).exists() {
        // to have them is all that it asks for
        if !languages.is_empty() && args.iter().all(|a| a != "--lib") {
            return interop::add(languages);
        }
        return Err(format!("this folder already has a {MANIFEST}"));
    }
    let mut name = file_name(&root.file_name().unwrap_or_default().to_string_lossy());
    // a program that is already there
    let found = entry_in(&root, &name, &Disk).and_then(|e| Some(e.strip_prefix(&root).ok()?.to_str()?.replace('\\', "/")));
    let mut entry = if library { LIBRARY.to_string() } else { found.unwrap_or(ENTRY.to_string()) };
    if asks {
        name = ask("package name", &name)?;
        if !library {
            entry = ask("entry file", &entry)?;
        }
    }
    interop::free(&root, languages)?;
    let kept = root.join(&entry).exists();
    write_files(&root, &name, &entry, library, if kept { &[] } else { languages })?;
    if kept && !languages.is_empty() {
        return interop::add(languages);
    }
    println!("created project '{name}' in this folder\n\n    fogu {}", if library { "test" } else { "run" });
    Ok(())
}

fn ask(what: &str, default: &str) -> Result<String, String> {
    print!("{what} ({default}): ");
    let mut line = String::new();
    std::io::stdout().flush().and_then(|_| std::io::stdin().read_line(&mut line)).map_err(|e| e.to_string())?;
    Ok(if line.trim().is_empty() { default } else { line.trim() }.to_string())
}

/// For a new project, whose name is also that of a folder.
pub fn check_name(name: &str) -> Result<(), String> {
    let valid = name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid {
        return Ok(());
    }
    Err(format!("invalid project name '{name}': start with a letter; letters, digits, '-' and '_' only"))
}

/// The name of a package in the imports: `name` or `@scope/name`. It becomes part of a path.
pub fn is_package_name(name: &str) -> bool {
    let part = |p: &str| !p.is_empty() && !p.starts_with(['.', '-']) && !p.contains("..") && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let parts = match name.strip_prefix('@') {
        Some(scoped) => scoped.split_once('/'),
        None => Some(("scope", name)),
    };
    name.len() <= 100 && parts.is_some_and(|(scope, name)| part(scope) && part(name))
}

/// `name/file` or `@scope/name/file`, as in an import -> the package and the file.
pub fn split_package(spec: &str) -> (&str, Option<&str>) {
    let scope = if spec.starts_with('@') { spec.find('/').map_or(0, |i| i + 1) } else { 0 };
    match spec[scope..].find('/') {
        Some(i) => (&spec[..scope + i], Some(&spec[scope + i + 1..])),
        None => (spec, None),
    }
}

/// `text` without what a name of a file cannot have.
fn file_name(text: &str) -> String {
    let text: String = text.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
    let text = text.trim_start_matches(['.', '-']);
    if text.is_empty() { "app" } else { text }.to_string()
}

const IGNORED: &str = "\
# packages live in ~/.fogu, and fogu.lock has their versions; remove this line to keep copies of them here
fogu_modules/

# what is generated, and the variables of this machine
build/
dist/
.env

# local data
*.redb
*.db
*.db-journal
";

fn write_files(root: &Path, name: &str, entry: &str, library: bool, languages: &[Language]) -> Result<(), String> {
    let code = if library {
        "export fn greet(name: str): String {\n    return `Hello, ${name}!`\n}\n".to_string()
    } else if !languages.is_empty() {
        interop::entry(name, entry, languages)
    } else {
        format!("fn main() {{\n    print(\"Hello from {name}!\")\n}}\n")
    };
    let mut manifest = new_manifest(name, entry);
    if !library {
        *manifest.entry("scripts") = object([
            ("start", format!("fogu run {entry}").as_str().into()),
            ("dev", format!("fogu --watch {entry}").as_str().into()),
            ("compile", format!("fogu --compile {entry}").as_str().into()),
            ("build:run", format!("fogu build run {entry}").as_str().into()),
        ]);
    }
    let mut files = vec![(MANIFEST, manifest.pretty()), (entry, code), (".gitignore", IGNORED.to_string())];
    if library {
        let test = "import { equal } from \"fogu:test\"\nimport { greet } from \"./lib\"\n\nfn test_greet() {\n    equal(greet(\"Ana\"), \"Hello, Ana!\")\n}\n";
        files.push(("lib.test.fg", test.to_string()));
    }
    for (file, text) in files {
        let path = root.join(file);
        if path.exists() {
            println!("kept {file}");
            continue;
        }
        let dir = path.parent().unwrap_or(root);
        std::fs::create_dir_all(dir)
            .and_then(|_| std::fs::write(&path, text))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        println!("created {file}");
    }
    if !languages.is_empty() {
        interop::write(root, languages)?;
    }
    Ok(())
}

/// The project that contains `dir`: the closest `fogu.json`, going up.
pub fn find(dir: &Path) -> Result<Option<Project>, String> {
    for root in dir.ancestors() {
        if let Some(project) = read(root)? {
            return Ok(Some(project));
        }
    }
    Ok(None)
}

/// The folder of the project with `dir`, or `dir` if it is in none. `fogu.json` may have mistakes: a file runs without it.
pub fn root_of(dir: &Path) -> Result<PathBuf, String> {
    let here = Path::new(".");
    let dir = std::path::absolute(if dir.as_os_str().is_empty() { here } else { dir }).map_err(|e| e.to_string())?;
    Ok(dir.ancestors().find(|d| d.join(MANIFEST).is_file()).unwrap_or(&dir).to_path_buf())
}

/// The project in `root` itself, if it is one.
pub fn read(root: &Path) -> Result<Option<Project>, String> {
    read_from(root, &Disk)
}

/// A folder that may have no `fogu.json`, as some packages do: `name` is that of the import.
pub fn read_package(root: &Path, name: &str) -> Result<Project, String> {
    read_package_from(root, name, &Disk)
}

/// The same for the files of a package that were read to memory, which are the ones that were verified.
pub fn read_package_from(root: &Path, name: &str, files: &dyn Files) -> Result<Project, String> {
    if let Some(project) = read_from(root, files)? {
        return Ok(project);
    }
    let entry = entry_in(root, name, files).ok_or_else(|| format!("'{name}' is not a Fogu package: it has neither {MANIFEST} nor {ENTRY}"))?;
    Ok(Project { root: root.to_path_buf(), name: file_name(name), entry, ..Project::default() })
}

/// Where the files of a project are read: the disk, or the memory for a package that was verified.
pub trait Files {
    fn is_file(&self, file: &Path) -> bool;
    fn text(&self, file: &Path) -> Result<String, String>;
}

struct Disk;

impl Files for Disk {
    fn is_file(&self, file: &Path) -> bool {
        file.is_file()
    }

    fn text(&self, file: &Path) -> Result<String, String> {
        std::fs::read_to_string(file).map_err(|e| e.to_string())
    }
}

/// The project in `root`, of files that may be in memory.
pub fn read_from(root: &Path, files: &dyn Files) -> Result<Option<Project>, String> {
    match manifest_from(root, files)? {
        Some(json) => parse(&json, root, files).map(Some).map_err(|e| format!("{}: {e}", root.join(MANIFEST).display())),
        None => Ok(None),
    }
}

pub fn read_manifest(root: &Path) -> Result<Option<Json>, String> {
    manifest_from(root, &Disk)
}

fn manifest_from(root: &Path, files: &dyn Files) -> Result<Option<Json>, String> {
    let file = root.join(MANIFEST);
    if !files.is_file(&file) {
        return match OLD.iter().find(|old| files.is_file(&root.join(old))) {
            Some(old) => Err(format!(
                "{}: the project file is now {MANIFEST}, in JSON\n  'fogu init' in that folder makes one: copy to it the entry, the dependencies, the scripts and the link of {old}, and delete {old}",
                root.join(old).display()
            )),
            None => Ok(None),
        };
    }
    let text = files.text(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let json = Json::parse(&text).map_err(|e| format!("{}:{e}", file.display()))?;
    if !matches!(json, Json::Object(_)) {
        return Err(format!("{}: expected an object: {{ \"name\": \"...\" }}", file.display()));
    }
    Ok(Some(json))
}

/// The keys that every `fogu.json` has, also that of the packages of `-g`.
pub fn new_manifest(name: &str, entry: &str) -> Json {
    let empty = || Json::Object(Vec::new());
    object([("name", name.into()), ("version", "0.1.0".into()), ("entry", entry.into()), ("scripts", empty()), ("dependencies", empty())])
}

/// One dependency more, changed, or less. They stay in alphabetical order.
pub fn set_dependency(manifest: &mut Json, name: &str, source: Option<&str>) {
    let all = manifest.entry("dependencies");
    if let Some(source) = source {
        *all.entry(name) = source.into();
    }
    if let Json::Object(all) = all {
        all.retain(|(n, _)| source.is_some() || n != name);
        all.sort_by(|a, b| a.0.cmp(&b.0));
    }
}

/// Where a project starts if `fogu.json` does not say it.
fn entry_in(root: &Path, name: &str, files: &dyn Files) -> Option<PathBuf> {
    let own = format!("{}.fg", name.rsplit('/').next().unwrap_or(name));
    [ENTRY, "index.fg", "src/main.fg", &own].iter().map(|file| root.join(file)).find(|file| files.is_file(file))
}

fn parse(json: &Json, root: &Path, files: &dyn Files) -> Result<Project, String> {
    let text = |key: &str| match json.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Text(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("\"{key}\" must be a text")),
    };
    let texts = |key: &str| match json.get(key) {
        None | Some(Json::Null) => Ok(BTreeMap::new()),
        Some(Json::Object(all)) => all
            .iter()
            .map(|(name, value)| match value {
                Json::Text(text) => Ok((name.clone(), text.clone())),
                _ => Err(format!("\"{name}\", in \"{key}\", must be a text")),
            })
            .collect(),
        Some(_) => Err(format!("\"{key}\" must be an object: {{ \"name\": \"text\" }}")),
    };
    let own = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name = text("name")?.unwrap_or(own);
    // 0.8 also accepts the key of package.json
    let entry = match text("entry")?.or(text("main")?) {
        Some(entry) => root.join(entry),
        None => entry_in(root, &name, files).unwrap_or(root.join(ENTRY)),
    };
    let dependencies = texts("dependencies")?;
    if let Some(name) = dependencies.keys().find(|name| !is_package_name(name)) {
        return Err(format!("invalid package name '{name}'"));
    }
    let link = texts("link")?;
    // it becomes part of a path and of the arguments of the linker, such as `stdc++`
    let library = |l: &String| l.starts_with(|c: char| c.is_ascii_alphanumeric()) && l.chars().all(|c| c.is_ascii_alphanumeric() || "-_+.".contains(c));
    // `"@scope/name": "package"` allows the code of a package
    if let Some((name, _)) = link.iter().find(|(name, source)| !library(name) && !(*source == "package" && is_package_name(name))) {
        return Err(format!("invalid library name '{name}', in \"link\""));
    }
    Ok(Project {
        root: root.to_path_buf(),
        name: file_name(&name),
        version: text("version")?.unwrap_or_default(),
        license: text("license")?,
        entry,
        dependencies,
        link,
        scripts: texts("scripts")?,
        service: json.get("service").cloned().unwrap_or_default(),
        embed: embed(json.get("embed"))?,
        app: app(json.get("app"))?,
    })
}

/// `"public"`, or `["public", "templates/*.html"]`.
fn embed(json: Option<&Json>) -> Result<Vec<String>, String> {
    let wrong = || "\"embed\" must be a list of files, folders or patterns: [\"public\", \"templates/*.html\"]".to_string();
    let text = |j: &Json| match j {
        Json::Text(t) if !t.is_empty() => Ok(t.clone()),
        _ => Err(wrong()),
    };
    match json {
        None | Some(Json::Null) => Ok(Vec::new()),
        Some(Json::List(all)) => all.iter().map(text).collect(),
        Some(one) => Ok(vec![text(one)?]),
    }
}

fn app(json: Option<&Json>) -> Result<App, String> {
    let json = match json {
        None | Some(Json::Null) => return Ok(App::default()),
        Some(json @ Json::Object(_)) => json,
        Some(_) => return Err("\"app\" must be an object: { \"name\": \"My App\", \"icon\": \"assets/icon.png\" }".into()),
    };
    let name = match json.get("name") {
        None | Some(Json::Null) => None,
        Some(Json::Text(name)) if !name.trim().is_empty() => Some(name.trim().to_string()),
        Some(Json::Text(_)) => return Err("\"name\", in \"app\", must not be empty".into()),
        Some(_) => return Err("\"name\", in \"app\", must be a text".into()),
    };
    let icon = match json.get("icon") {
        None | Some(Json::Null) | Some(Json::Bool(true)) => IconSetting::Default,
        Some(Json::Bool(false)) => IconSetting::Off,
        Some(Json::Text(path)) if !path.is_empty() => IconSetting::File(path.clone()),
        Some(_) => return Err("\"icon\", in \"app\", must be the path of a .png or .ico file, or false".into()),
    };
    Ok(App { name, icon })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(text: &str) -> Result<Project, String> {
        parse(&Json::parse(text).unwrap(), Path::new("/p"), &Disk)
    }

    #[test]
    fn reads_the_manifest() {
        let p = project(r#"{"name": "hello", "version": "0.2.0", "entry": "app.fg", "license": "MIT", "more": [1]}"#).unwrap();
        assert_eq!((p.entry.as_path(), p.version.as_str(), p.license.as_deref()), (Path::new("/p/app.fg"), "0.2.0", Some("MIT")));
        assert_eq!(p.executable(None), Path::new("/p/build/hello").with_extension(std::env::consts::EXE_EXTENSION));
        let p = project("{}").unwrap();
        assert_eq!((p.entry.as_path(), p.name.as_str()), (Path::new("/p/main.fg"), "p"));
        assert_eq!(project(r#"{"main": "a.fg"}"#).unwrap().entry, Path::new("/p/a.fg"));
        assert_eq!(project(r#"{"name": "../My App"}"#).unwrap().name, "My-App");
        assert_eq!(project("{}").unwrap().app, App { name: None, icon: IconSetting::Default });
        let app = |text: &str| project(text).unwrap().app;
        assert_eq!(app(r#"{"app": {"name": " Notas Çã ", "icon": "assets/icon.png"}}"#), App { name: Some("Notas Çã".into()), icon: IconSetting::File("assets/icon.png".into()) });
        assert_eq!(app(r#"{"app": {"icon": false}}"#).icon, IconSetting::Off);
        assert_eq!(app(r#"{"app": {"icon": true, "more": 1}}"#).icon, IconSetting::Default);
    }

    #[test]
    fn rejects_bad_manifests() {
        for (text, message) in [
            (r#"{"name": 1}"#, "\"name\" must be a text"),
            (r#"{"scripts": []}"#, "\"scripts\" must be an object"),
            (r#"{"scripts": {"a": 1}}"#, "\"a\", in \"scripts\", must be a text"),
            (r#"{"dependencies": {"../x": "a/b"}}"#, "invalid package name '../x'"),
            (r#"{"link": {"-x": "system"}}"#, "invalid library name '-x'"),
            (r#"{"link": {"": "system"}}"#, "invalid library name ''"),
            (r#"{"link": {"../x": "system"}}"#, "invalid library name '../x'"),
            (r#"{"link": {"a b": "system"}}"#, "invalid library name 'a b'"),
            (r#"{"app": "x"}"#, "\"app\" must be an object"),
            (r#"{"app": {"name": 1}}"#, "\"name\", in \"app\", must be a text"),
            (r#"{"app": {"name": " \t "}}"#, "\"name\", in \"app\", must not be empty"),
            (r#"{"app": {"icon": 1}}"#, "\"icon\", in \"app\", must be the path"),
            (r#"{"app": {"icon": ""}}"#, "\"icon\", in \"app\", must be the path"),
        ] {
            assert!(project(text).unwrap_err().contains(message), "{text}");
        }
        assert_eq!(project(r#"{"link": {"stdc++": "system", "@a/b": "package"}}"#).unwrap().link.len(), 2);
        // any name: `fogu run test` also runs the script that has the name of a command
        assert_eq!(project(r#"{"scripts": {"test": "x", "db:up": "y"}}"#).unwrap().scripts.len(), 2);
    }

    #[test]
    fn edits_the_dependencies_and_keeps_the_rest() {
        let mut j = Json::parse(r#"{"name": "a", "mine": {"b": 1.0}, "version": "1"}"#).unwrap();
        set_dependency(&mut j, "y", Some("file:./y"));
        set_dependency(&mut j, "x", Some("file:./x"));
        let expected = "{\n  \"name\": \"a\",\n  \"mine\": {\n    \"b\": 1.0\n  },\n  \"version\": \"1\",\n  \"dependencies\": {\n    \"x\": \"file:./x\",\n    \"y\": \"file:./y\"\n  }\n}\n";
        assert_eq!(j.pretty(), expected);
        set_dependency(&mut j, "x", Some("file:./z"));
        set_dependency(&mut j, "y", None);
        assert_eq!(j.get("dependencies"), Some(&object([("x", "file:./z".into())])));
    }

    #[test]
    fn names() {
        for ok in ["a", "my-app", "my_app2"] {
            assert!(check_name(ok).is_ok() && is_package_name(ok), "{ok}");
        }
        for bad in ["", "-a", "a b", "a/b", "ação", "a\"b"] {
            assert!(check_name(bad).is_err() && !is_package_name(bad), "{bad}");
        }
        assert!(["2x", "a.b", "@ana/greet"].iter().all(|n| is_package_name(n)));
        assert!(["@ana", "@/a", "@a/", "@a/b/c", "..", "a..b", ".a", "@../a"].iter().all(|n| !is_package_name(n)));
        assert_eq!(split_package("a"), ("a", None));
        assert_eq!(split_package("a/b/c"), ("a", Some("b/c")));
        assert_eq!(split_package("@a/b"), ("@a/b", None));
        assert_eq!(split_package("@a/b/c"), ("@a/b", Some("c")));
    }
}
