//! `fogu new`, `fogu init`, `fogu.json` and `fogu --compile`.

use super::integration::code;
use super::*;

/// `fogu` in another folder.
fn at(dir: &Path, args: &[&str]) -> Output {
    let fogu = fogu::driver::canonicalize(Path::new(FOGU)).unwrap();
    Command::new(fogu).args(args).current_dir(dir).output().unwrap()
}

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn a_new_project_runs_and_builds() {
    let dir = Scratch::new("project_new");
    let o = at(&dir.path(""), &["new", "hello"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert!(stdout(&o).contains("created project 'hello'") && stdout(&o).contains("fogu run"), "{}", stdout(&o));
    let root = dir.path("hello");
    let manifest = "{\n  \"name\": \"hello\",\n  \"version\": \"0.1.0\",\n  \"entry\": \"main.fg\",\n  \"scripts\": {\n    \"start\": \"fogu run main.fg\",\n    \"dev\": \"fogu --watch main.fg\",\n    \"compile\": \"fogu --compile main.fg\",\n    \"build:run\": \"fogu build run main.fg\"\n  },\n  \"dependencies\": {}\n}\n";
    assert_eq!(read(root.join("fogu.json")), manifest);
    assert!(read(root.join(".gitignore")).contains("\nbuild/\ndist/\n.env\n"));
    std::fs::create_dir(root.join("src")).unwrap();

    // the project is found from any of its folders
    for here in [root.clone(), root.join("src")] {
        for args in [&["build", "run"][..], &["run"], &["jit", "-O2"]] {
            let o = at(&here, args);
            assert_eq!((stdout(&o).as_str(), code(&o)), ("Hello from hello!\n", 0), "{args:?}: {}", stderr(&o));
        }
    }
    for (here, folder) in [(root.clone(), "."), (dir.path(""), "./hello"), (dir.path(""), "hello")] {
        assert_eq!(stdout(&at(&here, &[folder])), "Hello from hello!\n", "{folder}");
    }
    // the scripts that `fogu new` writes
    let o = at(&root, &["build:run"]);
    assert_eq!((stdout(&o).as_str(), code(&o)), ("Hello from hello!\n", 0), "build:run: {}", stderr(&o));
    let o = at(&root, &["compile"]);
    assert_eq!(code(&o), 0, "compile: {}", stderr(&o));
    let compiled = Command::new(root.join("dist/hello")).output().unwrap();
    assert_eq!(stdout(&compiled), "Hello from hello!\n");
    assert_eq!(code(&at(&root, &["check"])), 0);
    assert_eq!(code(&at(&root.join("src"), &["build"])), 0);
    let built = Command::new(root.join("build/hello")).output().unwrap();
    assert_eq!(stdout(&built), "Hello from hello!\n");

    // the second time there is something to lose
    let o = at(&dir.path(""), &["new", "hello"]);
    assert_eq!(code(&o), 1);
    assert!(stderr(&o).contains("'hello' already exists"), "{}", stderr(&o));
}

#[test]
fn init_keeps_the_files_that_exist() {
    let dir = Scratch::new("project_init");
    let root = dir.path("my.app");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let mine = "fn main() { print(\"mine\") }\n";
    std::fs::write(root.join("src/main.fg"), mine).unwrap();
    let o = at(&root, &["init"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert!(stdout(&o).contains("kept src/main.fg") && read(root.join("fogu.json")).contains("\"entry\": \"src/main.fg\"") && stdout(&o).contains("'my.app'"), "{}", stdout(&o));
    assert_eq!(read(root.join("src/main.fg")), mine);
    assert_eq!(stdout(&at(&root, &["run"])), "mine\n");

    let o = at(&root, &["init"]);
    assert_eq!(code(&o), 1);
    assert!(stderr(&o).contains("already has a fogu.json"), "{}", stderr(&o));
}

/// `--abi`: a new project with C, which runs, and the same in one that has files and a `link` of its own.
#[test]
fn interop_is_ready_to_be_called() {
    let dir = Scratch::new("project_interop");
    let o = at(&dir.path(""), &["new", "app", "--abi", "c"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let root = dir.path("app");
    assert!(read(root.join("fogu.json")).contains("\"link\": {\n    \"c\": \"./native/c\"\n  }"), "{}", read(root.join("fogu.json")));
    for args in [&["run"][..], &["build", "run"]] {
        let o = at(&root, args);
        assert_eq!((stdout(&o).as_str(), code(&o)), ("Hello from app!\nc: 5\n", 0), "{args:?}: {}", stderr(&o));
    }

    // what exists stays: the keys of the manifest, its order, and the program
    let old = dir.path("old");
    std::fs::create_dir_all(old.join("src")).unwrap();
    let main = "extern fn mine(): int\nfn main() { unsafe { print(mine()) } }\n";
    std::fs::write(old.join("src/main.fg"), main).unwrap();
    std::fs::write(old.join("mine.c"), "long long mine(void) { return 7; }\n").unwrap();
    std::fs::write(old.join("fogu.json"), "{ \"name\": \"old\", \"other\": 1, \"entry\": \"src/main.fg\", \"link\": { \"mine\": \"./mine.c\" } }").unwrap();
    for (args, language) in [(&["--abi", "c"][..], "c"), (&["init", "--abi=zig"], "zig"), (&["--abi", "rust, go"], "rust")] {
        // the folder of `init` is that of the project, and the others find it
        let o = at(&if args[0] == "init" { old.clone() } else { old.join("src") }, args);
        assert_eq!(code(&o), 0, "{args:?}: {}", stderr(&o));
        assert!(stdout(&o).contains(&format!("import * as {language} from \"../native/{language}\"")), "{}", stdout(&o));
    }
    let manifest = read(old.join("fogu.json"));
    let places: Vec<_> = ["\"name\"", "\"other\": 1", "\"mine\": \"./mine.c\"", "\"c\"", "\"zig\": \"./native/zig/native.zig\"", "\"rust\"", "\"go\""].iter().map(|k| manifest.find(k)).collect();
    assert!(places.iter().all(Option::is_some) && places.is_sorted(), "{manifest}");
    assert_eq!(read(old.join("src/main.fg")), main);

    // and nothing is written over
    std::fs::write(old.join("native/c/native.c"), "mine").unwrap();
    for (args, message) in [
        (&["--abi", "cobol"][..], "unknown language 'cobol'"),
        (&["--abi"], "usage: --abi <languages>"),
        (&["--abi", "c", "x"], "unknown argument 'x'"),
    ] {
        let o = at(&old, args);
        assert_eq!(code(&o), 1, "{args:?}");
        assert!(stderr(&o).contains(message), "{args:?}: {}", stderr(&o));
    }
    assert_eq!(read(old.join("native/c/native.c")), "mine");
    assert_eq!(read(old.join("fogu.json")), manifest);
    let o = at(&old, &["--abi", "c,zig"]);
    assert_eq!((code(&o), stdout(&o).contains("kept 'c'"), stdout(&o).contains("nothing to add")), (0, true, true), "{}", stdout(&o));
    assert_eq!(read(old.join("native/c/native.c")), "mine");
    assert_eq!(read(old.join("fogu.json")), manifest);

    // the one that it has stays, and the other is added
    let o = at(&root, &["init", "--abi", "c,zig"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert!(stdout(&o).contains("kept 'c'") && stdout(&o).contains("created native/zig.fg"), "{}", stdout(&o));

    // a folder that is not of the command: not even the project is written
    let half = dir.path("half");
    std::fs::create_dir_all(half.join("native/c")).unwrap();
    let o = at(&half, &["init", "-y", "--abi", "rust,c"]);
    assert!(code(&o) == 1 && stderr(&o).contains("'native/c' already exists"), "{}", stderr(&o));
    assert_eq!(std::fs::read_dir(&half).unwrap().count(), 1);

    let o = at(&dir.path(""), &["--abi", "c"]);
    assert!(stderr(&o).contains("this is not a project"), "{}", stderr(&o));
}

#[test]
fn project_mistakes_are_reported() {
    let dir = Scratch::new("project_errors");
    let root = dir.path("");
    for (args, message) in [
        (&["new"][..], "usage: fogu new <name> [--lib] [--abi c,rust,go,zig]"),
        (&["new", "a", "b"], "usage: fogu new <name> [--lib] [--abi c,rust,go,zig]"),
        (&["new", "2x"], "invalid project name '2x'"),
        (&["new", "--help"], "invalid project name"),
        (&["init", "x"], "usage: fogu init"),
    ] {
        let o = at(&root, args);
        assert_eq!(code(&o), 1, "{args:?}");
        assert!(stderr(&o).contains(message), "{args:?}: {}", stderr(&o));
    }
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "nothing was created");

    for (text, message) in [
        ("{\n  \"name\": \"p\",\n}", "fogu.json:3:1: unexpected ',' before '}'"),
        ("[]", "fogu.json: expected an object"),
        ("{\"entry\": 1}", "fogu.json: \"entry\" must be a text"),
    ] {
        dir.write("fogu.json", text);
        let o = at(&root, &["run"]);
        assert_eq!(code(&o), 2);
        assert!(stderr(&o).contains(message), "{}", stderr(&o));
    }
    // the project files of before
    std::fs::remove_file(dir.path("fogu.json")).unwrap();
    for old in ["fogu.toml", "be.toml"] {
        dir.write(old, "name = \"p\"\n");
        for args in [&["run"][..], &["--compile"], &["install"], &["."], &["dev"]] {
            let o = at(&root, args);
            assert_ne!(code(&o), 0, "{args:?}");
            assert!(stderr(&o).contains(&format!("{old}: the project file is now fogu.json")), "{args:?}: {}", stderr(&o));
        }
        std::fs::remove_file(dir.path(old)).unwrap();
    }
    dir.write("fogu.toml", "");

    // a file on the command line does not need the project
    dir.write("p.fg", "fn main() { print(1) }\n");
    assert_eq!(stdout(&at(&root, &["jit", "p.fg"])), "1\n");
}

/// What the editors use.
#[test]
fn check_as_json() {
    let dir = Scratch::new("check_json");
    let root = dir.path("");
    let check = |args: &[&str], text: &str| {
        let mut command = Command::new(fogu::driver::canonicalize(Path::new(FOGU)).unwrap());
        let mut child = command
            .args(["check", "--json", "--stdin"])
            .args(args)
            .current_dir(&root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), text.as_bytes()).unwrap();
        let o = child.wait_with_output().unwrap();
        (code(&o), stdout(&o))
    };
    assert_eq!(check(&["new.fg"], "fn main() { }\n"), (0, String::new()));
    let (status, text) = check(&["new.fg"], "fn main() {\n    print(\"😀é\", \"x\" - 1)\n}\n");
    assert_eq!(status, 1);
    assert!(text.starts_with("{\"file\":\"new.fg\",\"line\":2,\"column\":18,\"endLine\":2,"), "{text}");
    // a module has no `main`
    assert_eq!(check(&["--lib", "m.fg"], "export fn f(): int { return 1 }\n"), (0, String::new()));
    // an exported error is for the importers to check
    assert_eq!(check(&["--lib", "m.fg"], "export const NotFound = error(\"not found\")\n"), (0, String::new()));
    let (_, text) = check(&["--lib", "m.fg"], "export fn f(): int { return \"a\\\\b\" }\n");
    assert!(text.contains("\"line\":1"), "{text}");
    // an error in an imported file says which one
    dir.write("bad.fg", "export fn f(): int { return true }\n");
    let (_, text) = check(&["new.fg"], "import { f } from \"./bad\"\nfn main() { print(f()) }\n");
    assert!(text.contains("\"file\":\"bad.fg\",\"line\":1"), "{text}");
    let o = at(&root, &["run", "--json", "new.fg"]);
    assert!(stderr(&o).contains("`--json` is only for `fogu check`"), "{}", stderr(&o));
}

/// Every target, on every system: without a C compiler for it the object file is already possible.
#[test]
fn targets() {
    let dir = Scratch::new("targets");
    std::fs::write(dir.path("a.fg"), "fn main() { print(\"hi\") }\n").unwrap();
    let cases: [(&str, &[u8]); 8] = [
        ("x86_64-unknown-linux-musl", b"\x7fELF"),
        ("aarch64-unknown-linux-musl", b"\x7fELF"),
        ("x86_64-unknown-linux-gnu", b"\x7fELF"),
        ("aarch64-unknown-linux-gnu", b"\x7fELF"),
        ("x86_64-apple-darwin", b"\xcf\xfa\xed\xfe\x07"),
        ("aarch64-apple-darwin", b"\xcf\xfa\xed\xfe\x0c"),
        ("x86_64-pc-windows-gnu", b"\x64\x86"),
        ("wasm32-wasi", b"\0asm"),
    ];
    for (target, magic) in cases {
        let o = at(&dir.path(""), &["build", "a.fg", "--target", target, "--emit", "obj", "-o", "a.o"]);
        assert!(o.status.success(), "{target}: {}", stderr(&o));
        assert!(std::fs::read(dir.path("a.o")).unwrap().starts_with(magic), "{target}");
    }
    for (arguments, message) in [
        (["build", "a.fg", "--target", "sparc"], "unknown target `sparc`"),
        (["run", "a.fg", "--target", "linux-x86_64"], "only for `fogu build`"),
    ] {
        let o = at(&dir.path(""), &arguments);
        assert!(!o.status.success() && stderr(&o).contains(message), "{arguments:?}");
    }
}

/// The executable to distribute, for this system and, without linking, the mistakes.
#[test]
fn compile() {
    let dir = Scratch::new("compile");
    let root = dir.path("");
    dir.write("fogu.json", "{ \"name\": \"my app\", \"more\": true }");
    dir.write("main.fg", "import * as process from \"fogu:process\"\nfn main() { print(\"hi\", process.args) }\n");
    let built = |file: &str| {
        let file = dir.path(file).with_extension(std::env::consts::EXE_EXTENSION);
        let o = Command::new(&file).args(["a", "--version"]).output().unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        assert_eq!(stdout(&o).trim_end(), "hi [a, --version]");
        std::fs::remove_file(file).unwrap();
    };
    for (args, file) in [
        (&["--compile"][..], "dist/my-app"),
        (&["--compile", "main.fg", "-O0"], "dist/my-app"),
        (&["--compile", ".", "-o", "out"], "out/my-app"),
        (&["build", "--compile", "--outdir", "out/deep"], "out/deep/my-app"),
    ] {
        let o = at(&root, args);
        assert_eq!(code(&o), 0, "{args:?}: {}", stderr(&o));
        assert!(stdout(&o).starts_with("built "), "{args:?}: {}", stdout(&o));
        built(file);
    }
    // only the executable is left
    assert_eq!(std::fs::read_dir(dir.path("dist")).unwrap().count(), 0);
    // without a project, the name of the file
    std::fs::remove_file(dir.path("fogu.json")).unwrap();
    assert_eq!(code(&at(&root, &["--compile", "main.fg"])), 0);
    built("dist/main");

    let o = at(&root, &["build", "--targets"]);
    assert!(stdout(&o).contains("linux-arm64") && stdout(&o).contains("this machine"), "{}", stdout(&o));
    let fails = |args: &[&str], message: &str| {
        let o = at(&root, args);
        assert_ne!(code(&o), 0, "{args:?}");
        assert!(stderr(&o).contains(message), "{args:?}: {}", stderr(&o));
    };
    fails(&["--compile"], "this is not a project");
    fails(&["--compile", "other.fg"], "other.fg:");
    fails(&["--compile", "out"], "'out' is not a project");
    fails(&["--compile", "main.fg", "--target", "sparc"], "unknown target `sparc`");
    fails(&["--compile", "main.fg", "--target"], "`--target` needs a value");
    fails(&["--compile", "main.fg", "--emit", "asm"], "unknown option `--emit`");
    fails(&["--compile", "main.fg", "--embed"], "`--embed` needs a value");
    fails(&["--compile", "main.fg", "--start-type", "never"], "unknown start type");
    dir.write("fogu.json", "{ \"embed\": [1] }");
    fails(&["--compile"], "\"embed\" must be a list of files");
    dir.write("fogu.json", "{ \"service\": { \"nam\": 1 } }");
    fails(&["--compile"], "fogu.json: \"nam\", in \"service\"");
    dir.write("fogu.json", "{ \"entry\": \"lib.fg\" }");
    fails(&["--compile"], "is a library");
}

/// The place of an error is the same from any folder, and does not have those of who compiled the program.
#[test]
fn the_place_of_an_error_does_not_depend_on_the_folder() {
    let dir = Scratch::new("place_of_error");
    for folder in ["src", "lib", "alone"] {
        std::fs::create_dir(dir.path(folder)).unwrap();
    }
    dir.write("fogu.json", r#"{ "name": "places", "version": "0.1.0", "entry": "src/main.fg" }"#);
    dir.write("src/main.fg", "import { f } from \"../lib/f\"\nfn main() {\n    f()?\n}\n");
    dir.write("lib/f.fg", "\nexport fn f(): (int, error) { return nil, error(\"x\") }\n");
    let run = |folder: &str, args: &[&str]| stderr(&at(&dir.path(folder), args)).replace('\r', "");
    let full = dir.path("src/main.fg");
    let full = full.to_str().unwrap();
    for (folder, args) in [("", &["run"][..]), ("", &["run", "src/main.fg"]), ("src", &["run", "main.fg"]), ("lib", &["run", full]), ("alone", &["build", "run", "-O2", full])] {
        assert_eq!(run(folder, args), "error: x\n  at lib/f.fg:2\n", "{args:?} from '{folder}'");
    }
}

/// A PNG as far as `fogu` reads it: the size and the kind of pixels, and its chunks.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    fogu::driver::resources::png_for_tests(width, height, 8, 6)
}

/// The images of the icon of Fogu, from the smallest to the largest.
fn default_icon() -> Vec<Vec<u8>> {
    let icon = fogu::driver::app::default_icon().unwrap();
    icon.images.into_iter().map(|i| i.data).collect()
}

/// A Windows executable has the icon of Fogu, that of its project, or none; and the name of `app`. Elsewhere
/// with zig, which links for Windows.
#[test]
fn windows_executables_have_an_icon() {
    let zig = Command::new("zig").arg("version").output().is_ok_and(|o| o.status.success());
    let ready = fogu::driver::prebuilt::files("x86_64-pc-windows-gnu", false).is_ok();
    if !cfg!(windows) && !(zig && ready) {
        eprintln!("skipped: no zig, or a compiler without the library for Windows");
        return;
    }
    let dir = Scratch::new("windows_icon");
    let root = dir.path("");
    dir.write("main.fg", "fn main() { print(\"hi\") }\n");
    // a PNG of 256 pixels, and an .ico with only one bitmap of 32
    let png = default_icon().pop().unwrap();
    std::fs::write(dir.path("icon.png"), &png).unwrap();
    let mut bitmap = 40u32.to_le_bytes().to_vec();
    bitmap.extend([32, 0, 0, 0, 64, 0, 0, 0, 1, 0, 32, 0]);
    bitmap.resize(40, 0);
    bitmap.resize(40 + 32 * 32 * 4 + 32 * 4, 0x7f);
    let mut ico = vec![0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 32, 0];
    ico.extend((bitmap.len() as u32).to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    ico.extend(&bitmap);
    std::fs::write(dir.path("icon.ico"), &ico).unwrap();

    let windows: &[&str] = if cfg!(windows) { &[] } else { &["--target", "windows-x64"] };
    let exe = if cfg!(windows) { "dist/hello.exe" } else { "dist/hello-windows-x64.exe" };
    for (app, icon, title) in [
        ("", Some(default_icon()), false),
        (r#", "app": {"icon": true}"#, Some(default_icon()), false),
        (r#", "app": {"name": "Hello App", "icon": "icon.png"}"#, Some(vec![png.clone()]), true),
        (r#", "app": {"icon": "icon.ico"}"#, Some(vec![bitmap.clone()]), false),
        (r#", "app": {"icon": false}"#, None, false),
    ] {
        dir.write("fogu.json", &format!(r#"{{"name": "hello", "version": "1.2.0"{app}}}"#));
        let o = at(&root, &[&["--compile"][..], windows].concat());
        assert_eq!(code(&o), 0, "{app}: {}", stderr(&o));
        assert!(!stderr(&o).contains("note:"), "{app}: {}", stderr(&o));
        let bytes = std::fs::read(dir.path(exe)).unwrap();
        assert_eq!(fogu::driver::resources::icon_of_pe(&bytes).unwrap(), icon, "{app}");
        let all = fogu::driver::resources::read_pe(&bytes).unwrap();
        let version = all.iter().find(|(kind, _, _)| *kind == 16).map(|(_, _, data)| data);
        let text = version.map(|v| String::from_utf16_lossy(&v.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()));
        assert_eq!(text.is_some_and(|t| t.contains("Hello App") && t.contains(exe.trim_start_matches("dist/"))), title, "{app}");
        // only the executable is left
        assert_eq!(std::fs::read_dir(dir.path("dist")).unwrap().count(), 1, "{app}");
    }
    // a file without a project, with `fogu build`
    std::fs::remove_file(dir.path("fogu.json")).unwrap();
    let o = at(&root, &[&["build", "main.fg", "-o", "single"][..], windows].concat());
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let bytes = std::fs::read(dir.path("single.exe")).unwrap();
    assert_eq!(fogu::driver::resources::icon_of_pe(&bytes).unwrap(), Some(default_icon()));
}

/// The icon of a project is checked on every system, before anything is compiled.
#[test]
fn bad_icons_are_errors() {
    let dir = Scratch::new("bad_icons");
    let root = dir.path("");
    dir.write("main.fg", "fn main() { print(\"hi\") }\n");
    std::fs::write(dir.path("wide.png"), png_header(256, 128)).unwrap();
    std::fs::write(dir.path("small.png"), png_header(64, 64)).unwrap();
    std::fs::write(dir.path("icon.gif"), b"GIF89a\x01\x00\x01\x00").unwrap();
    for (app, message) in [
        (r#""missing.png""#, "fogu.json: \"app\": \"icon\": missing.png: "),
        (r#""wide.png""#, "the image is 256 x 128: an icon is square"),
        (r#""small.png""#, "the image is 64 x 64: too small"),
        (r#""icon.gif""#, "not a PNG nor an ICO file"),
        ("1", "\"icon\", in \"app\", must be the path of a .png or .ico file, or false"),
        (r#""/etc/hosts""#, "the icon is a path relative to fogu.json, inside the project"),
        (r#""../outside.png""#, "inside the project, and this one is in"),
        (r#""small.png", "name": "  ""#, "\"name\", in \"app\", must not be empty"),
        (r#"false, "name": "Hello"}, "version": "1.2.65536", "x": {"#, "a number of a Windows version is at most 65535"),
    ] {
        std::fs::write(dir.path("../outside.png"), png_header(256, 256)).unwrap();
        dir.write("fogu.json", &format!(r#"{{"name": "hello", "app": {{"icon": {app}}}}}"#));
        for args in [&["build"][..], &["--compile"], &["build", "--target", "windows-x64"], &["build", "main.fg", "--target", "linux-x64"]] {
            let o = at(&root, args);
            assert_ne!(code(&o), 0, "{app} {args:?}");
            assert!(stderr(&o).contains(message), "{app} {args:?}: {}", stderr(&o));
        }
    }
    let _ = std::fs::remove_file(dir.path("../outside.png"));
}

/// On macOS and Linux an executable has no place for an icon: the same file with or without `app`.
#[test]
fn other_systems_do_not_change() {
    if cfg!(windows) {
        return;
    }
    let dir = Scratch::new("no_icon_elsewhere");
    let root = dir.path("");
    dir.write("main.fg", "fn main() { print(\"hi\") }\n");
    std::fs::write(dir.path("icon.png"), default_icon().pop().unwrap()).unwrap();
    let mut targets = vec![None];
    if Command::new("zig").arg("version").output().is_ok_and(|o| o.status.success()) {
        targets.push(Some("linux-x64"));
    }
    for target in targets {
        let mut built = Vec::new();
        for app in ["", r#", "app": {"name": "Hello App", "icon": "icon.png"}"#, r#", "app": {"icon": false}"#] {
            dir.write("fogu.json", &format!(r#"{{"name": "hello"{app}}}"#));
            let mut args = vec!["build", "main.fg", "-o", "hello"];
            args.extend(target.iter().flat_map(|t| ["--target", t]));
            let o = at(&root, &args);
            assert_eq!(code(&o), 0, "{target:?} {app}: {}", stderr(&o));
            // said once, when the project chose an icon
            assert_eq!(stderr(&o).contains("note: the icon of \"app\" only goes into Windows executables"), app.contains("png"), "{}", stderr(&o));
            built.push(std::fs::read(dir.path("hello")).unwrap());
        }
        assert!(built.iter().all(|b| *b == built[0]), "{target:?}");
    }
}

/// `fogu.exe` has the icon of the toolchain and its version (`build.rs`).
#[test]
fn the_toolchain_has_its_icon() {
    if !cfg!(windows) {
        return;
    }
    let bytes = std::fs::read(FOGU).unwrap();
    let file = std::fs::read(root().join("assets/branding/fogu/toolchain/fogu-toolchain.ico")).unwrap();
    let icon = fogu::driver::resources::Icon::read(&file).unwrap();
    let images: Vec<_> = icon.images.into_iter().map(|i| i.data).collect();
    assert_eq!(fogu::driver::resources::icon_of_pe(&bytes).unwrap(), Some(images));
    assert!(fogu::driver::resources::read_pe(&bytes).unwrap().iter().any(|(kind, _, _)| *kind == 16));
}
