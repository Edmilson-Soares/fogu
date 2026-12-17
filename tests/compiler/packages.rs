//! `fogu add` and the other package commands, with git repositories in a local folder.

use super::integration::code;
use super::*;

struct World {
    dir: Scratch,
    fogu: PathBuf,
}

impl World {
    fn new(tag: &str) -> World {
        let dir = Scratch::new(tag);
        let w = World { fogu: fogu::driver::canonicalize(Path::new(FOGU)).unwrap(), dir };
        w.ok("", &["new", "app"]);
        w
    }

    fn fogu(&self, at: &str, args: &[&str]) -> Output {
        let home = self.dir.path("home");
        Command::new(&self.fogu).args(args).current_dir(self.dir.path(at)).env("FOGU_HOME", home).output().unwrap()
    }

    fn ok(&self, at: &str, args: &[&str]) -> String {
        let o = self.fogu(at, args);
        assert_eq!(code(&o), 0, "{args:?}: {}", stderr(&o));
        stdout(&o)
    }

    fn fails(&self, at: &str, args: &[&str], message: &str) {
        let o = self.fogu(at, args);
        assert_ne!(code(&o), 0, "{args:?}: {}", stdout(&o));
        assert!(stderr(&o).contains(message), "{args:?}: {}", stderr(&o));
    }

    fn git(&self, repo: &str, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .current_dir(self.dir.path(repo))
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", stderr(&o));
        stdout(&o).trim().to_string()
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.dir.path(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.path(file)).unwrap()
    }

    /// A new commit of the package `name`, whose `version()` gives `text`.
    fn publish(&self, name: &str, text: &str, tag: Option<&str>, dependencies: &str) -> String {
        let new = !self.dir.path(name).join(".git").exists();
        self.write(&format!("{name}/fogu.toml"), &format!("name = \"{name}\"\nentry = \"src/lib.fg\"\n{dependencies}"));
        self.write(&format!("{name}/src/lib.fg"), &format!("export fn version(): str {{ return \"{text}\" }}\n"));
        if new {
            self.git(name, &["init", "-q", "-b", "main"]);
        }
        self.git(name, &["add", "."]);
        self.git(name, &["commit", "-q", "-m", text]);
        if let Some(tag) = tag {
            // annotated: the hash of the tag is not the hash of the commit
            self.git(name, &["tag", "-a", tag, "-m", tag]);
        }
        self.git(name, &["rev-parse", "HEAD"])
    }

    fn url(&self, name: &str) -> String {
        let path = fogu::driver::canonicalize(&self.dir.path(name)).unwrap().display().to_string().replace('\\', "/");
        format!("git+file:///{}", path.trim_start_matches('/'))
    }

    fn main(&self, text: &str) {
        self.write("app/src/main.fg", text);
    }
}

#[test]
fn git_packages() {
    let w = World::new("packages_git");
    let first = w.publish("greet", "1.0.0", Some("v1.0.0"), "");
    let second = w.publish("greet", "1.2.0", Some("v1.2.0"), "");
    w.publish("greet", "2.0.0", Some("v2.0.0"), "");
    w.publish("greet", "head", None, "");
    w.main("import { version } from \"greet\"\nfn main() { print(version()) }\n");
    w.fails("app", &["jit"], "package 'greet' not found: add it with 'fogu add");

    let url = w.url("greet");
    let added = w.ok("app", &["add", &url]);
    assert!(added.contains("+ greet") && added.contains("import * as greet from \"greet\""), "{added}");
    assert_eq!(w.ok("app/src", &["jit"]), "head\n");
    assert_eq!(w.ok("app", &["run"]), "head\n");

    for (version, expected) in [("#semver:^1.0.0", "1.2.0"), ("#v1.0.0", "1.0.0"), ("#main", "head"), (&format!("#{}", &first[..10]), "1.0.0")] {
        w.ok("app", &["get", &format!("{url}{version}")]);
        assert_eq!(w.ok("app", &["jit"]), format!("{expected}\n"), "{version}");
    }
    w.fails("app", &["add", &format!("{url}#semver:^3.0.0")], "no version tag (v1.2.3) satisfies '^3.0.0'");
    w.fails("app", &["add", &format!("{url}#nothing")], "there is no branch, tag or commit 'nothing'");
    assert_eq!(w.ok("app", &["jit"]), "1.0.0\n", "a failure changes nothing");

    // the lock keeps the version until `fogu update`
    w.ok("app", &["add", &format!("{url}#semver:^1.0.0")]);
    let lock = w.read("app/fogu.lock");
    assert!(lock.contains(&second), "{lock}");
    w.publish("greet", "1.3.0", Some("v1.3.0"), "");
    assert!(w.ok("app", &["install"]).contains("nothing changed"));
    assert_eq!(w.ok("app", &["jit"]), "1.2.0\n");

    // in another machine: an empty store
    std::fs::remove_dir_all(w.dir.path("home")).unwrap();
    w.fails("app", &["jit"], "package 'greet' is not installed: run 'fogu install'");
    w.ok("app", &["install", "--frozen"]);
    assert_eq!(w.read("app/fogu.lock"), lock);
    assert_eq!(w.ok("app", &["jit"]), "1.2.0\n");

    assert!(w.ok("app", &["update"]).contains("~ greet"));
    assert_eq!(w.ok("app", &["jit"]), "1.3.0\n");
    assert!(w.ok("app", &["list"]).contains("#semver:^1.0.0"));

    w.ok("app", &["remove", "greet"]);
    assert!(!w.read("app/fogu.toml").contains("greet =") && !w.read("app/fogu.lock").contains("[greet]"));
    w.fails("app", &["jit"], "package 'greet' not found");
    w.fails("app", &["remove", "greet"], "'greet' is not in fogu.toml");
}

