//! `--i c,rust,go,zig`: a library in another language inside the project, ready to be called. Each one has its folder in
//! `native/`, a file of Fogu that calls it, and its line of `link` in `fogu.json`.

use super::json::Json;
use super::project::{self, MANIFEST};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Language {
    C,
    Rust,
    Go,
    Zig,
}
use Language::*;

pub const USAGE: &str = "usage: --i <languages>, with a comma between them: c, rust, go, zig";

impl Language {
    /// Also its folder, its line in `link` and what its functions begin with.
    pub fn name(self) -> &'static str {
        match self {
            C => "c",
            Rust => "rust",
            Go => "go",
            Zig => "zig",
        }
    }

    /// What `link` says.
    fn source(self) -> String {
        match self {
            // of Zig it takes a file
            Zig => "./native/zig/native.zig".into(),
            _ => format!("./native/{}", self.name()),
        }
    }

    fn files(self) -> &'static [(&'static str, &'static str)] {
        match self {
            C => &[
                ("native.h", "#include <stdint.h>\n\nint64_t c_add(int64_t a, int64_t b);\n"),
                ("native.c", "#include \"native.h\"\n\nint64_t c_add(int64_t a, int64_t b) { return a + b; }\n"),
            ],
            Rust => &[
                // `[workspace]`: it is not a part of another one that may be in a folder above
                ("Cargo.toml", "[package]\nname = \"native\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"),
                ("src/lib.rs", "#[no_mangle]\npub extern \"C\" fn rust_add(a: i64, b: i64) -> i64 {\n    a + b\n}\n"),
            ],
            Go => &[
                ("go.mod", "module native\n\ngo 1.21\n"),
                ("native.go", "package main\n\nimport \"C\"\n\n//export go_add\nfunc go_add(a int64, b int64) int64 { return a + b }\n\nfunc main() {}\n"),
            ],
            Zig => &[("native.zig", "export fn zig_add(a: i64, b: i64) i64 {\n    return a + b;\n}\n")],
        }
    }

    fn wrapper(self) -> String {
        let name = self.name();
        format!(
            "// What the program uses of `native/{name}`. Nobody checks that these types are the same as there.\n\
             extern fn {name}_add(a: int, b: int): int\n\n\
             export fn add(a: int, b: int): int {{\n    unsafe {{ return {name}_add(a, b) }}\n}}\n"
        )
    }

    /// What is missing in this machine to build it.
    fn missing(self) -> Option<&'static str> {
        let runs = |tool: &str, argument: &str| Command::new(tool).arg(argument).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        let (there, needs) = match self {
            C => (true, ""),
            Rust => (runs("cargo", "--version"), "Rust needs `cargo`: https://rustup.rs"),
            Go => (runs("go", "version"), "Go needs `go`: https://go.dev/dl"),
            Zig => (runs("zig", "version"), "Zig needs `zig`: https://ziglang.org/download"),
        };
        if !there {
            return Some(needs);
        }
        super::toolchain::find().is_err().then_some("this needs a C compiler, which also links the program: cc, clang or gcc")
    }
}

/// Takes `--i c,rust` (or `--i=c`, `--interop`) out of the arguments. `None`: it is not there.
pub fn take(args: &mut Vec<String>) -> Result<Option<Vec<Language>>, String> {
    let mut found: Option<Vec<Language>> = None;
    let mut i = 0;
    while i < args.len() {
        let (flag, value) = args[i].split_once('=').map_or((args[i].as_str(), None), |(f, v)| (f, Some(v.to_string())));
        if flag != "--i" && flag != "--interop" {
            i += 1;
            continue;
        }
        let joined = value.is_some();
        let value = value.or_else(|| args.get(i + 1).cloned()).ok_or(USAGE)?;
        let all = found.get_or_insert_default();
        for name in value.split(',').map(str::trim) {
            let language = [C, Rust, Go, Zig].into_iter().find(|l| l.name().eq_ignore_ascii_case(name));
            let language = language.ok_or_else(|| format!("unknown language '{name}'\n{USAGE}"))?;
            if !all.contains(&language) {
                all.push(language);
            }
        }
        args.drain(i..=i + usize::from(!joined));
    }
    Ok(found)
}

