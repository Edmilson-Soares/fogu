//! `fogu new`, `fogu init` and `fogu.toml`.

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
    assert_eq!(read(root.join("fogu.toml")), "name = \"hello\"\nversion = \"0.1.0\"\nentry = \"src/main.fg\"\n\n[scripts]\ndev = \"fogu run --watch\"\n");
    assert_eq!(read(root.join(".gitignore")), "/build/\n.env\n");

    // the project is found from any of its folders
    for here in [root.clone(), root.join("src")] {
        for args in [&["build", "run"][..], &["run"], &["jit", "-O2"]] {
            let o = at(&here, args);
            assert_eq!((stdout(&o).as_str(), code(&o)), ("Hello from hello!\n", 0), "{args:?}: {}", stderr(&o));
        }
    }
    for (here, folder) in [(root.clone(), "."), (dir.path(""), "./hello")] {
        assert_eq!(stdout(&at(&here, &[folder])), "Hello from hello!\n", "{folder}");
    }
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
    assert!(stdout(&o).contains("kept src/main.fg") && stdout(&o).contains("'my-app'"), "{}", stdout(&o));
    assert_eq!(read(root.join("src/main.fg")), mine);
    assert_eq!(stdout(&at(&root, &["run"])), "mine\n");

    let o = at(&root, &["init"]);
    assert_eq!(code(&o), 1);
    assert!(stderr(&o).contains("already has a fogu.toml"), "{}", stderr(&o));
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

    dir.write("fogu.toml", "name = \"p\"\nentri = \"x\"\n");
    let o = at(&root, &["run"]);
    assert_eq!(code(&o), 2);
    assert!(stderr(&o).contains("fogu.toml:2: unknown key 'entri'"), "{}", stderr(&o));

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
