//! `fogu:embedded` with a project: `"embed"`, `--embed`, and an executable that goes to another place.

use super::integration::code;
use super::*;

fn at(dir: &Path, args: &[&str]) -> Output {
    let fogu = fogu::driver::canonicalize(Path::new(FOGU)).unwrap();
    Command::new(fogu).args(args).current_dir(dir).output().unwrap()
}

const PROGRAM: &str = r#"import * as embedded from "fogu:embedded"
import fs from "fogu:fs"
import * as stderr from "fogu:process/stderr"
fn main() {
    const files = embedded.project()
    print(files.files())
    print(files.readText("public/index.html")?, embedded.text("../notes.txt"))
    const page = files.asset("public/index.html")?
    print(fs.readText(page)?)
    stderr.write(page)
}
"#;

fn project(tag: &str, manifest: &str) -> Scratch {
    let dir = Scratch::new(tag);
    for folder in ["src", "public/img", "public/node_modules/x", "templates"] {
        std::fs::create_dir_all(dir.path(folder)).unwrap();
    }
    dir.write("fogu.json", manifest);
    dir.write("src/main.fg", PROGRAM);
    dir.write("notes.txt", "notes");
    dir.write("public/index.html", "<p>");
    dir.write("public/.env", "secret");
    dir.write("public/node_modules/x/a.js", "x");
    std::fs::write(dir.path("public/img/a.png"), [0, 159, 146, 150]).unwrap();
    dir.write("templates/a.html", "a");
    dir.write("templates/a.txt", "a");
    dir
}

#[test]
fn a_project_embeds_what_it_says() {
    let dir = project("embedded_project", r#"{ "name": "app", "entry": "src/main.fg", "embed": ["public", "templates/*.html"] }"#);
    let wanted = "[public/img/a.png, public/index.html, templates/a.html]\n<p> notes\n<p>\n";
    let o = at(&dir.path(""), &["run"]);
    assert_eq!((code(&o), stdout(&o).as_str()), (0, wanted), "{}", stderr(&o));
    // a file with its own name goes in, also a hidden one
    let o = at(&dir.path(""), &["--compile", "--embed", "public/.env"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));

    // the executable has the files, also when those of the project are gone
    let elsewhere = Scratch::new("embedded_elsewhere");
    let app = elsewhere.path(if cfg!(windows) { "app.exe" } else { "app" });
    std::fs::copy(dir.path("dist").join(app.file_name().unwrap()), &app).unwrap();
    drop(dir);
    let o = Command::new(&app).current_dir(elsewhere.path("")).output().unwrap();
    assert_eq!((code(&o), stdout(&o)), (0, wanted.replace("[public/img", "[public/.env, public/img")), "{}", stderr(&o));
    // what `asset` wrote went away with the program
    let page = stderr(&o).trim().to_string();
    assert!(page.contains("fogu-embedded-") && !Path::new(&page).exists(), "{page}");
}

#[test]
fn what_cannot_be_embedded_is_said() {
    let dir = project("embedded_errors", r#"{ "embed": ["nothing"] }"#);
    let says = |manifest: &str, message: &str| {
        dir.write("fogu.json", manifest);
        let o = at(&dir.path(""), &["run", "src/main.fg"]);
        assert!(code(&o) != 0 && stderr(&o).contains(message), "{}", stderr(&o));
    };
    says(r#"{ "embed": ["nothing"] }"#, "embed: 'nothing' has no files");
    says(r#"{ "embed": ["../x"] }"#, "is outside the project");
    says(r#"{ "embed": ["*.nothing"] }"#, "embed: '*.nothing' has no files");
    says("{}", "no files were chosen");
    #[cfg(unix)]
    {
        let outside = Scratch::new("embedded_outside");
        std::os::unix::fs::symlink(outside.write("secret.txt", "secret"), dir.path("public/link.txt")).unwrap();
        says(r#"{ "embed": ["public"] }"#, "is a link to a file outside the project");
    }
}