/// `fogu --i <languages>`: in the project of this folder.
pub fn add(languages: &[Language]) -> Result<(), String> {
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let project = project::find(&here)?.ok_or_else(|| format!("this is not a project (no {MANIFEST}): use 'fogu init --i {}'", names(languages)))?;
    let languages = &write(&project.root, languages)?[..];
    if languages.is_empty() {
        println!("nothing to add");
        return Ok(());
    }
    let entry = project.entry.strip_prefix(&project.root).unwrap_or(&project.entry);
    let native = native_from(entry);
    println!("\nto use {}, in {}:\n", if languages.len() == 1 { "it" } else { "them" }, entry.display());
    for l in languages {
        println!("    import * as {0} from \"{native}/{0}\"", l.name());
    }
    println!();
    for l in languages {
        println!("    print({}.add(2, 3))", l.name());
    }
    Ok(())
}

/// The folder `native`, as an import of this file says it.
fn native_from(file: &Path) -> String {
    match file.parent().map_or(0, |p| p.components().count()) {
        0 => "./native".into(),
        up => format!("{}native", "../".repeat(up)),
    }
}

fn names(languages: &[Language]) -> String {
    languages.iter().map(|l| l.name()).collect::<Vec<_>>().join(",")
}

/// The program of a new project that has them.
pub fn entry(name: &str, file: &str, languages: &[Language]) -> String {
    let native = native_from(Path::new(file));
    let imports: String = languages.iter().map(|l| format!("import * as {0} from \"{native}/{0}\"\n", l.name())).collect();
    let calls: String = languages.iter().map(|l| format!("    print(\"{0}:\", {0}.add(2, 3))\n", l.name())).collect();
    format!("{imports}\nfn main() {{\n    print(\"Hello from {name}!\")\n{calls}}}\n")
}

/// It is an error if a file of these languages would be replaced.
pub fn free(root: &Path, languages: &[Language]) -> Result<(), String> {
    for l in languages {
        let folder = Path::new("native").join(l.name());
        for path in [folder.with_extension("fg"), folder] {
            if root.join(&path).exists() {
                let path = path.display().to_string().replace('\\', "/");
                return Err(format!("'{path}' already exists, and {MANIFEST} has no '{}' in \"link\": nothing was changed", l.name()));
            }
        }
    }
    Ok(())
}

/// Writes the files and `link`, and says which languages were added: one that `link` has stays as it is. Nothing is
/// written if a file would be replaced.
pub fn write(root: &Path, languages: &[Language]) -> Result<Vec<Language>, String> {
    let mut manifest = project::read_manifest(root)?.ok_or_else(|| format!("{}: there is no {MANIFEST}", root.display()))?;
    if manifest.get("link").is_some_and(|all| !matches!(all, Json::Object(_))) {
        return Err(format!("{MANIFEST}: \"link\" is not an object"));
    }
    let has = |l: &Language| manifest.get("link").and_then(|all| all.get(l.name())).is_some();
    let (kept, languages): (Vec<Language>, Vec<Language>) = languages.iter().partition(|l| has(l));
    free(root, &languages)?;
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    for l in &languages {
        // each library of Go has a whole runtime of its own
        if *l == Go {
            if let Some(Json::Object(all)) = manifest.get("link") {
                if let Some((name, _)) = all.iter().find(|(_, s)| s.text().is_some_and(|s| root.join(s).join("go.mod").is_file())) {
                    return Err(format!("a program has at most one library in Go, and this one has '{name}'"));
                }
            }
        }
        let folder = Path::new("native").join(l.name());
        files.extend(l.files().iter().map(|(file, text)| (folder.join(file), text.to_string())));
        files.push((folder.with_extension("fg"), l.wrapper()));
        *manifest.entry("link").entry(l.name()) = l.source().as_str().into();
    }
    for l in kept {
        println!("kept '{}': it is already in \"link\"", l.name());
    }
    if languages.is_empty() {
        return Ok(languages);
    }
    for (file, text) in &files {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap_or(root))
            .and_then(|_| std::fs::write(&path, text))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        println!("created {}", file.display().to_string().replace('\\', "/"));
    }
    // the last thing: until here the project is as it was
    let path = root.join(MANIFEST);
    std::fs::write(&path, manifest.pretty()).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("changed {MANIFEST}: \"link\" now has {}", names(&languages));
    for needs in languages.iter().filter_map(|l| l.missing()) {
        eprintln!("warning: {needs}");
    }
    Ok(languages)
}