#[test]
fn the_store_and_the_lock_are_verified() {
    let w = World::new("packages_verify");
    w.publish("greet", "one", None, "");
    w.ok("app", &["add", &w.url("greet")]);
    let store = w.dir.path("home/packages");
    let folder = std::fs::read_dir(&store).unwrap().next().unwrap().unwrap().path();
    assert!(!folder.join(".git").exists());
    std::fs::write(folder.join("src/lib.fg"), "export fn version(): str { return \"changed\" }\n").unwrap();
    w.fails("app", &["install"], "'greet' was changed in the store");
    std::fs::remove_dir_all(&folder).unwrap();

    let lock = w.read("app/fogu.lock");
    let sum = lock.lines().find_map(|l| l.strip_prefix("sha256 = ")).unwrap().to_string();
    w.write("app/fogu.lock", &lock.replace(&sum, &format!("\"{}\"", "0".repeat(64))));
    w.fails("app", &["install"], "'greet' is not what fogu.lock says");
    assert_eq!(std::fs::read_dir(&store).unwrap().count(), 0, "nothing is left in the store");

    w.write("app/fogu.lock", "");
    w.fails("app", &["install", "--frozen"], "fogu.lock is out of date");
}

#[test]
fn packages_of_packages() {
    let w = World::new("packages_transitive");
    w.publish("base", "base 1", None, "");
    let base = w.url("base");
    w.publish("middle", "middle", None, &format!("\n[dependencies]\nbase = \"{base}\"\n"));
    w.write("middle/src/lib.fg", "import * as base from \"base\"\nimport { half } from \"./more\"\nexport fn all(): String { return `middle ${half(4)}, ${base.version()}` }\n");
    w.write("middle/src/more.fg", "export fn half(n: int): int { return n / 2 }\n");
    w.git("middle", &["add", "."]);
    w.git("middle", &["commit", "-q", "-m", "uses base"]);
    w.ok("app", &["add", &w.url("middle")]);
    w.main("import { all } from \"middle\"\nimport { half } from \"middle/src/more\"\nfn main() { print(all(), half(10)) }\n");
    assert_eq!(w.ok("app", &["jit"]), "middle 2, base 1 5\n");
    assert!(w.ok("app", &["list"]).contains("[indirect]"));

    // two different packages with the same name
    w.ok("", &["new", "--lib", "other"]);
    w.write("wants/fogu.toml", "name = \"wants\"\nentry = \"lib.fg\"\n[dependencies]\nbase = \"../other\"\n");
    w.write("wants/lib.fg", "");
    w.fails("app", &["add", "../wants"], "two different packages are called 'base'");
    // the project decides
    w.ok("app", &["add", &base, "../wants"]);
    assert_eq!(w.ok("app", &["jit"]), "middle 2, base 1 5\n");
}

