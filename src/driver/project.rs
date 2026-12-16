//! Projects: `fogu new`, `fogu init` and the `fogu.toml` file.
//!
//! `fogu.toml` says where a program starts, so that `fogu run` needs no file. It is a small subset of
//! TOML: one `key = "value"` per line, the sections `[dependencies]` (see `packages`), `[link]`
//! (see `native`) and `[scripts]`, and comments.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = "fogu.toml";
const ENTRY: &str = "src/main.fg";
const LIBRARY: &str = "src/lib.fg";

#[derive(Debug, Default, PartialEq)]
pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub entry: PathBuf,
    /// Name in the imports -> where it comes from.
    pub dependencies: BTreeMap<String, String>,
    /// Name of a native library -> where it comes from.
    pub link: BTreeMap<String, String>,
    /// `fogu <name>` -> a command for the shell.
    pub scripts: BTreeMap<String, String>,
}

impl Project {
    /// The entry of a library is `lib.fg`: it has exports instead of a `main`.
    pub fn is_library(&self) -> bool {
        self.entry.file_name().is_some_and(|f| f == "lib.fg")
    }

    /// The executable that `fogu build` writes: in `build/`, or in a folder of its own for a target.
    pub(super) fn executable(&self, target: Option<&super::target::Target>) -> PathBuf {
        let folder = self.root.join("build");
        let folder = target.map_or(folder.clone(), |t| folder.join(t.name));
        super::executable_name_for(folder.join(&self.name), target)
    }
}

/// `fogu new [--lib] <path>`: creates the folder and the project in it.
pub fn create(path: &str, library: bool) -> Result<(), String> {
    let root = Path::new(path);
    let name = root.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    check_name(name)?;
    if root.exists() {
        return Err(format!("'{path}' already exists: use 'fogu init' inside it"));
    }
    std::fs::create_dir_all(root).map_err(|e| format!("{path}: {e}"))?;
    write_files(root, name, library)?;
    println!("created project '{name}'\n\n    cd {path}\n    fogu {}", if library { "test" } else { "run" });
    Ok(())
}

/// `fogu init`: the same in the current folder, without replacing any file.
pub fn init(library: bool) -> Result<(), String> {
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    if root.join(MANIFEST).exists() {
        return Err(format!("this folder already has a {MANIFEST}"));
    }
    let name = root.file_name().and_then(|n| n.to_str()).unwrap_or_default().replace([' ', '.'], "-");
    check_name(&name)?;
    write_files(&root, &name, library)?;
    println!("created project '{name}' in this folder\n\n    fogu {}", if library { "test" } else { "run" });
    Ok(())
}

pub fn check_name(name: &str) -> Result<(), String> {
    let valid = name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid {
        return Ok(());
    }
    Err(format!("invalid project name '{name}': start with a letter; letters, digits, '-' and '_' only"))
}

fn write_files(root: &Path, name: &str, library: bool) -> Result<(), String> {
    let (entry, code) = if library {
        (LIBRARY, "export fn greet(name: str): String {\n    return `Hello, ${name}!`\n}\n".to_string())
    } else {
        (ENTRY, format!("fn main() {{\n    print(\"Hello from {name}!\")\n}}\n"))
    };
    let scripts = if library { "" } else { "\n[scripts]\ndev = \"fogu run --watch\"\n" };
    let mut files = vec![
        (MANIFEST, format!("name = \"{name}\"\nversion = \"0.1.0\"\nentry = \"{entry}\"\n{scripts}")),
        (entry, code),
        (".gitignore", "/build/\n.env\n".to_string()),
    ];
    if library {
        let test = "import { equal } from \"fogu:test\"\nimport { greet } from \"../src/lib\"\n\nfn test_greet() {\n    equal(greet(\"Ana\"), \"Hello, Ana!\")\n}\n";
        files.push(("tests/lib.test.fg", test.to_string()));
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
    }
    Ok(())
}

/// The project that contains `dir`: the closest `fogu.toml`, going up.
pub fn find(dir: &Path) -> Result<Option<Project>, String> {
    for root in dir.ancestors() {
        if let Some(project) = read(root)? {
            return Ok(Some(project));
        }
    }
    Ok(None)
}

