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

#[test]
fn project_mistakes_are_reported() {
    let dir = Scratch::new("project_errors");
    let root = dir.path("");
    for (args, message) in [
        (&["new"][..], "usage: fogu new <name> [--lib]"),
        (&["new", "a", "b"], "usage: fogu new <name> [--lib]"),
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
    let cases: [(&str, &[u8]); 7] = [
        ("x86_64-unknown-linux-musl", b"\x7fELF"),
        ("aarch64-unknown-linux-musl", b"\x7fELF"),
        ("x86_64-unknown-linux-gnu", b"\x7fELF"),
        ("aarch64-unknown-linux-gnu", b"\x7fELF"),
        ("x86_64-apple-darwin", b"\xcf\xfa\xed\xfe\x07"),
        ("aarch64-apple-darwin", b"\xcf\xfa\xed\xfe\x0c"),
        ("x86_64-pc-windows-gnu", b"\x64\x86"),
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
    fails(&["--compile", "main.fg", "--target", "wasm"], "unknown target `wasm`");
    fails(&["--compile", "main.fg", "--target"], "`--target` needs a value");
    fails(&["--compile", "main.fg", "--emit", "asm"], "unknown option `--emit`");
    fails(&["--compile", "main.fg", "--embed", "x"], "do not exist yet");
    fails(&["--compile", "main.fg", "--start-type", "never"], "unknown start type");
    dir.write("fogu.json", "{ \"embed\": [\"public\"] }");
    fails(&["--compile"], "do not exist yet");
    dir.write("fogu.json", "{ \"service\": { \"nam\": 1 } }");
    fails(&["--compile"], "fogu.json: \"nam\", in \"service\"");
    dir.write("fogu.json", "{ \"entry\": \"lib.fg\" }");
    fails(&["--compile"], "is a library");
}

/// `"compiler": {"implicit_variables": true}`: `x = 3` declares `x` (see "Implicit declaration" in the specification).
#[test]
fn implicit_variables_follow_fogu_json() {
    let dir = Scratch::new("implicit");
    let root = dir.path("");
    dir.write("main.fg", "fn main() {\n    x = 3\n    print(x)\n}\n");
    let note = "an assignment only declares a variable with \"implicit_variables\": true in the \"compiler\" object of fogu.json";

    // off when the project does not say, with a note; off without a note when it says so
    for (manifest, with_note) in [("{}", true), (r#"{"compiler": {}}"#, true), (r#"{"compiler": {"implicit_variables": false}}"#, false)] {
        dir.write("fogu.json", manifest);
        let o = at(&root, &["jit", "main.fg"]);
        assert_eq!(code(&o), 1, "{manifest}");
        assert!(stderr(&o).starts_with("error: undefined variable 'x'\n"), "{manifest}: {}", stderr(&o));
        assert_eq!(stderr(&o).contains(note), with_note, "{manifest}: {}", stderr(&o));
    }

    // on: the warning is in the format of the errors, and the exit code does not change
    dir.write("fogu.json", r#"{"name": "p", "compiler": {"implicit_variables": true, "mine": 1}}"#);
    let warning = "warning: 'x' is a new variable\n --> main.fg:2:5\n  |\n2 |     x = 3\n  |     ^\n  = note: assigning to a name that does not exist declares it; write `let x = ...` to declare it on purpose\n\n";
    for args in [&["jit", "main.fg"][..], &["run"], &["build", "run", "main.fg"]] {
        let o = at(&root, args);
        assert_eq!((code(&o), stdout(&o).as_str()), (0, "3\n"), "{args:?}: {}", stderr(&o));
        assert!(stderr(&o).starts_with(warning), "{args:?}: {}", stderr(&o));
    }
    let o = at(&root, &["check", "main.fg"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert!(stderr(&o).starts_with(warning), "{}", stderr(&o));
    dir.write("fogu.json", r#"{"compiler": {"implicit_variables": true, "warn_implicit_variables": false}}"#);
    let o = at(&root, &["jit", "main.fg"]);
    assert_eq!((code(&o), stdout(&o).as_str(), stderr(&o).as_str()), (0, "3\n", ""));
    // a file outside the project has it off, and so does code given on the command line
    let outside = Scratch::new("implicit_outside");
    outside.write("main.fg", "fn main() {\n    x = 3\n    print(x)\n}\n");
    assert_eq!(code(&at(&outside.path(""), &["jit", "main.fg"])), 1);
    assert_eq!(code(&at(&root, &["-e", "x = 3 print(x)"])), 1);

    // mistakes in the "compiler" object
    for (manifest, message) in [
        (r#"{"compiler": true}"#, "\"compiler\" must be an object"),
        (r#"{"compiler": {"implicit_variables": "yes"}}"#, "\"implicit_variables\", in \"compiler\", must be true or false"),
        (r#"{"compiler": {"warn_implicit_variables": 0}}"#, "\"warn_implicit_variables\", in \"compiler\", must be true or false"),
    ] {
        dir.write("fogu.json", manifest);
        let o = at(&root, &["run"]);
        assert_eq!(code(&o), 2, "{manifest}");
        assert!(stderr(&o).contains(message), "{manifest}: {}", stderr(&o));
        let o = at(&root, &["jit", "main.fg"]);
        assert_eq!(code(&o), 1, "{manifest}");
        assert!(stderr(&o).contains(message) && stderr(&o).contains("fogu.json"), "{manifest}: {}", stderr(&o));
    }
}

/// `fogu check --json`: the error first, as before, then the warnings, with `severity`.
#[test]
fn warnings_as_json() {
    let dir = Scratch::new("implicit_json");
    let root = dir.path("");
    dir.write("fogu.json", r#"{"compiler": {"implicit_variables": true}}"#);
    let text = "fn main() {\n    counter = 0\n    couter = 1\n    print(counter, couter)\n}\n";
    dir.write("main.fg", text);
    let lines = |o: &Output| stdout(o).lines().map(String::from).collect::<Vec<_>>();
    let note = "\"note\":\"assigning to a name that does not exist declares it; write `let counter = ...` to declare it on purpose\"";
    let first = format!("{{\"file\":\"main.fg\",\"line\":2,\"column\":5,\"endLine\":2,\"endColumn\":12,\"message\":\"'counter' is a new variable\",{note},\"severity\":\"warning\"}}");
    let o = at(&root, &["check", "--json", "main.fg"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let found = lines(&o);
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[0], first);
    assert!(found[1].contains("\"line\":3,\"column\":5,") && found[1].contains("did you mean 'counter'?") && found[1].ends_with("\"severity\":\"warning\"}"), "{}", found[1]);
    // what an editor sends: the text on stdin, for the file of the project
    let mut child = Command::new(fogu::driver::canonicalize(Path::new(FOGU)).unwrap())
        .args(["check", "--json", "--types", "--stdin", "main.fg"])
        .current_dir(&root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let broken = format!("{text}fn other() {{\n    if true {{ y = 1 }}\n    print(y)\n}}\n");
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), broken.as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    assert_eq!(code(&o), 1);
    let found = lines(&o);
    // the error, the three warnings and the types
    assert_eq!(found.len(), 5, "{found:?}");
    assert!(found[0].starts_with("{\"file\":\"main.fg\",\"line\":8,\"column\":11,") && found[0].contains("\"message\":\"undefined variable 'y'\""), "{}", found[0]);
    assert!(found[0].contains("declared inside a block at line 7") && found[0].ends_with("\"severity\":\"error\"}"), "{}", found[0]);
    assert_eq!(found[1], first);
    // `y` is never read where it is visible
    assert!(found[3].contains("'y' is assigned but never read") && found[3].contains("\"line\":7,"), "{}", found[3]);
    assert!(found[4].starts_with("{\"types\""));
}

/// The options of a file that is not saved yet, a `fogu.json` that is not JSON, the warnings of a package and
/// `x: T` without a value (see "Implicit declaration" in the specification).
#[test]
fn implicit_variables_in_projects() {
    let dir = Scratch::new("implicit_projects");
    let root = dir.path("");
    dir.write("fogu.json", r#"{"name": "app", "compiler": {"implicit_variables": true}}"#);
    let check_stdin = |path: &str, text: &str| {
        let mut child = Command::new(fogu::driver::canonicalize(Path::new(FOGU)).unwrap())
            .args(["check", "--json", "--stdin", path])
            .current_dir(&root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), text.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    };

    // a file that does not exist yet, in a folder that does not exist yet, has the options of the project
    let text = "fn main() {\n    x = 3\n    print(x)\n}\n";
    let o = check_stdin("src/new/unsaved.fg", text);
    assert_eq!(code(&o), 0, "{}{}", stdout(&o), stderr(&o));
    assert!(stdout(&o).contains("'x' is a new variable") && stdout(&o).contains("\"severity\":\"warning\""), "{}", stdout(&o));

    // a fogu.json that is not JSON: an error that names it, never the options dropped
    dir.write("fogu.json", r#"{"name": "app", "compiler": {"implicit_variables": true"#);
    let manifest = fogu::driver::canonicalize(&dir.path("fogu.json")).unwrap().display().to_string();
    dir.write("main.fg", text);
    let o = at(&root, &["jit", "main.fg"]);
    assert_eq!(code(&o), 1, "{}", stderr(&o));
    assert!(stderr(&o).starts_with(&format!("error: cannot read {manifest}: ")), "{}", stderr(&o));
    assert!(!stderr(&o).contains("undefined variable"), "{}", stderr(&o));
    let o = check_stdin("unsaved.fg", text);
    assert_eq!(code(&o), 1);
    assert!(stdout(&o).contains(&format!("cannot read {manifest}: ")), "{}", stdout(&o));

    // the warnings of a package are not shown to the project that uses it; its own options still apply to it
    dir.write("fogu.json", r#"{"name": "app", "dependencies": {"pkg": "1.0.0"}, "compiler": {"implicit_variables": true}}"#);
    let package = dir.path("fogu_modules/pkg");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("fogu.json"), r#"{"name": "pkg", "entry": "lib.fg", "compiler": {"implicit_variables": true}}"#).unwrap();
    std::fs::write(package.join("lib.fg"), "export fn f(): int {\n    value = 1\n    spare = 2\n    return value\n}\n").unwrap();
    dir.write("main.fg", "import { f } from \"pkg\"\n\nfn main() {\n    x = f()\n    print(x)\n}\n");
    let o = at(&root, &["jit", "main.fg"]);
    assert_eq!((code(&o), stdout(&o).as_str()), (0, "1\n"), "{}", stderr(&o));
    assert!(stderr(&o).starts_with("warning: 'x' is a new variable\n --> main.fg:4:5"), "{}", stderr(&o));
    assert!(!stderr(&o).contains("value") && !stderr(&o).contains("spare"), "{}", stderr(&o));

    // a package without fogu.json has the defaults, not the options of the project around it: `y = 2` declares nothing
    let bare = dir.path("fogu_modules/depnone");
    std::fs::create_dir_all(&bare).unwrap();
    std::fs::write(bare.join("main.fg"), "export fn g(): int {\n    y = 2\n    return y\n}\n").unwrap();
    dir.write("main.fg", "import { g } from \"depnone\"\n\nfn main() {\n    print(g())\n}\n");
    let o = at(&root, &["jit", "main.fg"]);
    assert_eq!(code(&o), 1, "{}", stderr(&o));
    assert!(stderr(&o).starts_with("error: undefined variable 'y'\n"), "{}", stderr(&o));
    std::fs::write(bare.join("main.fg"), "export fn g(): int {\n    let y = 2\n    return y\n}\n").unwrap();
    let o = at(&root, &["jit", "main.fg"]);
    assert_eq!((code(&o), stdout(&o).as_str(), stderr(&o).as_str()), (0, "2\n", ""));

    // `x: int` without `=`: at the annotation, also when the next line is something else
    dir.write("main.fg", "fn main() {\n    count: int\n    count = 1\n}\n");
    let o = at(&root, &["jit", "main.fg"]);
    assert_eq!(code(&o), 1);
    assert!(stderr(&o).starts_with("error: `count: int` needs a value: write `count: int = ...`\n --> main.fg:2:12\n"), "{}", stderr(&o));
}
