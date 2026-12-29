//! `fogu add` and the other package commands, with git repositories in a local folder.

use super::integration::code;
use super::*;

struct World {
    dir: Scratch,
    fogu: PathBuf,
    /// Where the packages without a repository are; without one, nothing answers.
    server: Option<String>,
}

impl World {
    fn new(tag: &str) -> World {
        let dir = Scratch::new(tag);
        let w = World { fogu: fogu::driver::canonicalize(Path::new(FOGU)).unwrap(), dir, server: None };
        w.ok("", &["new", "app"]);
        std::fs::create_dir(w.dir.path("app/src")).unwrap();
        w
    }

    fn fogu(&self, at: &str, args: &[&str]) -> Output {
        let home = self.dir.path("home");
        Command::new(&self.fogu).args(args).current_dir(self.dir.path(at)).env("FOGU_HOME", home).env("FOGU_SERVER", self.server.as_deref().unwrap_or("http://127.0.0.1:1")).env_remove("FOGU_LIBS").output().unwrap()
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

    /// A new commit of the package `name`, whose `version()` gives `text`. `dependencies`: the inside of the object.
    fn publish(&self, name: &str, text: &str, tag: Option<&str>, dependencies: &str) -> String {
        let new = !self.dir.path(name).join(".git").exists();
        let version = tag.unwrap_or("v0.1.0").trim_start_matches('v');
        self.write(&format!("{name}/fogu.json"), &format!("{{\"name\": \"{name}\", \"version\": \"{version}\", \"license\": \"MIT\", \"entry\": \"src/lib.fg\", \"dependencies\": {{{dependencies}}}}}"));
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
        self.write("app/main.fg", text);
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
    let listed = w.ok("app", &["list"]);
    assert!(listed.contains("greet@1.3.0 (") && listed.contains("#semver:^1.0.0"), "{listed}");

    w.ok("app", &["remove", "greet"]);
    assert!(!w.read("app/fogu.json").contains("greet") && !w.read("app/fogu.lock").contains("greet"));
    w.fails("app", &["jit"], "package 'greet' not found");
    w.fails("app", &["remove", "greet"], "'greet' is not in fogu.json");
}

#[test]
fn the_store_and_the_lock_are_verified() {
    let w = World::new("packages_verify");
    let commit = w.publish("greet", "one", None, "");
    w.ok("app", &["add", &w.url("greet")]);
    let folder = w.dir.path(&format!("home/fogu_modules/greet@{}", &commit[..12]));
    assert!(folder.is_dir() && !folder.join(".git").exists());
    assert!(w.ok("app", &["audit"]).contains("ok    greet@0.1.0  MIT\n1 package(s), 0 problem(s)"));
    std::fs::write(folder.join("src/lib.fg"), "export fn version(): str { return \"changed\" }\n").unwrap();
    w.fails("app", &["install"], "or was changed in the store: delete ");
    let o = w.fogu("app", &["audit", "--json"]);
    assert!(code(&o) == 1 && stdout(&o).contains("\"problem\": \"its files changed"), "{}", stdout(&o));
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(stdout(&w.fogu("app", &["audit"])).contains("FAIL  greet@0.1.0  not installed"));

    let lock = w.read("app/fogu.lock");
    let at = lock.find("sha256-").unwrap() + 7;
    w.write("app/fogu.lock", &lock.replace(&lock[at..at + 64], &"0".repeat(64)));
    w.fails("app", &["install"], "'greet' is not what fogu.lock says");
    assert!(!w.dir.path("home/.tmp").exists(), "nothing temporary is left");

    w.write("app/fogu.lock", "{}");
    w.fails("app", &["install", "--frozen"], "fogu.lock is out of date");
    w.write("app/fogu.lock", "[greet]\nsource = \"a/b\"\n");
    w.fails("app", &["install"], "delete the file and run 'fogu install'");
    w.write("app/fogu.lock", &lock.replace(&commit, "../../../../../etc"));
    w.fails("app", &["install"], "invalid entry 'greet'");
}

/// Every command that compiles the code of a package compares its files with `fogu.lock` first: a package that
/// changed in the store after `fogu install` is refused, and nothing of it runs.
#[test]
fn a_package_that_changed_is_never_compiled() {
    const REFUSED: &str = "package 'greet' is not what fogu.lock says";
    const COMMANDS: [&[&str]; 7] = [&["run"], &["jit"], &["check"], &["build", "-o", "built"], &["build", "run", "-o", "built"], &["test"], &["--compile"]];
    let w = World::new("packages_changed");
    w.write("greet/notes.txt", "nobody imports this\n");
    let commit = w.publish("greet", "original", None, "");
    w.ok("app", &["add", &w.url("greet")]);
    w.main("import { version } from \"greet\"\nfn main() { print(version()) }\n");
    w.write("app/main.test.fg", "import { equal } from \"fogu:test\"\nimport { version } from \"greet\"\n\nfn test_version() {\n    equal(version(), \"original\")\n}\n");
    let store = format!("home/fogu_modules/greet@{}", &commit[..12]);
    let (lib, lock) = (w.read(&format!("{store}/src/lib.fg")), w.read("app/fogu.lock"));
    let products = || {
        for made in ["app/built", "app/built.exe", "app/dist", "app/build"] {
            let path = w.dir.path(made);
            let _ = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
        }
    };
    // `all`: every command, which takes its time
    let works = |all: bool| {
        for args in COMMANDS.iter().filter(|_| all) {
            let o = w.fogu("app", args);
            assert_eq!(code(&o), 0, "{args:?}: {}{}", stdout(&o), stderr(&o));
        }
        assert_eq!(w.ok("app", &["run"]), "original\n");
        assert!(w.ok("app", &["test"]).contains("1 passed, 0 failed"));
        assert!(w.ok("app", &["audit"]).contains("0 problem(s)"));
        products();
    };
    let refused = |what: &str, message: &str| {
        for args in COMMANDS {
            let o = w.fogu("app", args);
            let said = format!("{}{}", stdout(&o), stderr(&o));
            assert_ne!(code(&o), 0, "{what}, {args:?}: {said}");
            // the repair: of the store, or of a copy that the project has
            let repair = said.contains("run 'fogu install'") || said.contains("to use the package of fogu.lock: delete ");
            assert!(said.contains(message) && repair, "{what}, {args:?}: {said}");
            let ran = stdout(&o).lines().any(|line| line == "original" || line == "changed!" || line.contains("1 passed"));
            assert!(!ran, "{what}, {args:?}: it ran: {}", stdout(&o));
            for folder in ["app/built", "app/built.exe", "app/dist", "app/build"] {
                assert!(!w.dir.path(folder).exists(), "{what}, {args:?}: left {folder}");
            }
        }
    };
    works(true);

    // a file with other code, of the same size and with the same date
    let file = w.dir.path(&format!("{store}/src/lib.fg"));
    let date = std::fs::metadata(&file).unwrap().modified().unwrap();
    w.write(&format!("{store}/src/lib.fg"), &lib.replace("original", "changed!"));
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(date).unwrap();
    refused("a changed file", REFUSED);
    assert_eq!(code(&w.fogu("app", &["audit"])), 1);
    w.write(&format!("{store}/src/lib.fg"), &lib);
    works(false);

    // one more file, and one less: also those that no file imports
    w.write(&format!("{store}/src/extra.fg"), "export const extra = 1\n");
    refused("a new file", REFUSED);
    std::fs::remove_file(w.dir.path(&format!("{store}/src/extra.fg"))).unwrap();
    std::fs::remove_file(w.dir.path(&format!("{store}/notes.txt"))).unwrap();
    refused("a file that is gone", REFUSED);
    w.write(&format!("{store}/notes.txt"), "nobody imports this\n");
    works(false);

    // the checksum does not see links, so a package has none (more in `a_package_has_no_links`)
    #[cfg(unix)]
    {
        w.write("outside.fg", "export const extra = 1\n");
        std::os::unix::fs::symlink(w.dir.path("outside.fg"), w.dir.path(&format!("{store}/src/extra.fg"))).unwrap();
        refused("a link to outside", "package 'greet' cannot be used: src/extra.fg is a symbolic link");
        std::fs::remove_file(w.dir.path(&format!("{store}/src/extra.fg"))).unwrap();
        works(false);
    }

    // the lock: another checksum, none, no entry, no file
    let at = lock.find("sha256-").unwrap() + 7;
    w.write("app/fogu.lock", &lock.replace(&lock[at..at + 64], &"0".repeat(64)));
    refused("another checksum in the lock", REFUSED);
    w.write("app/fogu.lock", &lock.replace(&lock[at - 7..at + 64], ""));
    refused("no checksum in the lock", "fogu.lock has no checksum for it");
    w.write("app/fogu.lock", "{ \"lockfileVersion\": 1, \"packages\": {} }\n");
    refused("not in the lock", "package 'greet' is not installed");
    std::fs::remove_file(w.dir.path("app/fogu.lock")).unwrap();
    refused("no lock", "package 'greet' is not installed");
    // a copy in the project does not replace the lock for a dependency
    w.write("app/fogu_modules/greet/src/lib.fg", &lib.replace("original", "changed!"));
    w.write("app/fogu_modules/greet/fogu.json", &w.read(&format!("{store}/fogu.json")));
    refused("no lock, and a copy in the project", "package 'greet' is not installed");
    w.write("app/fogu.lock", &lock);
    refused("a copy in the project that is not what the lock says", REFUSED);
    w.write("app/fogu_modules/greet/src/lib.fg", &lib);
    w.write("app/fogu_modules/greet/notes.txt", "nobody imports this\n");
    works(false);
    std::fs::remove_dir_all(w.dir.path("app/fogu_modules")).unwrap();
    works(false);

    // the packages of the user (`-g`), for a file in no project, and a file of a package
    w.write("alone/a.fg", "import { version } from \"greet\"\nfn main() { print(version()) }\n");
    w.ok("alone", &["add", "-g", &w.url("greet")]);
    assert_eq!(w.ok("alone", &["a.fg"]), "original\n");
    w.write(&format!("{store}/src/lib.fg"), &lib.replace("original", "changed!"));
    for args in [&["a.fg"][..], &["check", "a.fg"], &["build", "-o", "built", "a.fg"], &["greet/src/lib.fg"]] {
        let o = w.fogu("alone", args);
        assert!(code(&o) != 0 && stderr(&o).contains(REFUSED) && stdout(&o).is_empty(), "{args:?}: {}{}", stdout(&o), stderr(&o));
    }
    assert!(!w.dir.path("alone/built").exists() && !w.dir.path("alone/built.exe").exists());
    w.write(&format!("{store}/src/lib.fg"), &lib);
    assert_eq!(w.ok("alone", &["a.fg"]), "original\n");
}

/// The text that Fogu 0.8.9 writes, also for the checksum.
#[test]
fn the_lock_of_0_8() {
    let w = World::new("packages_lock");
    w.write("lib/fogu.json", "{\"name\": \"lib\", \"version\": \"0.3.0\"}\n");
    w.write("lib/main.fg", "export fn hi(): str { return \"hi\" }\n");
    w.write("lib/node_modules/x.fg", "not copied\n");
    w.ok("app", &["add", "../lib"]);
    let folder = fogu::driver::canonicalize(&w.dir.path("lib")).unwrap().display().to_string().replace('\\', "\\\\");
    const SUM: &str = "df2ca444bf7a78470d167d711c4b958c635df61fd3670641a2d981f2f5189464";
    let expected = format!(
        "{{\n  \"lockfileVersion\": 1,\n  \"packages\": {{\n    \"lib\": {{\n      \"spec\": \"file:../lib\",\n      \"resolved\": \"{folder}\",\n      \"commit\": \"{SUM}\",\n      \"version\": \"0.3.0\",\n      \"integrity\": \"sha256-{SUM}\"\n    }}\n  }}\n}}\n"
    );
    assert_eq!(w.read("app/fogu.lock"), expected);
    assert!(w.dir.path(&format!("home/fogu_modules/lib@{}", &SUM[..12])).join("main.fg").is_file());
    // in another machine the folder is in another place
    w.write("app/fogu.lock", &expected.replace(&folder, "/other/lib"));
    w.ok("app", &["install", "--frozen"]);
    w.main("import { hi } from \"lib\"\nfn main() { print(hi()) }\n");
    assert_eq!(w.ok("app", &["run"]), "hi\n");
}

#[test]
fn packages_of_packages() {
    let w = World::new("packages_transitive");
    w.publish("base", "base 1", None, "");
    let base = w.url("base");
    w.publish("middle", "middle", None, &format!("\"base\": \"{base}\""));
    w.write("middle/src/lib.fg", "import * as base from \"base\"\nimport { half } from \"./more\"\nexport fn all(): String { return `middle ${half(4)}, ${base.version()}` }\n");
    w.write("middle/src/more.fg", "export fn half(n: int): int { return n / 2 }\n");
    w.git("middle", &["add", "."]);
    w.git("middle", &["commit", "-q", "-m", "uses base"]);
    w.ok("app", &["add", &w.url("middle")]);
    w.main("import { all } from \"middle\"\nimport { half } from \"middle/src/more\"\nfn main() { print(all(), half(10)) }\n");
    assert_eq!(w.ok("app", &["jit"]), "middle 2, base 1 5\n");
    assert!(w.ok("app", &["list"]).contains("[for middle]"));

    // two different packages with the same name: the project decides, and then the first one that asks
    w.ok("", &["new", "--lib", "other"]);
    w.write("wants/fogu.json", r#"{ "dependencies": { "base": "file:../other" } }"#);
    w.write("wants/main.fg", "");
    let o = w.fogu("app", &["add", "../wants"]);
    assert!(code(&o) == 0 && stderr(&o).contains("warning: 'wants' asks for base from file:../other; git+file:"), "{}", stderr(&o));
    assert_eq!(w.ok("app", &["jit"]), "middle 2, base 1 5\n");

    // what a package from git has in a folder stays in the computer of its author
    w.publish("broken", "x", None, "\"base\": \"file:../other\"");
    w.fails("app", &["add", &w.url("broken")], "which the package does not bring with it\n  (a dependency of 'broken')");
}

#[test]
fn local_packages() {
    let w = World::new("packages_local");
    w.ok("app", &["new", "my-lib", "--lib"]);
    w.ok("app/my-lib", &["check"]);
    assert!(w.ok("app/my-lib", &["test"]).contains("1 passed, 0 failed"));
    w.fails("app/my-lib", &["run"], "'my-lib' is a library");
    // the path is relative to the current folder, and fogu.json has it relative to the project
    let added = w.ok("app/src", &["add", "../my-lib"]);
    assert!(added.contains("import * as my_lib from \"my-lib\""), "{added}");
    assert!(w.read("app/fogu.json").contains("\"my-lib\": \"file:./my-lib\""), "{}", w.read("app/fogu.json"));
    w.main("import * as my_lib from \"my-lib\"\nfn main() { print(my_lib.greet(\"Ana\")) }\n");
    assert_eq!(w.ok("app", &["jit"]), "Hello, Ana!\n");
    // a copy: a change needs `fogu update`
    let changed = "export fn greet(name: str): String { return String(name) }\n";
    w.write("app/my-lib/lib.fg", changed);
    assert_eq!(w.ok("app", &["jit"]), "Hello, Ana!\n");
    w.fails("app", &["install"], "the local package 'my-lib' changed since it was installed: run 'fogu update my-lib'");
    w.ok("app", &["update", "my-lib"]);
    assert_eq!(w.ok("app", &["jit"]), "Ana\n");

    // in place: a change is seen without installing
    w.ok("app", &["add", "link:./my-lib"]);
    assert!(w.read("app/fogu.lock").contains("\"commit\": \"link\""));
    w.write("app/my-lib/lib.fg", &changed.replace("String(name)", "`<${name}>`"));
    assert_eq!(w.ok("app", &["jit"]), "<Ana>\n");

    w.write("app/my-lib/lib.fg", &format!("import {{ x }} from \"../src/secret\"\n{changed}"));
    w.write("app/src/secret.fg", "export const x = 1\n");
    w.fails("app", &["check"], "'../src/secret' is outside the package");
    w.main("import * as s from \"my-lib/../src/secret\"\nfn main() { }\n");
    w.fails("app", &["check"], "is outside the package");
}

/// Without `fogu.json`, an archive, the copies in the project, `libs/` and the packages of the user.
#[test]
fn other_places() {
    let w = World::new("packages_places");
    let lib = |folder: &str, text: &str| w.write(&format!("{folder}/main.fg"), &format!("export fn name(): str {{ return \"{text}\" }}\n"));
    let uses = "import { name } from \"plain\"\nfn main() { print(name()) }\n";
    lib("plain", "plain");
    w.write("plain/tools/say.fg", "import * as process from \"fogu:process\"\nfn main() { print(process.args) }\n");
    w.main(uses);
    w.ok("app", &["add", "../plain"]);
    assert_eq!(w.ok("app", &["run"]), "plain\n");
    w.ok("app", &["remove", "plain"]);

    lib("pack/plain", "archive");
    let o = Command::new("tar").args(["-czf", "plain.tar.gz", "-C", "pack", "plain"]).current_dir(w.dir.path("")).output().unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    w.ok("app", &["add", "../plain.tar.gz"]);
    assert_eq!(w.ok("app", &["run"]), "archive\n");
    // a copy in the project: of a dependency, it has to be what the lock says
    lib("app/fogu_modules/plain", "own copy");
    w.fails("app", &["run"], "package 'plain' is not what fogu.lock says");
    w.ok("app", &["remove", "plain"]);
    assert_eq!(w.ok("app", &["run"]), "own copy\n");
    std::fs::remove_dir_all(w.dir.path("app/fogu_modules")).unwrap();

    // for a file that is in no project
    w.write("alone/a.fg", uses);
    w.fails("alone", &["a.fg"], "package 'plain' not found");
    w.fails("alone", &["list", "-g"], "there are no global packages");
    w.ok("alone", &["add", "-g", "../plain"]);
    assert_eq!(w.ok("alone", &["a.fg"]), "plain\n");
    assert!(w.read("home/fogu.json").contains("\"name\": \"global\"") && w.ok("app", &["list", "-g"]).starts_with("plain ("));
    lib("libs/plain", "libs");
    w.write("libs/plain/fogu.json", "{}");
    assert_eq!(w.ok("alone", &["a.fg"]), "libs\n");

    // a program of a package
    w.ok("alone", &["add", "-g", "tool@../plain"]);
    assert_eq!(w.ok("alone", &["tool/tools/say.fg", "a", "-b"]), "[a, -b]\n");
}

/// A package has only folders and regular files. `fogu add`, `fogu audit` and the compilation ask the same
/// function what a package is: what one of them accepts, the others accept, for every kind of source.
#[cfg(unix)]
#[test]
fn a_package_has_no_links() {
    use std::os::unix::fs::symlink;
    const ONLY: &str = "a package has only folders and regular files";
    let w = World::new("packages_links");
    let uses = |name: &str| w.main(&format!("import {{ version }} from \"{name}\"\nfn main() {{ print(version()) }}\n"));
    // a link to outside, with a complete path, to nothing, to a file of the package, to a folder above, to its own folder
    let links = [("outside", "out", "../../secret"), ("absolute", "hosts.fg", "/etc/hosts"), ("nothing", "dangling", "/nonexistent/x"), ("inside", "src/config.fg", "release.fg"), ("above", "lnk", ".."), ("itself", "src/self", ".")];
    for (case, link, target) in links {
        let folder = format!("pack/{case}");
        w.write(&format!("{folder}/fogu.json"), &format!("{{\"name\": \"{case}\", \"version\": \"0.1.0\", \"entry\": \"src/lib.fg\"}}"));
        w.write(&format!("{folder}/src/lib.fg"), "export fn version(): str { return \"runs\" }\n");
        w.write(&format!("{folder}/src/release.fg"), "export const debug = false\n");
        symlink(target, w.dir.path(&format!("{folder}/{link}"))).unwrap();
        let o = Command::new("tar").args(["-czf", &format!("{case}.tar.gz"), "-C", "pack", case]).current_dir(w.dir.path("")).output().unwrap();
        assert!(o.status.success(), "{}", stderr(&o));
        w.git(&folder, &["init", "-q", "-b", "main"]);
        w.git(&folder, &["add", "."]);
        w.git(&folder, &["commit", "-q", "-m", case]);
        // an archive and a repository are what their author made: with a link they are no package
        let refused = format!("'{case}' cannot be installed: {link} is a symbolic link, and {ONLY}");
        w.fails("app", &["add", &format!("../{case}.tar.gz")], &refused);
        w.fails("app", &["add", &w.url(&folder)], &refused);
    }
    assert!(!w.dir.path("home/fogu_modules").exists() && !w.dir.path("home/.tmp").exists() && !w.dir.path("app/fogu.lock").exists(), "nothing is installed");
    for (case, link, _) in links {
        // a folder is copied without its links: what is installed is a package, and it runs
        w.ok("app", &["add", &format!("../pack/{case}")]);
        uses(case);
        assert_eq!(w.ok("app", &["run"]), "runs\n", "{case}");
        assert!(w.ok("app", &["audit"]).contains("0 problem(s)"), "{case}");
        let stored = std::fs::read_dir(w.dir.path("home/fogu_modules")).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with(&format!("{case}@"))).unwrap().path();
        assert!(stored.join("src/lib.fg").is_file() && stored.join(link).symlink_metadata().is_err(), "{case}: the link was copied");
        w.ok("app", &["remove", case]);
    }

    // what appears in the store after the installation: the checksum sees no link, so none is accepted
    w.write("greet/src/other.fg", "export const other = 1\n");
    let commit = w.publish("greet", "original", None, "");
    w.ok("app", &["add", &w.url("greet")]);
    uses("greet");
    let store = w.dir.path(&format!("home/fogu_modules/greet@{}", &commit[..12]));
    let refused = |what: &str, message: &str| {
        for args in [&["run"][..], &["jit"], &["check"], &["build", "-o", "built"], &["test"], &["--compile"]] {
            let o = w.fogu("app", args);
            let said = format!("{}{}", stdout(&o), stderr(&o));
            assert!(code(&o) != 0 && said.contains("package 'greet' cannot be used: ") && said.contains(message), "{what}, {args:?}: {said}");
            assert!(!stdout(&o).lines().any(|line| line == "original"), "{what}, {args:?}: it ran");
        }
        // and `fogu audit` says the same
        let o = w.fogu("app", &["audit"]);
        assert!(code(&o) == 1 && stdout(&o).contains("FAIL  greet@0.1.0") && stdout(&o).contains(message), "{what}: audit: {}", stdout(&o));
    };
    let fine = || {
        assert_eq!(w.ok("app", &["run"]), "original\n");
        assert!(w.ok("app", &["audit"]).contains("0 problem(s)"));
    };
    w.write("app/main.test.fg", "import { equal } from \"fogu:test\"\nimport { version } from \"greet\"\n\nfn test_version() {\n    equal(version(), \"original\")\n}\n");
    fine();
    // one more name for a file of the package: nothing of the checksum changes, and another file is chosen
    symlink("other.fg", store.join("src/alias.fg")).unwrap();
    refused("a link to a file of the package", &format!("src/alias.fg is a symbolic link, and {ONLY}"));
    std::fs::remove_file(store.join("src/alias.fg")).unwrap();
    fine();
    symlink(w.dir.path("pack"), store.join("more")).unwrap();
    refused("a link to a folder outside", &format!("more is a symbolic link, and {ONLY}"));
    std::fs::remove_file(store.join("more")).unwrap();
    fine();
    // what is neither a file nor a folder: the compiler would wait for it
    let o = Command::new("mkfifo").arg(store.join("src/pipe.fg")).output().unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    refused("a pipe", &format!("src/pipe.fg is not a regular file, and {ONLY}"));
    std::fs::remove_file(store.join("src/pipe.fg")).unwrap();
    fine();
    // `src\other.fg` in the folder of the package had the checksum of `other.fg` in `src`
    std::fs::rename(store.join("src/other.fg"), store.join("src\\other.fg")).unwrap();
    refused("a name with a `\\`", "has a `\\`");
    std::fs::rename(store.join("src\\other.fg"), store.join("src/other.fg")).unwrap();
    fine();
}

/// The store is not believed by itself: what it has is compared with a checksum of the lock or, without one,
/// with what the source gives. And a checksum of the lock is never replaced for the same commit.
#[test]
fn the_store_is_not_believed_by_itself() {
    let w = World::new("packages_store");
    let commit = w.publish("greet", "original", None, "");
    let url = w.url("greet");
    let store = format!("home/fogu_modules/greet@{}", &commit[..12]);
    let lib = w.read("greet/src/lib.fg");
    let plant = || w.write(&format!("{store}/src/lib.fg"), &lib.replace("original", "planted!"));
    let clean = || w.write(&format!("{store}/src/lib.fg"), &lib);
    w.main("import { version } from \"greet\"\nfn main() { print(version()) }\n");

    // a folder that was in the store before the package was ever added
    w.write(&format!("{store}/fogu.json"), &w.read("greet/fogu.json"));
    plant();
    w.fails("app", &["add", &url], "the store has other files than");
    assert!(!w.dir.path("app/fogu.lock").exists() && !w.read("app/fogu.json").contains("greet"), "a refusal writes nothing");
    std::fs::remove_dir_all(w.dir.path(&store)).unwrap();
    w.ok("app", &["add", &url]);
    assert_eq!(w.ok("app", &["run"]), "original\n");
    let lock = w.read("app/fogu.lock");

    // the repair that a compilation asks for: without the folder, the package comes again and is compared
    plant();
    w.fails("app", &["run"], "to repair: delete ");
    std::fs::remove_dir_all(w.dir.path(&store)).unwrap();
    w.ok("app", &["install"]);
    assert_eq!((w.ok("app", &["run"]).as_str(), w.read("app/fogu.lock")), ("original\n", lock.clone()));

    // asking again for the same commit does not write the checksum of what the store has now
    plant();
    for args in [&["install"][..], &["update"], &["update", "greet"], &["add", &url], &["get", &url]] {
        w.fails("app", args, "or was changed in the store: delete ");
        assert_eq!(w.read("app/fogu.lock"), lock, "{args:?}");
    }
    w.fails("app", &["run"], "package 'greet' is not what fogu.lock says");
    clean();
    assert!(w.ok("app", &["update"]).contains("nothing changed"));
    assert_eq!(w.read("app/fogu.lock"), lock);

    // an entry of the lock without a checksum: `fogu audit` says it, the package comes again from its source,
    // and the command says that the source was believed
    let at = lock.find("sha256-").unwrap();
    let without = lock.replace(&lock[at..at + 71], "");
    w.write("app/fogu.lock", &without);
    let o = w.fogu("app", &["audit"]);
    assert!(code(&o) == 1 && stdout(&o).contains("FAIL  greet@0.1.0  fogu.lock has no checksum for it"), "{}", stdout(&o));
    plant();
    w.fails("app", &["install"], "the store has other files than");
    assert_eq!(w.read("app/fogu.lock"), without);
    clean();
    let o = w.fogu("app", &["install"]);
    assert!(code(&o) == 0 && stderr(&o).contains("warning: fogu.lock had no checksum for 'greet': it now has that of what"), "{}{}", stdout(&o), stderr(&o));
    assert_eq!((w.ok("app", &["run"]).as_str(), w.read("app/fogu.lock")), ("original\n", lock));
    assert!(!w.dir.path("home/.tmp").exists(), "nothing temporary is left");
}

/// What is compiled is what was verified: the code of a package is read once, for its checksum, and the
/// compiler reads it from there. Somebody who writes in its folder after that changes nothing.
#[test]
fn what_is_compiled_is_what_was_verified() {
    use fogu::frontend::modules;
    let w = World::new("packages_once");
    let commit = w.publish("greet", "original", None, "");
    w.ok("app", &["add", &w.url("greet")]);
    // a copy in the project is verified as the store is, and this process needs no FOGU_HOME for it
    let store = format!("home/fogu_modules/greet@{}", &commit[..12]);
    for file in ["fogu.json", "src/lib.fg"] {
        w.write(&format!("app/fogu_modules/greet/{file}"), &w.read(&format!("{store}/{file}")));
    }
    let src = "import { version } from \"greet\"\nfn main() { print(version()) }\n";
    w.main(src);
    assert_eq!(w.ok("app", &["run"]), "original\n");

    // verified here; then the file changes, before the compiler asks for it
    let package = fogu::driver::packages::locate(&w.dir.path("app"), "greet").unwrap();
    w.write("app/fogu_modules/greet/src/lib.fg", &w.read(&format!("{store}/src/lib.fg")).replace("original", "changed!"));
    let file = w.dir.path("app/main.fg").display().to_string();
    let mut sources = modules::Sources::default();
    let program = modules::load(src, &file, modules::Start::Main, &|_| Ok(package.clone()), &mut sources);
    let program = format!("{:?}", program.unwrap_or_else(|d| panic!("{}", sources.render(&[d]))));
    assert!(program.contains("original") && !program.contains("changed!"), "the compiler read the folder again: {program}");
    // a process reads a package once, however many files it compiles (`fogu test`): the answer is the first one
    let again = fogu::driver::packages::locate(&w.dir.path("app"), "greet").unwrap();
    assert!(std::sync::Arc::ptr_eq(package.files.as_ref().unwrap(), again.files.as_ref().unwrap()), "the package was read twice");
    // another `fogu` verifies again, and refuses
    w.fails("app", &["run"], "package 'greet' is not what fogu.lock says");
}

/// A file of the store is reached by the name of its package, which verifies it; and a name is the name that
/// was written, also where the names of files do not tell capitals apart.
#[test]
fn a_package_is_reached_by_its_name() {
    let w = World::new("packages_names");
    let commit = w.publish("greet", "original", None, "");
    w.ok("app", &["add", &w.url("greet")]);
    let manifest = w.read("app/fogu.json");
    let store = format!("home/fogu_modules/greet@{}", &commit[..12]);
    let changed = w.read(&format!("{store}/src/lib.fg")).replace("original", "changed!");
    let uses = |from: &str| w.main(&format!("import {{ version }} from \"{from}\"\nfn main() {{ print(version()) }}\n"));

    // by its path: the lock is not asked, so the file is refused
    uses(&format!("../{store}/src/lib"));
    for args in [&["run"][..], &["jit"], &["check"], &["build", "-o", "built"], &["--compile"]] {
        let o = w.fogu("app", args);
        assert!(code(&o) != 0 && stderr(&o).contains("is a file of the store of packages") && stdout(&o).is_empty(), "{args:?}: {}{}", stdout(&o), stderr(&o));
    }
    uses("greet");
    assert_eq!(w.ok("app", &["run"]), "original\n");

    // a copy in the project that is not the package, asked for with other capitals
    w.write("app/fogu_modules/greet/fogu.json", &w.read(&format!("{store}/fogu.json")));
    w.write("app/fogu_modules/greet/src/lib.fg", &changed);
    w.fails("app", &["run"], "package 'greet' is not what fogu.lock says");
    if w.dir.path("app/fogu_modules/Greet").is_dir() {
        uses("Greet");
        w.fails("app", &["run"], "package 'Greet' not found");
        uses("greet");
    }

    // a name that the lock has is the package of the lock, also out of `dependencies`; `fogu install` takes it
    // out of the lock, and then the copy is code of the project
    w.write("app/fogu.json", "{ \"name\": \"app\", \"dependencies\": {} }\n");
    w.fails("app", &["run"], "package 'greet' is not what fogu.lock says");
    w.ok("app", &["install"]);
    assert!(!w.read("app/fogu.lock").contains("greet"));
    assert_eq!(w.ok("app", &["run"]), "changed!\n");

    // a dependency comes from the lock and from nowhere else: not from `libs/`, not from a copy
    w.write("app/fogu.json", &manifest);
    std::fs::remove_file(w.dir.path("app/fogu.lock")).unwrap();
    w.write("libs/greet/fogu.json", "{}");
    w.write("libs/greet/main.fg", &changed);
    w.fails("app", &["run"], "package 'greet' is not installed: run 'fogu install'\n  (there is no fogu.lock)");
    std::fs::remove_dir_all(w.dir.path("app/fogu_modules")).unwrap();
    w.fails("app", &["run"], "package 'greet' is not installed: run 'fogu install'\n  (there is no fogu.lock)");
    w.ok("app", &["install"]);
    assert_eq!(w.ok("app", &["run"]), "original\n");
}

/// `fogu.lock` is what is trusted, so it is read strictly: no key twice, a checksum as `fogu` writes it, and
/// nothing about a package that its own files, the ones of the checksum, say otherwise.
#[test]
fn the_lock_is_read_strictly() {
    let w = World::new("packages_strict");
    w.publish("util", "util", None, "");
    w.publish("other", "other", None, "");
    let (util, other) = (w.url("util"), w.url("other"));
    w.publish("greet", "original", None, &format!("\"util\": \"{util}\""));
    w.ok("app", &["add", &w.url("greet")]);
    w.main("import { version } from \"greet\"\nfn main() { print(version()) }\n");
    assert_eq!(w.ok("app", &["run"]), "original\n");
    let lock = w.read("app/fogu.lock");
    // of `greet`, the first entry
    let sum = lock[lock.find("sha256-").unwrap()..][..71].to_string();
    let refused = |changed: String, message: &str, commands: &[&[&str]]| {
        w.write("app/fogu.lock", &changed);
        for args in commands {
            let o = w.fogu("app", args);
            let said = format!("{}{}", stdout(&o), stderr(&o));
            assert!(code(&o) != 0 && said.contains(message), "{message}, {args:?}: {said}");
            assert!(!stdout(&o).lines().any(|line| line == "original"), "{message}, {args:?}: it ran");
            assert_eq!(w.read("app/fogu.lock"), changed, "{message}, {args:?}: the lock was written");
        }
    };
    let compiles: [&[&str]; 4] = [&["run"], &["check"], &["build", "-o", "built"], &["audit"]];
    let installs: [&[&str]; 3] = [&["install"], &["install", "--frozen"], &["update"]];
    let all = [&compiles[..], &installs[..], &[&["list"]]].concat();

    // two entries for one name, and one key twice in an entry: which one counts?
    let second = "\"packages\": {\n    \"greet\": { \"spec\": \"x\", \"resolved\": \"x\", \"commit\": \"x\", \"integrity\": \"\" },";
    refused(lock.replacen("\"packages\": {", second, 1), "'greet' is repeated", &all);
    refused(lock.replacen("\"integrity\": ", "\"integrity\": \"\",\n      \"integrity\": ", 1), "'integrity' is repeated", &all);

    // a checksum in capitals, or with a digit less, is not the text that `fogu` writes
    let checked = [&compiles[..], &installs[..]].concat();
    let capitals = sum.to_uppercase().replace("SHA256-", "sha256-");
    assert_ne!(capitals, sum);
    refused(lock.replace(&sum, &capitals), "what fogu.lock has as its checksum is not one", &checked);
    refused(lock.replace(&sum, &sum[..70]), "what fogu.lock has as its checksum is not one", &checked);

    // the lock says that `greet` depends on another package than its files, which have its checksum, say
    let changed = lock.replace(&util, &other);
    assert_ne!(changed, lock);
    refused(changed, "'greet': fogu.lock says that it depends on util (", &installs);

    w.write("app/fogu.lock", &lock);
    assert!(w.ok("app", &["install"]).contains("nothing changed"));
    assert_eq!((w.ok("app", &["run"]).as_str(), w.read("app/fogu.lock")), ("original\n", lock));
}

/// What a refusal says is true of the package that it refuses, and the repair that it gives works for it.
#[test]
fn a_refusal_says_how_to_repair() {
    let w = World::new("packages_repair");
    w.publish("util", "util", None, "");
    let commit = w.publish("greet", "original", None, &format!("\"util\": \"{}\"", w.url("util")));
    let url = w.url("greet");
    let store = format!("home/fogu_modules/greet@{}", &commit[..12]);
    let uses = "import { version } from \"greet\"\nfn main() { print(version()) }\n";
    w.ok("app", &["add", &url]);
    w.main(uses);
    assert_eq!(w.ok("app", &["run"]), "original\n");
    let lock = w.read("app/fogu.lock");
    let lib = w.read(&format!("{store}/src/lib.fg"));

    // files that the system writes in the folders that somebody opens: named, and not accepted
    w.write(&format!("{store}/.DS_Store"), "");
    w.fails("app", &["run"], "\n  the folder has '.DS_Store', which the system may have written: delete that file\n  to repair: delete ");
    let o = w.fogu("app", &["audit"]);
    assert!(code(&o) == 1 && stdout(&o).contains("; the folder has '.DS_Store', which the system may have written"), "{}", stdout(&o));
    w.write(&format!("{store}/src/._lib.fg"), "");
    w.fails("app", &["run"], "the folder has '.DS_Store', 'src/._lib.fg', which the system may have written: delete those files");
    for file in [".DS_Store", "src/._lib.fg"] {
        std::fs::remove_file(w.dir.path(&format!("{store}/{file}"))).unwrap();
    }
    assert_eq!(w.ok("app", &["run"]), "original\n");

    // `--frozen` writes nothing, so it does not say that the lock now has a checksum
    let at = lock.find("sha256-").unwrap();
    let without = lock.replace(&lock[at..at + 71], "");
    w.write("app/fogu.lock", &without);
    let o = w.fogu("app", &["install", "--frozen"]);
    assert!(code(&o) != 0 && stderr(&o).contains("fogu.lock has no checksum for 'greet': run 'fogu install' without --frozen") && !stderr(&o).contains("warning"), "{}", stderr(&o));
    assert_eq!(w.read("app/fogu.lock"), without);
    w.write("app/fogu.lock", &lock);

    // a copy in the project that was changed: how to go back, and how to keep it; `fogu install` says it too
    for file in ["fogu.json", "src/lib.fg"] {
        w.write(&format!("app/fogu_modules/greet/{file}"), &w.read(&format!("{store}/{file}")));
    }
    assert_eq!(w.ok("app", &["run"]), "original\n");
    assert!(w.ok("app", &["install"]).contains("nothing changed"));
    w.write("app/fogu_modules/greet/src/lib.fg", &lib.replace("original", "patched"));
    let copy = "package 'greet' is not what fogu.lock says: the copy that the project has of it has other files";
    let keep = "to keep what the copy has: 'fogu add greet@link:./fogu_modules/greet'";
    for args in [&["run"][..], &["install"]] {
        let o = w.fogu("app", args);
        assert!(code(&o) != 0 && stderr(&o).contains(copy) && stderr(&o).contains("to use the package of fogu.lock: delete ") && stderr(&o).contains(keep), "{args:?}: {}", stderr(&o));
    }
    assert_eq!(w.fogu("app", &["audit"]).status.code(), Some(1));
    w.ok("app", &["add", "greet@link:./fogu_modules/greet"]);
    assert_eq!(w.ok("app", &["run"]), "patched\n");
    let linked = w.read("app/fogu.lock");
    assert!(linked.contains("\"util\"") && linked.contains("\"commit\": \"link\""), "what the copy depends on stays in the lock: {linked}");
    assert!(w.ok("app", &["audit"]).contains("0 problem(s)"));
    std::fs::remove_dir_all(w.dir.path("app/fogu_modules")).unwrap();
    w.ok("app", &["add", &url]);
    assert_eq!((w.ok("app", &["run"]).as_str(), w.read("app/fogu.lock")), ("original\n", lock));

    // a package of the user is installed with `-g`
    w.write("alone/a.fg", uses);
    w.ok("alone", &["add", "-g", &url]);
    assert_eq!(w.ok("alone", &["a.fg"]), "original\n");
    w.write(&format!("{store}/src/lib.fg"), &lib.replace("original", "changed!"));
    w.fails("alone", &["a.fg"], "and run 'fogu install -g', which gets the package again");
    std::fs::remove_dir_all(w.dir.path(&store)).unwrap();
    w.fails("alone", &["a.fg"], "package 'greet' is not installed: run 'fogu install -g'");
    w.ok("alone", &["install", "-g"]);
    assert_eq!(w.ok("alone", &["a.fg"]), "original\n");

    // the names of the files of a package are those of its checksum, in every system
    w.publish("names", "names", None, "");
    w.write("names/src/lib.fg", "import { extra } from \"./Extra\"\nexport fn version(): str { return extra() }\n");
    w.write("names/src/extra.fg", "export fn extra(): str { return \"extra\" }\n");
    w.git("names", &["add", "."]);
    w.git("names", &["commit", "-q", "-m", "another capital"]);
    w.ok("app", &["add", &w.url("names")]);
    w.main("import { version } from \"names\"\nfn main() { print(version()) }\n");
    let o = w.fogu("app", &["run"]);
    assert!(code(&o) != 0 && stderr(&o).contains("module './Extra' not found") && stderr(&o).contains("the package has 'src/extra.fg': the names of its files are compared exactly"), "{}", stderr(&o));
    w.write("entry/fogu.json", "{\"name\": \"entry\", \"version\": \"0.1.0\", \"entry\": \"src/Lib.fg\"}");
    w.write("entry/src/lib.fg", "export fn version(): str { return \"entry\" }\n");
    w.git("entry", &["init", "-q", "-b", "main"]);
    w.git("entry", &["add", "."]);
    w.git("entry", &["commit", "-q", "-m", "entry"]);
    w.ok("app", &["add", &w.url("entry")]);
    w.main("import { version } from \"entry\"\nfn main() { print(version()) }\n");
    let o = w.fogu("app", &["run"]);
    let said = "package 'entry': its fogu.json says that its entry is 'src/Lib.fg', and the package has no file with this name";
    assert!(code(&o) != 0 && stderr(&o).contains(said) && stderr(&o).contains("the package has 'src/lib.fg'"), "{}", stderr(&o));
}

/// A package of git with a submodule: git has the commit of the submodule and not its files, and nothing is
/// fetched for it. The package is what its own repository has.
#[test]
fn a_submodule_is_not_fetched() {
    let w = World::new("packages_submodule");
    w.publish("inner", "inner", None, "");
    w.publish("outer", "outer", None, "");
    let inner = w.dir.path("inner").display().to_string();
    w.git("outer", &["-c", "protocol.file.allow=always", "submodule", "add", "-q", &inner, "vendor/inner"]);
    w.git("outer", &["commit", "-q", "-m", "a submodule"]);
    assert!(w.dir.path("outer/vendor/inner/src/lib.fg").is_file(), "the repository has the submodule");
    let commit = w.git("outer", &["rev-parse", "HEAD"]);
    w.ok("app", &["add", &w.url("outer")]);
    let store = w.dir.path(&format!("home/fogu_modules/outer@{}", &commit[..12]));
    assert!(store.join(".gitmodules").is_file() && store.join("src/lib.fg").is_file());
    let files = |folder: PathBuf| std::fs::read_dir(folder).map_or(0, |all| all.count());
    assert_eq!(files(store.join("vendor/inner")), 0, "the files of the submodule were fetched");
    w.main("import { version } from \"outer\"\nfn main() { print(version()) }\n");
    assert_eq!(w.ok("app", &["run"]), "outer\n");
    assert!(w.ok("app", &["audit"]).contains("0 problem(s)"));
    w.main("import { version } from \"outer/vendor/inner/src/lib\"\nfn main() { print(version()) }\n");
    w.fails("app", &["run"], "not found");
}

/// An archive whose members try to leave the folder where it is opened: a name with `..`, an absolute name, a
/// link and then a file with its name, a folder that is a link, and a hard link to a file outside. Whatever
/// the `tar` of the system does with each one, nothing outside the store is written, and what enters the store
/// is a package: regular files of its own.
#[cfg(unix)]
#[test]
fn an_archive_does_not_write_outside() {
    use std::os::unix::fs::MetadataExt;
    let w = World::new("packages_archives");
    /// A member of a tar file: `kind` is `0` for a file, `1` for a hard link, `2` for a symbolic link.
    fn member(prefix: &str, name: &str, kind: u8, link: &str, content: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        let mut put = |at: usize, text: &[u8]| header[at..at + text.len()].copy_from_slice(text);
        put(0, name.as_bytes());
        put(100, b"0000644\0");
        put(108, b"0000000\0");
        put(116, b"0000000\0");
        put(124, format!("{:011o}\0", content.len()).as_bytes());
        put(136, b"00000000000\0");
        put(148, b"        ");
        put(156, &[kind]);
        put(157, link.as_bytes());
        put(257, b"ustar\0");
        put(263, b"00");
        put(345, prefix.as_bytes());
        let sum: u32 = header.iter().map(|b| *b as u32).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut out = header.to_vec();
        out.extend(content);
        out.resize(out.len().div_ceil(512) * 512, 0);
        out
    }
    /// The same bytes as a gzip file, without compressing them.
    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        let blocks: Vec<&[u8]> = data.chunks(65535).collect();
        for (i, block) in blocks.iter().enumerate() {
            out.push((i + 1 == blocks.len()) as u8);
            out.extend((block.len() as u16).to_le_bytes());
            out.extend((!(block.len() as u16)).to_le_bytes());
            out.extend(*block);
        }
        let mut crc = !0u32;
        for byte in data {
            crc ^= *byte as u32;
            (0..8).for_each(|_| crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 });
        }
        out.extend((!crc).to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out
    }
    // the archive is opened in home/.tmp/<process>/files: four folders up is the folder of this test
    let root = fogu::driver::canonicalize(&w.dir.path("")).unwrap().display().to_string();
    let file = |name: &str, text: &str| member("", name, b'0', "", text.as_bytes());
    let cases: Vec<(&str, Vec<Vec<u8>>)> = vec![
        ("dots", vec![file("dots/../../../../../escaped.fg", "escaped")]),
        ("absolute", vec![member(&root, "escaped.fg", b'0', "", b"escaped")]),
        ("through", vec![member("", "through/link", b'2', "../../../../../secret.txt", b""), file("through/link", "written through the link")]),
        ("folder", vec![member("", "folder/up", b'2', "../../../../..", b""), file("folder/up/escaped.fg", "escaped")]),
        ("hard", vec![member("", "hard/same", b'1', "../../../../secret.txt", b""), file("hard/same", "written through the hard link")]),
    ];
    w.write("secret.txt", "secret");
    for (case, hostile) in cases {
        let mut tar = file(&format!("{case}/fogu.json"), &format!("{{\"name\": \"{case}\", \"version\": \"0.1.0\"}}"));
        tar.extend(file(&format!("{case}/main.fg"), "export fn version(): str { return \"runs\" }\n"));
        hostile.iter().for_each(|m| tar.extend(m));
        tar.resize(tar.len() + 1024, 0);
        std::fs::write(w.dir.path(&format!("{case}.tar.gz")), gzip(&tar)).unwrap();
        let o = w.fogu("app", &["add", &format!("../{case}.tar.gz")]);
        let said = format!("exit {}: {}{}", code(&o), stdout(&o), stderr(&o));
        // outside the store
        assert!(!w.dir.path("escaped.fg").exists() && !w.dir.path("home/escaped.fg").exists(), "{case}: a file was written outside; {said}");
        let secret = w.dir.path("secret.txt");
        assert_eq!((w.read("secret.txt").as_str(), std::fs::metadata(&secret).unwrap().nlink()), ("secret", 1), "{case}: a file outside was written or linked; {said}");
        assert!(!w.dir.path("home/.tmp").exists(), "{case}: something temporary was left; {said}");
        // inside it: a package or nothing
        fn only_files(folder: &Path) -> bool {
            std::fs::read_dir(folder).unwrap().flatten().all(|e| {
                let kind = e.file_type().unwrap();
                (kind.is_file() && e.metadata().unwrap().nlink() == 1) || (kind.is_dir() && only_files(&e.path()))
            })
        }
        if w.dir.path("home/fogu_modules").is_dir() {
            assert!(only_files(&w.dir.path("home/fogu_modules")), "{case}: the store has something that is not a file of its own; {said}");
        }
        if code(&o) == 0 {
            w.main(&format!("import {{ version }} from \"{case}\"\nfn main() {{ print(version()) }}\n"));
            assert_eq!(w.ok("app", &["run"]), "runs\n", "{case}");
            assert!(w.ok("app", &["audit"]).contains("0 problem(s)"), "{case}");
            w.ok("app", &["remove", case]);
        } else {
            assert!(!w.dir.path("app/fogu.lock").exists() || !w.read("app/fogu.lock").contains(case), "{case}: refused, and in the lock; {said}");
        }
        if std::env::var_os("FOGU_SHOW_ARCHIVES").is_some() {
            eprintln!("{case}: {}", said.lines().next().unwrap_or_default());
        }
    }
    // another kind of archive is not opened at all
    w.write("pack.zip", "PK");
    w.fails("app", &["add", "../pack.zip"], "is neither a folder nor a .tar.gz file");
}

/// A server of this computer, with what that of Fogu 0.8 answers.
#[test]
fn packages_of_the_server() {
    use std::io::{Read, Write};
    let mut w = World::new("packages_server");
    for version in ["0.1.0", "0.2.0"] {
        w.write("pack/mcu/fogu.json", &format!("{{\"name\": \"mcu\", \"version\": \"{version}\"}}"));
        w.write("pack/mcu/main.fg", &format!("export fn version(): str {{ return \"{version}\" }}\n"));
        let file = format!("{version}.tar.gz");
        let o = Command::new("tar").args(["-czf", &file, "-C", "pack", "mcu"]).current_dir(w.dir.path("")).output().unwrap();
        assert!(o.status.success(), "{}", stderr(&o));
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let folder = w.dir.path("");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = Vec::new();
            let mut part = [0; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut part).unwrap();
                request.extend(&part[..n]);
            }
            let request = String::from_utf8(request).unwrap();
            let asked = request.split(' ').nth(1).unwrap();
            let (status, body) = match asked.strip_prefix("/libs/mcu/") {
                Some(file) => ("200 OK", std::fs::read(folder.join(file)).unwrap()),
                None if asked == "/api/libs/mcu" => ("200 OK", br#"{"latest": "0.2.0", "versions": [{"version": "0.2.0"}, {"version": "0.1.0"}]}"#.to_vec()),
                None => ("404 Not Found", Vec::new()),
            };
            write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    w.server = Some(server.clone());
    w.main("import { version } from \"mcu\"\nfn main() { print(version()) }\n");
    w.ok("app", &["add", "mcu"]);
    assert_eq!(w.ok("app", &["run"]), "0.2.0\n");
    assert!(w.read("app/fogu.json").contains(&format!("\"mcu\": \"{server}/libs/mcu/0.2.0.tar.gz\"")));
    w.ok("app", &["add", "mcu@0.1.0"]);
    assert_eq!(w.ok("app", &["run"]), "0.1.0\n");
    w.fails("app", &["add", "mcu@9.0.0"], "'mcu' has no version 9.0.0");
    w.fails("app", &["add", "other"], "there is no package 'other'");

    // the archive is another one, and the store is empty
    std::fs::remove_dir_all(w.dir.path("home")).unwrap();
    w.ok("app", &["install"]);
    std::fs::remove_dir_all(w.dir.path("home")).unwrap();
    std::fs::copy(w.dir.path("0.2.0.tar.gz"), w.dir.path("0.1.0.tar.gz")).unwrap();
    w.fails("app", &["install"], "'mcu' is not what fogu.lock says: the archive");
}

#[test]
fn package_mistakes() {
    let w = World::new("packages_errors");
    w.fails("", &["add", "./app"], "this is not a project");
    w.fails("app", &["add"], "usage: fogu add");
    w.fails("app", &["add", "greet"], "there is no package 'greet'");
    w.fails("app", &["add", "../missing"], "'missing': ");
    w.fails("app", &["add", "app@../other"], "'app' is the name of this project");
    std::fs::create_dir(w.dir.path("plain")).unwrap();
    w.fails("app", &["add", "../plain"], "'plain' is not a Fogu package: it has neither fogu.json nor main.fg");
    w.write("plain/be.toml", "name = \"plain\"\n");
    w.fails("app", &["add", "../plain"], "be.toml: the project file is now fogu.json");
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
    let manifest = |source: &str| w.write("app/fogu.json", &format!("{{ \"name\": \"app\", \"link\": {{ \"add\": \"{source}\" }} }}"));
    w.write("app/src/add.fg", ADD);
    w.write("app/main.fg", "import { add } from \"./src/add\"\nfn main() { print(add(2, 3)) }\n");
    w.write("app/c/add.c", ADD_C);
    w.write("app/c/add.h", "#define EXTRA 0\n");

    manifest("./c");
    w.prints("app", "5\n");
    w.ok("app", &["build"]);
    manifest("./c/add.c");
    w.prints("app", "5\n");
    // a header that changes compiles the file again
    std::thread::sleep(std::time::Duration::from_millis(20));
    w.write("app/c/add.h", "#define EXTRA 1\n");
    w.prints("app", "6\n");
    w.write("app/tests/a.test.fg", "import { equal } from \"fogu:test\"\nimport { add } from \"../src/add\"\nfn test_one() { equal(add(1, 1), 3) }\nfn test_two() { equal(add(2, 2), 5) }\n");
    assert!(w.ok("app", &["test"]).contains("2 passed, 0 failed"));

    manifest("./other");
    w.fails("app", &["run"], "\"link\": add:");
    manifest("libadd");
    w.fails("app", &["run"], "unknown source 'libadd'");
    manifest("./src");
    w.fails("app", &["run"], "no Cargo.toml, go.mod or .c files");
    manifest("package");
    w.fails("app", &["run"], "there is no package with this name");
    w.write("app/empty/x.c", "int unused;\n");
    manifest("./empty");
    for mode in [&["build", "run"][..], &["run"]] {
        w.fails("app", mode, "no library has a function");
    }
    // checking needs no library
    w.ok("app", &["check"]);
}

/// The other way: C calls a function that it receives, now and later, and one that it knows by its name. In a thread
/// that C started there is no task, and the program ends with a message.
#[test]
fn c_calls_the_program() {
    const C: &str = r#"#include <stdint.h>
typedef int64_t (*fn)(int64_t v, void *data);
extern int8_t negated(int8_t v);
extern uint32_t depth(uint32_t n);
static fn kept;
int64_t twice(fn f, void *data) { kept = f; return f(1, data) + f(2, data); }
int64_t later(int64_t v, void *data) { return kept(v, data); }
int32_t named(void) { return negated(5); }
uint32_t down(uint32_t n) { return n ? 1 + depth(n - 1) : 0; }
#ifdef _WIN32
#include <windows.h>
static DWORD WINAPI go(LPVOID data) { kept(1, data); return 0; }
void elsewhere(void *data) { WaitForSingleObject(CreateThread(0, 0, go, data, 0, 0), INFINITE); }
#else
#include <pthread.h>
static void *go(void *data) { kept(1, data); return 0; }
void elsewhere(void *data) { pthread_t t; if (!pthread_create(&t, 0, go, data)) pthread_join(t, 0); }
#endif
"#;
    const MAIN: &str = r#"
extern fn twice(f: fn(int, *mut int): int, data: *mut int): int
extern fn later(v: int, data: *mut int): int
extern fn named(): i32
extern fn down(n: u32): u32
extern fn elsewhere(data: *mut int)

extern fn negated(v: i8): i8 { return -v }
extern fn depth(n: u32): u32 { unsafe { return down(n) } }

fn count(v: int, data: *mut int): int {
    unsafe { *data = *data + 1 }
    return v * 10
}

fn main() {
    let calls = 0
    unsafe {
        print(twice(count, &mut calls), later(7, &mut calls), calls)
        print(named(), down(100))
        ELSEWHERE
    }
}
"#;
    let w = World::new("native_callbacks");
    w.write("app/fogu.json", "{ \"name\": \"app\", \"link\": { \"c\": \"./c\" } }");
    w.write("app/c/calls.c", C);
    w.write("app/main.fg", &MAIN.replace("ELSEWHERE", ""));
    for mode in [["run", "-O0"], ["run", "-O2"]] {
        assert_eq!(w.ok("app", &mode), "30 70 3\n-5 100\n");
    }
    w.ok("app", &["build"]);
    let built = || Command::new(w.dir.path("app/build/app")).output().unwrap();
    assert_eq!(stdout(&built()).replace('\r', ""), "30 70 3\n-5 100\n");
    w.write("app/main.fg", &MAIN.replace("ELSEWHERE", "elsewhere(&mut calls)"));
    w.fails("app", &["run"], "from a thread that is not of Fogu");
    w.ok("app", &["build"]);
    let output = built();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("from a thread that is not of Fogu"));
}

/// C calls it when the process ends: what the program had is freed, and in `fogu run` its code too.
#[test]
fn c_calls_the_program_after_its_end() {
    let w = World::new("native_late");
    w.write("app/fogu.json", "{ \"name\": \"app\", \"link\": { \"c\": \"./c\" } }");
    w.write("app/c/late.c", "#include <stdlib.h>\nint at_the_end(void (*f)(void)) { return atexit(f); }\n");
    w.write(
        "app/main.fg",
        "extern fn at_the_end(f: fn()): i32\nlet words: list<String> = [\"a\"]\n\
         fn last() { print(\"never\", words.len()) }\nfn main() { unsafe { print(at_the_end(last)) } }\n",
    );
    let late = |o: std::process::Output| {
        assert_eq!(stdout(&o).replace('\r', ""), "0\n");
        assert!(stderr(&o).contains("after the end of 'main'"), "{}", stderr(&o));
        assert_eq!(o.status.code(), Some(1));
    };
    late(w.fogu("app", &["run"]));
    w.ok("app", &["build"]);
    late(Command::new(w.dir.path("app/build/app")).output().unwrap());
}

/// `extern blocking fn`: this function of C only ends when another task goes on and says it.
#[test]
fn c_does_not_stop_the_other_tasks() {
    let w = World::new("native_blocking");
    w.write("app/fogu.json", "{ \"name\": \"app\", \"link\": { \"c\": \"./c\" } }");
    w.write(
        "app/c/wait.c",
        "#include <stdatomic.h>\n#include <stdint.h>\nstatic atomic_int said;\nvoid say(void) { atomic_store(&said, 1); }\n\
         int64_t wait_for_it(const char *text, int8_t less, double more) { while (!atomic_load(&said)) { } return text[0] + less + (int64_t)more; }\n",
    );
    w.write(
        "app/main.fg",
        "extern fn say()\nextern blocking fn wait_for_it(text: str, less: i8, more: float): int\n\
         fn waits(n: int): int { unsafe { return wait_for_it(`A${n}`, i8(-5), 100.5) } }\n\
         fn main() {\n    const t = fg waits(1)\n    const u = fg waits(2)\n    fg nothing()\n    let sum = 0\n    const c = chan<int>()\n\
         \x20   fg gives(c)\n    sum += <-c ?? 0\n    unsafe { say() }\n    print(sum, <-t, <-u)\n}\n\
         fn nothing() {}\nfn gives(c: chan<int>) { c <- 7 }\n",
    );
    for mode in [["run", "-O0"], ["run", "-O2"]] {
        assert_eq!(w.ok("app", &mode), "7 160 160\n");
    }
    w.ok("app", &["build"]);
    let output = Command::new(w.dir.path("app/build/app")).output().unwrap();
    assert_eq!(stdout(&output).replace('\r', ""), "7 160 160\n");
}

/// A library of `[link]` does not bring TLS into a program that does not use it: only what `main` gets to
/// decides, as without one. TLS is most of the size of a program on macOS and Windows.
#[test]
fn links_c_without_tls_that_is_not_used() {
    let w = World::new("native_tls");
    w.write("app/fogu.json", "{ \"name\": \"app\", \"link\": { \"add\": \"./c\" } }");
    w.write("app/src/add.fg", ADD);
    w.write("app/c/add.c", ADD_C);
    w.write("app/c/add.h", "#define EXTRA 0\n");
    let has_tls = |main: &str| {
        w.write("app/main.fg", main);
        w.ok("app", &["build"]);
        let built = std::fs::read(w.dir.path(if cfg!(windows) { "app/build/app.exe" } else { "app/build/app" })).unwrap();
        let output = Command::new(w.dir.path("app/build/app")).output().unwrap();
        assert_eq!(stdout(&output).replace('\r', ""), "5 true\n");
        // the cryptography of rustls
        built.windows(9).any(|w| w == b"ring_core")
    };
    let plain = "import { add } from \"./src/add\"\nimport * as http from \"fogu:http\"\n\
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
    for (file, text) in [("fogu.json", r#"{ "name": "sum", "entry": "src/lib.fg", "link": { "add": "./c" } }"#), ("src/lib.fg", ADD), ("c/add.c", ADD_C), ("c/add.h", "#define EXTRA 0\n")] {
        w.write(&format!("sum/{file}"), text);
    }
    w.git("sum", &["init", "-q"]);
    w.git("sum", &["add", "."]);
    w.git("sum", &["commit", "-qm", "one"]);
    w.write("app/main.fg", main);
    let folder = w.dir.path("sum").display().to_string().replace('\\', "/");
    let url = if folder.starts_with('/') { format!("git+file://{folder}") } else { format!("git+file:///{folder}") };
    w.ok("app", &["add", &format!("sum@{url}")]);
    let manifest = w.read("app/fogu.json");

    for mode in ["run", "jit", "build"] {
        w.fails("app", &[mode], "the package 'sum' has native code");
    }
    w.write("app/fogu.json", &manifest.replacen('{', "{ \"link\": { \"sum\": \"package\" },", 1));
    w.prints("app", "5\n");
    // the store did not change
    w.ok("app", &["install", "--frozen"]);

    // the C of a package is compiled even if no file imports it: it is verified as its Fogu code is
    let stored = std::fs::read_dir(w.dir.path("home/fogu_modules")).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("sum@")).unwrap().path();
    w.write("app/main.fg", "extern fn native_add(a: int, b: int): int\nfn main() { unsafe { print(native_add(2, 3)) } }\n");
    w.prints("app", "5\n");
    std::fs::write(stored.join("c/add.h"), "#define EXTRA 1\n").unwrap();
    for mode in [&["run"][..], &["jit"], &["build"], &["build", "run"]] {
        let o = w.fogu("app", mode);
        assert!(code(&o) != 0 && stderr(&o).contains("package 'sum' is not what fogu.lock says") && stdout(&o).is_empty(), "{mode:?}: {}{}", stdout(&o), stderr(&o));
    }
    std::fs::write(stored.join("c/add.h"), "#define EXTRA 0\n").unwrap();
    w.write("app/main.fg", main);
    w.prints("app", "5\n");

    // a local folder is code of the same person
    for source in ["file:../sum", "link:../sum"] {
        w.write("app/fogu.json", &format!("{{ \"dependencies\": {{ \"sum\": \"{source}\" }} }}"));
        w.ok("app", &["install"]);
        w.prints("app", "5\n");
    }
}

/// What is built of the native code of a package is kept by the checksum of the package, and built from a
/// copy of the verified files: an object of another version, or of other files, is never linked.
#[test]
fn the_objects_of_a_package_are_those_of_its_files() {
    let w = World::new("native_versions");
    // two versions in archives, which keep the dates of the files: those of the second one are older than what
    // is built of the first
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    for (version, extra) in [(1, 100), (2, 0)] {
        let files = [
            ("fogu.json", format!("{{ \"name\": \"sum\", \"version\": \"{version}.0.0\", \"entry\": \"src/lib.fg\", \"link\": {{ \"add\": \"./c\" }} }}")),
            ("src/lib.fg", ADD.to_string()),
            ("c/add.c", ADD_C.to_string()),
            ("c/add.h", format!("#define EXTRA {extra}\n")),
            ("tools/make.sh", "#!/bin/sh\n".to_string()),
        ];
        for (file, text) in files {
            w.write(&format!("v{version}/sum/{file}"), &text);
            std::fs::File::options().write(true).open(w.dir.path(&format!("v{version}/sum/{file}"))).unwrap().set_modified(old).unwrap();
        }
        #[cfg(unix)]
        std::fs::set_permissions(w.dir.path(&format!("v{version}/sum/tools/make.sh")), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        // without the `._` files that the tar of macOS adds, which have the names of the C files
        let o = Command::new("tar").env("COPYFILE_DISABLE", "1").args(["-czf", &format!("sum-{version}.tar.gz"), "-C", &format!("v{version}"), "sum"]).current_dir(w.dir.path("")).output().unwrap();
        assert!(o.status.success(), "{}", stderr(&o));
    }
    w.write("app/main.fg", "import { add } from \"sum\"\nfn main() { print(add(2, 3)) }\n");
    w.ok("app", &["add", "sum@../sum-1.tar.gz"]);
    w.prints("app", "105\n");
    w.ok("app", &["add", "sum@../sum-2.tar.gz"]);
    w.prints("app", "5\n");

    // the compilers read a copy that is in the project, and it is summed before each use
    let inside = |folder: PathBuf, start: &str| std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with(start));
    let target = inside(w.dir.path("app/build/.native"), "").unwrap();
    let copy = inside(target.clone(), "sum@").expect("a folder with the checksum in its name").join(".package");
    assert_eq!(std::fs::read_to_string(copy.join("c/add.h")).unwrap(), "#define EXTRA 0\n");
    assert_eq!(std::fs::read_dir(&target).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("sum")).count(), 1, "what was built of the other version is gone");
    // a file that can run, such as a script that the build of the package starts, is one in the copy too
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let runs = |file: &str| std::fs::metadata(copy.join(file)).unwrap().permissions().mode() & 0o111 != 0;
        assert!(runs("tools/make.sh") && !runs("c/add.h"));
    }
    std::fs::write(copy.join("c/add.h"), "#define EXTRA 7\n").unwrap();
    w.prints("app", "5\n");
    assert_eq!(std::fs::read_to_string(copy.join("c/add.h")).unwrap(), "#define EXTRA 0\n");

    // what is left behind goes: where it was built before the checksum was in the name, and what a `fogu` that
    // stopped was making; not what one may be making now
    let (before, left, now) = (target.join("sum"), target.join("sum@0123456789abcdef.1.new"), target.join("sum@0123456789abcdef.2.new"));
    for folder in [&before, &left, &now] {
        std::fs::create_dir_all(folder.join("add")).unwrap();
    }
    #[cfg(unix)]
    std::fs::File::open(&left).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200)).unwrap();
    w.prints("app", "5\n");
    assert!(!before.exists() && now.exists() && (cfg!(not(unix)) || !left.exists()));

    // the copy cannot be written: it is the folder of the project that has a problem, not the package
    std::fs::remove_dir_all(w.dir.path("app/build")).unwrap();
    w.write("app/build", "a file");
    for args in [&["run"][..], &["jit"]] {
        let o = w.fogu("app", args);
        assert!(code(&o) != 0 && stderr(&o).contains("cannot write ") && !stderr(&o).contains("delete") && !stderr(&o).contains("fogu install"), "{args:?}: {}", stderr(&o));
    }
    std::fs::remove_file(w.dir.path("app/build")).unwrap();
    w.prints("app", "5\n");
}