/// The folder of the project with `dir`, or `dir` if it is in none. `fogu.toml` may have mistakes: a file runs without it.
pub fn root_of(dir: &Path) -> Result<PathBuf, String> {
    let here = Path::new(".");
    let dir = std::path::absolute(if dir.as_os_str().is_empty() { here } else { dir }).map_err(|e| e.to_string())?;
    Ok(dir.ancestors().find(|d| d.join(MANIFEST).is_file()).unwrap_or(&dir).to_path_buf())
}

/// The project in `root` itself, if it is one.
pub fn read(root: &Path) -> Result<Option<Project>, String> {
    let file = root.join(MANIFEST);
    if !file.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    parse(&text, root).map(Some).map_err(|e| format!("{}:{e}", file.display()))
}

/// One `key = "value"`, with the `[section]` it is in (empty before the first one).
pub struct Entry<'a> {
    pub line: usize,
    pub section: &'a str,
    pub key: &'a str,
    pub value: &'a str,
}

/// Reads the subset of TOML that `fogu.toml` and `fogu.lock` use. Errors start with the line.
pub fn entries(text: &str) -> Result<Vec<Entry<'_>>, String> {
    let mut out: Vec<Entry> = Vec::new();
    let mut section = "";
    for (i, line) in text.lines().enumerate() {
        let number = i + 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fail = |message: &str| Err(format!("{number}: {message}"));
        if let Some(name) = section_of(line) {
            section = name;
            continue;
        }
        let Some((key, rest)) = line.split_once('=') else {
            return fail("expected key = \"value\"");
        };
        // between single quotes a command can have the others
        let rest = rest.trim();
        let quote = rest.chars().next().filter(|c| "\"'".contains(*c));
        let Some((value, after)) = quote.and_then(|q| rest[1..].split_once(q)) else {
            return fail("expected a value between quotes");
        };
        if !(after.trim().is_empty() || after.trim().starts_with('#')) {
            return fail("unexpected text after the value");
        }
        let key = key.trim();
        if out.iter().any(|e| e.section == section && e.key == key) {
            return fail(&format!("'{key}' is repeated"));
        }
        out.push(Entry { line: number, section, key, value });
    }
    Ok(out)
}

/// `[name]`, also with a comment after it.
fn section_of(line: &str) -> Option<&str> {
    let (name, after) = line.trim().strip_prefix('[')?.split_once(']')?;
    (after.trim().is_empty() || after.trim().starts_with('#')).then(|| name.trim())
}

fn parse(text: &str, root: &Path) -> Result<Project, String> {
    let (mut name, mut entry) = (None, ENTRY.to_string());
    let mut dependencies = BTreeMap::new();
    let mut link = BTreeMap::new();
    let mut scripts = BTreeMap::new();
    for e in entries(text)? {
        let fail = |message: String| Err(format!("{}: {message}", e.line));
        match (e.section, e.key) {
            ("", "name") => {
                if let Err(e) = check_name(e.value) {
                    return fail(e);
                }
                name = Some(e.value.to_string());
            }
            ("", "entry") => entry = e.value.to_string(),
            ("", "version") => {}
            ("", other) => return fail(format!("unknown key '{other}' (name, version, entry)")),
            ("dependencies", package) => {
                if let Err(e) = check_name(package) {
                    return fail(e);
                }
                dependencies.insert(package.to_string(), e.value.to_string());
            }
            ("link", library) => {
                // it becomes part of a path and of the arguments of the linker, such as `stdc++`
                let valid = library.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && library.chars().all(|c| c.is_ascii_alphanumeric() || "-_+.".contains(c));
                if !valid {
                    return fail(format!("invalid library name '{library}'"));
                }
                link.insert(library.to_string(), e.value.to_string());
            }
            ("scripts", script) => {
                if let Err(e) = check_name(script) {
                    return fail(e.replace("project", "script"));
                }
                if super::cli::COMMANDS.contains(&script) {
                    return fail(format!("'{script}' is a command of fogu: choose another name for the script"));
                }
                scripts.insert(script.to_string(), e.value.to_string());
            }
            (other, _) => return fail(format!("unknown section '[{other}]' (dependencies, link, scripts)")),
        }
    }
    let name = name.ok_or("1: missing 'name'")?;
    Ok(Project { root: root.to_path_buf(), name, entry: root.join(entry), dependencies, link, scripts })
}