#[test]
fn local_packages() {
    let w = World::new("packages_local");
    w.ok("app", &["new", "my-lib", "--lib"]);
    assert_eq!(w.read("app/my-lib/fogu.toml"), "name = \"my-lib\"\nversion = \"0.1.0\"\nentry = \"src/lib.fg\"\n");
    w.ok("app/my-lib", &["check"]);
    w.fails("app/my-lib", &["run"], "'my-lib' is a library");
    // the path is relative to the current folder, and be.toml has it relative to the project
    let added = w.ok("app/src", &["add", "../my-lib"]);
    assert!(added.contains("import * as my_lib from \"my-lib\""), "{added}");
    assert!(w.read("app/fogu.toml").ends_with("[dependencies]\nmy-lib = \"./my-lib\"\n"), "{}", w.read("app/fogu.toml"));
    w.main("import * as my_lib from \"my-lib\"\nfn main() { print(my_lib.greet(\"Ana\")) }\n");
    assert_eq!(w.ok("app", &["jit"]), "Hello, Ana!\n");
    // in place: a change is seen without installing
    w.write("app/my-lib/src/lib.fg", "export fn greet(name: str): String { return String(name) }\n");
    assert_eq!(w.ok("app", &["jit"]), "Ana\n");

    w.write("app/my-lib/src/lib.fg", "import { x } from \"../../src/secret\"\nexport fn greet(name: str): String { return String(name) }\n");
    w.write("app/src/secret.fg", "export const x = 1\n");
    w.fails("app", &["check"], "'../../src/secret' is outside the package");
    w.main("import * as s from \"my-lib/../src/secret\"\nfn main() { }\n");
    w.fails("app", &["check"], "is outside the package");
}

#[test]
fn package_mistakes() {
    let w = World::new("packages_errors");
    w.fails("", &["add", "./app"], "this is not a project");
    w.fails("app", &["add"], "usage: fogu add");
    w.fails("app", &["add", "greet"], "there is no package registry");
    w.fails("app", &["add", "../missing"], "there is no folder");
    w.fails("app", &["add", "app@../other"], "'app' is the name of this project");
    std::fs::create_dir(w.dir.path("plain")).unwrap();
    w.fails("app", &["add", "../plain"], "'plain' is not a Fogu package: it has no fogu.toml");
    w.fails("app", &["install", "greet"], "usage: fogu install");
    w.fails("app", &["update", "greet"], "'greet' is not installed");
    assert!(!w.dir.path("app/fogu.lock").exists());
    assert_eq!(w.ok("app", &["list"]), "no dependencies\n");
    w.main("import { a } from \"/etc/a\"\nfn main() { }\n");
    w.fails("app", &["check"], "a module path starts with './' or '../'");
}

const ADD: &str = "extern fn native_add(a: int, b: int): int\nexport fn add(a: int, b: int): int { unsafe { return native_add(a, b) } }\n";
const ADD_C: &str = "#include \"add.h\"\nlong long native_add(long long a, long long b) { return a + b + EXTRA; }\n";

impl World {
    fn prints(&self, at: &str, text: &str) {
        for mode in [&["build", "run"][..], &["run"]] {
            assert_eq!(self.ok(at, mode).replace('\r', ""), text, "{mode:?}");
        }
    }
}

#[test]
fn links_c() {
    let w = World::new("native_c");
    let manifest = |link: &str| w.write("app/fogu.toml", &format!("name = \"app\"\n[link]\n{link}\n"));
    w.write("app/src/add.fg", ADD);
    w.write("app/src/main.fg", "import { add } from \"./add\"\nfn main() { print(add(2, 3)) }\n");
    w.write("app/c/add.c", ADD_C);
    w.write("app/c/add.h", "#define EXTRA 0\n");

    manifest("add = \"./c\"");
    w.prints("app", "5\n");
    w.ok("app", &["build"]);
    manifest("add = \"./c/add.c\"");
    w.prints("app", "5\n");
    // a header that changes compiles the file again
    std::thread::sleep(std::time::Duration::from_millis(20));
    w.write("app/c/add.h", "#define EXTRA 1\n");
    w.prints("app", "6\n");
    w.write("app/tests/a.test.fg", "import { equal } from \"fogu:test\"\nimport { add } from \"../src/add\"\nfn test_one() { equal(add(1, 1), 3) }\nfn test_two() { equal(add(2, 2), 5) }\n");
    assert!(w.ok("app", &["test"]).contains("2 passed, 0 failed"));

    manifest("add = \"./other\"");
    w.fails("app", &["run"], "[link] add:");
    manifest("add = \"libadd\"");
    w.fails("app", &["run"], "unknown source 'libadd'");
    manifest("add = \"./src\"");
    w.fails("app", &["run"], "no Cargo.toml, go.mod or .c files");
    manifest("add = \"package\"");
    w.fails("app", &["run"], "there is no package with this name");
    w.write("app/empty/x.c", "int unused;\n");
    manifest("add = \"./empty\"");
    for mode in [&["build", "run"][..], &["run"]] {
        w.fails("app", mode, "no library has a function");
    }
    // checking needs no library
    w.ok("app", &["check"]);
}

