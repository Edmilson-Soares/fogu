//! What helps while a program is written: `.env`, the scripts of `fogu.toml` and `--watch`.

use super::integration::code;
use super::*;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(fogu::driver::canonicalize(Path::new(FOGU)).unwrap());
    c.args(args).current_dir(dir);
    for name in ["FOGU_DOTENV", "FOGU_T_A", "FOGU_T_B"] {
        c.env_remove(name);
    }
    c
}

const SHOW: &str = "import * as process from \"fogu:process\"
fn main() {
    print(process.env(\"FOGU_T_A\") ?? \"nil\", process.env(\"FOGU_T_B\") ?? \"nil\", process.env(\"FOGU_FROM_DOTENV\") == nil)
    print(process.args)
}
";

fn app(name: &str) -> Scratch {
    let dir = Scratch::new(name);
    std::fs::create_dir_all(dir.path("src")).unwrap();
    dir.write("fogu.toml", "name = \"app\"\n[scripts]\nshow = \"fogu run --\"\none = 'fogu -p \"1 + 1\"'\n");
    dir.write("src/main.fg", SHOW);
    dir.write(".env", "FOGU_T_A=\"from the file\"\nFOGU_T_B=b\n");
    dir
}

fn first(mut c: Command) -> String {
    let o = c.output().unwrap();
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    stdout(&o).lines().next().unwrap_or_default().to_string()
}

#[test]
fn the_program_receives_the_variables_of_the_file() {
    let dir = app("dev_env");
    for args in [&["run"][..], &["build", "run"], &["show"], &["src/main.fg"]] {
        assert_eq!(first(command(&dir.path(""), args)), "from the file b true", "{args:?}");
    }
    // the folder of the project, from any other of it
    assert_eq!(first(command(&dir.path("src"), &["main.fg"])), "from the file b true");
    let mut system = command(&dir.path(""), &["run"]);
    system.env("FOGU_T_A", "from the system");
    assert_eq!(first(system), "from the system b true");
    let mut none = command(&dir.path(""), &["run"]);
    none.env("FOGU_DOTENV", "0");
    assert_eq!(first(none), "nil nil true");
    dir.write(".env", "FOGU_T_A=1\nwrong\n");
    let o = command(&dir.path(""), &["run"]).output().unwrap();
    assert!(code(&o) == 1 && stderr(&o).contains(".env:2: expected NAME=value"), "{}", stderr(&o));
}

#[test]
fn scripts() {
    let dir = app("dev_scripts");
    let out = |args: &[&str]| stdout(&command(&dir.path("src"), args).output().unwrap());
    assert_eq!(out(&["one"]), "2\n");
    assert_eq!(out(&["run", "one"]), "2\n");
    assert_eq!(out(&["show", "a b", "-c"]).lines().nth(1), Some("[a b, -c]"));
    let o = command(&dir.path(""), &["other"]).output().unwrap();
    assert!(code(&o) == 2 && stderr(&o).contains("`other` is not a command, a file or a script (the scripts are: one, show)"), "{}", stderr(&o));
}

/// Ends with the test, also if it fails.
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn watch_runs_again_after_a_change() {
    let dir = app("dev_watch");
    let program = |text: &str| format!("import * as process from \"fogu:process\"\nimport * as time from \"fogu:time\"\nfn main() {{ print(\"{text}\", process.env(\"FOGU_T_B\") ?? \"nil\") time.sleep(60000) }}\n");
    dir.write("src/main.fg", &program("one"));
    let log = dir.path("log.txt");
    let file = std::fs::File::create(&log).unwrap();
    let child = command(&dir.path(""), &["run", "--watch"]).stdin(Stdio::null()).stdout(file.try_clone().unwrap()).stderr(file).spawn().unwrap();
    let _running = Running(child);
    let wait = |text: &str| {
        let start = Instant::now();
        while !std::fs::read_to_string(&log).unwrap().contains(text) {
            assert!(start.elapsed() < Duration::from_secs(60), "{text:?} is not in:\n{}", std::fs::read_to_string(&log).unwrap());
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    wait("one b\n");
    dir.write("src/main.fg", &program("second"));
    wait("changed, running again");
    wait("second b\n");
    dir.write(".env", "FOGU_T_B=new value\n");
    wait("second new value\n");
    // a mistake does not end it
    dir.write("src/main.fg", "fn main() { print(nothing) }\n");
    wait("undefined variable 'nothing'");
    wait("waiting for a change");
    dir.write("src/main.fg", &program("third"));
    wait("third new value\n");
}

#[test]
fn watch_only_where_it_makes_sense() {
    let dir = app("dev_watch_wrong");
    for (args, message) in [
        (&["build", "--watch"][..], "`--watch` is for"),
        (&["run", "--watch", "nothing.fg"], "there is no such file or folder"),
        (&["-e", "print(1)", "--", "--watch"], ""),
    ] {
        let o = command(&dir.path(""), args).output().unwrap();
        assert!((code(&o) == 1) != message.is_empty() && stderr(&o).contains(message), "{args:?}: {}", stderr(&o));
    }
}