/// The text of `fogu.toml` with one dependency more, changed, or less; the rest stays as the person wrote it.
pub fn set_dependency(text: &str, name: &str, source: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let new = source.map(|s| format!("{name} = \"{s}\""));
    let mut inside = false;
    // where a new line goes: after the last dependency
    let mut last = None;
    for i in 0..lines.len() {
        if let Some(section) = section_of(&lines[i]) {
            inside = section == "dependencies";
        } else if inside && lines[i].split_once('=').is_some_and(|(key, _)| key.trim() == name) {
            match new {
                Some(line) => lines[i] = line,
                None => drop(lines.remove(i)),
            }
            return lines.join("\n") + "\n";
        }
        if inside && !lines[i].trim().is_empty() {
            last = Some(i);
        }
    }
    if let Some(line) = new {
        match last {
            Some(i) => lines.insert(i + 1, line),
            None => lines.extend([String::new(), "[dependencies]".to_string(), line]),
        }
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_manifest() {
        let p = parse("# app\nname = \"hello\" # here\nversion = \"0.1.0\"\nentry = \"app.fg\"\n", Path::new("/p")).unwrap();
        assert_eq!(p.entry, Path::new("/p/app.fg"));
        assert_eq!(p.executable(None), Path::new("/p/build/hello").with_extension(std::env::consts::EXE_EXTENSION));
        assert_eq!(parse("name = \"a\"", Path::new("/p")).unwrap().entry, Path::new("/p/src/main.fg"));
    }

    #[test]
    fn rejects_bad_manifests_with_the_line() {
        let err = |text: &str| parse(text, Path::new("/p")).unwrap_err();
        assert!(err("").contains("missing 'name'"));
        assert!(err("name = \"a\"\nnam = \"b\"").starts_with("2: unknown key"));
        assert!(err("name = hello").contains("between quotes"));
        assert!(err("name = \"../x\"").contains("invalid project name"));
        assert!(err("name").contains("expected key"));
    }

    #[test]
    fn edits_the_dependencies() {
        let text = "name = \"a\" # mine\n";
        let one = set_dependency(text, "x", Some("./x"));
        assert_eq!(one, "name = \"a\" # mine\n\n[dependencies]\nx = \"./x\"\n");
        let two = set_dependency(&one, "y", Some("./y"));
        assert_eq!(two, "name = \"a\" # mine\n\n[dependencies]\nx = \"./x\"\ny = \"./y\"\n");
        assert_eq!(set_dependency(&two, "x", Some("./z")), two.replace("./x", "./z"));
        assert_eq!(set_dependency(&two, "y", None), one);
        // the same key outside the section is another thing
        assert_eq!(set_dependency(&one, "name", None), one);
        let p = parse(&two, Path::new("/p")).unwrap();
        assert_eq!(p.dependencies["y"], "./y");
        assert!(parse("name = \"a\"\n[dependencies]\nx = \"1\"\nx = \"2\"", Path::new("/p")).unwrap_err().starts_with("4: 'x' is repeated"));
        assert!(parse("name = \"a\"\n[deps]\nx = \"1\"", Path::new("/p")).unwrap_err().contains("unknown section"));
    }

    #[test]
    fn scripts() {
        let p = parse("name = \"a\"\n[scripts]\ndev = \"fogu run --watch\"\nsay = 'echo \"a b\"' # x\n", Path::new("/p")).unwrap();
        assert_eq!((p.scripts["dev"].as_str(), p.scripts["say"].as_str()), ("fogu run --watch", "echo \"a b\""));
        assert!(parse("name = \"a\"\n[scripts]\ntest = \"x\"", Path::new("/p")).unwrap_err().starts_with("3: 'test' is a command"));
        assert!(parse("name = \"a\"\n[scripts]\na b = \"x\"", Path::new("/p")).unwrap_err().starts_with("3: invalid script name"));
    }

    #[test]
    fn libraries() {
        let p = parse("name = \"a\"\n[link]\nstdc++ = \"system\"\nx = \"./x.c\"\n", Path::new("/p")).unwrap();
        assert_eq!((p.link["stdc++"].as_str(), p.link["x"].as_str()), ("system", "./x.c"));
        for bad in ["-x", "a b", "../x", ""] {
            assert!(parse(&format!("name = \"a\"\n[link]\n{bad} = \"system\""), Path::new("/p")).unwrap_err().starts_with("3: invalid library name"), "{bad}");
        }
    }

    #[test]
    fn project_names() {
        for ok in ["a", "my-app", "my_app2"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "2x", "-a", "a b", "a/b", "ação", "a\"b"] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }
}