/// Only where the languages are installed, unless `FOGU_REQUIRE_NATIVE` (such as `zig,go`, set in CI) names
/// them: then a missing one fails.
#[test]
fn links_zig_and_go() {
    let w = World::new("native_others");
    let has = |program: &str, argument: &str| Command::new(program).arg(argument).output().is_ok_and(|o| o.status.success());
    let required = std::env::var("FOGU_REQUIRE_NATIVE").unwrap_or_default();
    let required: Vec<&str> = required.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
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
    w.write("app/main.fg", "extern fn native_add(a: int, b: int): int\nfn main() { unsafe { print(native_add(2, 3)) } }\n");
    w.write("app/add.zig", "export fn native_add(a: i64, b: i64) i64 {\n    return a + b;\n}\n");
    w.write("app/go/go.mod", "module add\n\ngo 1.21\n");
    w.write("app/go/add.go", "package main\n\nimport \"C\"\n\n//export native_add\nfunc native_add(a int64, b int64) int64 { return a + b }\n\nfunc main() {}\n");
    for (program, argument, source) in [("zig", "version", "./add.zig"), ("go", "version", "./go")] {
        if !has(program, argument) {
            assert!(!required.contains(&program), "FOGU_REQUIRE_NATIVE has {program}, and there is no {program} here");
            eprintln!("skipped: no {program} here");
            continue;
        }
        w.write("app/fogu.json", &format!("{{ \"link\": {{ \"add\": \"{source}\" }} }}"));
        for mode in [&["build", "run"][..], &["run"]] {
            assert_eq!(fogu(mode), "5\n", "{program} {mode:?}");
        }
        fogu(&["build"]);
    }
}