/// A library of `[link]` does not bring TLS into a program that does not use it: only what `main` gets to
/// decides, as without one. TLS is most of the size of a program on macOS and Windows.
#[test]
fn links_c_without_tls_that_is_not_used() {
    let w = World::new("native_tls");
    w.write("app/fogu.toml", "name = \"app\"\n[link]\nadd = \"./c\"\n");
    w.write("app/src/add.fg", ADD);
    w.write("app/c/add.c", ADD_C);
    w.write("app/c/add.h", "#define EXTRA 0\n");
    let has_tls = |main: &str| {
        w.write("app/src/main.fg", main);
        w.ok("app", &["build"]);
        let built = std::fs::read(w.dir.path(if cfg!(windows) { "app/build/app.exe" } else { "app/build/app" })).unwrap();
        let output = Command::new(w.dir.path("app/build/app")).output().unwrap();
        assert_eq!(stdout(&output).replace('\r', ""), "5 true\n");
        // the cryptography of rustls
        built.windows(9).any(|w| w == b"ring_core")
    };
    let plain = "import { add } from \"./add\"\nimport * as http from \"fogu:http\"\n\
                 fn main() {\n    let c = http.plain(\"\")\n    const _, e = c.get(\"https://127.0.0.1:1/\")\n    c.close()\n    print(add(2, 3), e != nil)\n}\n";
    let secure = plain.replace("http.plain", "http.client");
    if cfg!(any(target_os = "macos", windows)) {
        assert!(has_tls(&secure), "the program with https has TLS");
    }
    assert!(!has_tls(plain), "the program with only http has no TLS");
}

#[test]
fn links_the_c_of_a_package_if_the_project_allows_it() {
    let w = World::new("native_package");
    let main = "import { add } from \"sum\"\nfn main() { print(add(2, 3)) }\n";
    for (file, text) in [("fogu.toml", "name = \"sum\"\nentry = \"src/lib.fg\"\n[link]\nadd = \"./c\"\n"), ("src/lib.fg", ADD), ("c/add.c", ADD_C), ("c/add.h", "#define EXTRA 0\n")] {
        w.write(&format!("sum/{file}"), text);
    }
    w.git("sum", &["init", "-q"]);
    w.git("sum", &["add", "."]);
    w.git("sum", &["commit", "-qm", "one"]);
    w.write("app/src/main.fg", main);
    let folder = w.dir.path("sum").display().to_string().replace('\\', "/");
    let url = if folder.starts_with('/') { format!("git+file://{folder}") } else { format!("git+file:///{folder}") };
    w.ok("app", &["add", &format!("sum@{url}")]);
    let manifest = w.read("app/fogu.toml");

    for mode in ["run", "jit", "build"] {
        w.fails("app", &[mode], "the package 'sum' has native code");
    }
    w.write("app/fogu.toml", &format!("{manifest}\n[link]\nsum = \"package\"\n"));
    w.prints("app", "5\n");
    // the store did not change
    w.ok("app", &["install", "--frozen"]);

    // a local folder is code of the same person
    w.write("app/fogu.toml", "name = \"app\"\n[dependencies]\nsum = \"../sum\"\n");
    w.ok("app", &["install"]);
    w.prints("app", "5\n");
}

/// Only where the languages are installed.
#[test]
fn links_zig_and_go() {
    let w = World::new("native_others");
    let has = |program: &str, argument: &str| Command::new(program).arg(argument).output().is_ok_and(|o| o.status.success());
    // their caches: the home folder may not be there, or be read-only
    let fogu = |args: &[&str]| {
        let mut command = Command::new(&w.fogu);
        for name in ["GOCACHE", "GOPATH", "ZIG_GLOBAL_CACHE_DIR", "FOGU_HOME"] {
            command.env(name, w.dir.path("cache").join(name));
        }
        let o = command.args(args).current_dir(w.dir.path("app")).output().unwrap();
        assert_eq!(code(&o), 0, "{args:?}: {}", stderr(&o));
        stdout(&o).replace('\r', "")
    };
    w.write("app/src/main.fg", "extern fn native_add(a: int, b: int): int\nfn main() { unsafe { print(native_add(2, 3)) } }\n");
    w.write("app/add.zig", "export fn native_add(a: i64, b: i64) i64 {\n    return a + b;\n}\n");
    w.write("app/go/go.mod", "module add\n\ngo 1.21\n");
    w.write("app/go/add.go", "package main\n\nimport \"C\"\n\n//export native_add\nfunc native_add(a int64, b int64) int64 { return a + b }\n\nfunc main() {}\n");
    for (program, argument, source) in [("zig", "version", "./add.zig"), ("go", "version", "./go")] {
        if !has(program, argument) {
            eprintln!("skipped: no {program} here");
            continue;
        }
        w.write("app/fogu.toml", &format!("name = \"app\"\n[link]\nadd = \"{source}\"\n"));
        for mode in [&["build", "run"][..], &["run"]] {
            assert_eq!(fogu(mode), "5\n", "{program} {mode:?}");
        }
        fogu(&["build"]);
    }
}
