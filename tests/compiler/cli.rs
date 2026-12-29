//! `fogu:cli` with the arguments of a real program: `run` prints and ends it.

use super::integration::code;
use super::*;

const PROGRAM: &str = "import * as cli from \"fogu:cli\"
fn main() {
    let app = cli.command(\"greet\", \"Says hello\")
    app.version = \"2.1.0\"
    app.int(\"times\", \"n\", 1, \"How many times\")
    app.flag(\"loud\", \"l\", \"In capitals\")
    app.argument(\"name\", cli.TEXT, \"Who to greet\")
    const m = app.run()
    for _ in 0..m.int(\"times\") { print(m.bool(\"loud\") ? \"HELLO\" : \"hello\", m.text(\"name\")) }
    print(cli.args())
}
";

const HELP: &str = "Says hello

Usage: greet [options] <name>

Arguments:
  <name>  Who to greet

Options:
  -n, --times <int>  How many times [default: 1]
  -l, --loud         In capitals
  -h, --help         Show this help
  -V, --version      Show the version
";

#[test]
fn run_reads_the_arguments_of_the_program() {
    let dir = Scratch::new("cli_run");
    let file = dir.write("greet.fg", PROGRAM);
    for cmd in ["run", "build run"] {
        let with = |args: &[&str]| {
            let mut c = Command::new(FOGU);
            c.args(cmd.split(' ')).arg(&file);
            if cmd != "run" {
                c.arg("-o").arg(fogu::driver::executable_name(dir.path("greet")));
            }
            c.arg("--").args(args).output().unwrap()
        };
        let o = with(&["-ln", "2", "Ana"]);
        assert_eq!((code(&o), stdout(&o).as_str(), stderr(&o).as_str()), (0, "HELLO Ana\nHELLO Ana\n[-ln, 2, Ana]\n", ""), "{cmd}");
        let o = with(&["--", "-x"]);
        assert_eq!((code(&o), stdout(&o).as_str()), (0, "hello -x\n[--, -x]\n"), "{cmd}");
        // what was asked for goes to the output, and it is not a failure
        for args in [&["--help"][..], &["-h"], &["Ana", "-lh"]] {
            let o = with(args);
            assert_eq!((code(&o), stdout(&o).as_str(), stderr(&o).as_str()), (0, HELP, ""), "{cmd} {args:?}");
        }
        let o = with(&["--version"]);
        assert_eq!((code(&o), stdout(&o).as_str(), stderr(&o).as_str()), (0, "greet 2.1.0\n", ""), "{cmd}");
        // an error goes to the errors, with 2, and the program does not go on
        for (args, message) in [
            (&[][..], "the argument <name> is missing"),
            (&["Ana", "--times", "many"], "invalid value 'many' for '--times': not a whole number"),
            (&["Ana", "--time", "2"], "unknown option '--time'"),
            (&["Ana", "Rui"], "unexpected argument 'Rui'"),
        ] {
            let o = with(args);
            let expected = format!("error: {message}\n\nFor more information, try '--help'.\n");
            assert_eq!((code(&o), stdout(&o).as_str(), stderr(&o).as_str()), (2, "", expected.as_str()), "{cmd} {args:?}");
        }
    }
}

/// What was printed and could not be written is an error of the program, not a silence. A limit on the size of the
/// files stands for a full disk.
#[cfg(unix)]
#[test]
fn an_output_that_is_not_written_is_an_error() {
    let folder = std::env::temp_dir().join(format!("fogu-lost-output-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let programs = [
        ("plain", "fn main() { print(\"text\") }", 1),
        ("tasks", "fn work(): int { return 1 }\nfn main() { const t = fg work() print(<-t) }", 1),
        ("exit", "import { exit } from \"fogu:process\"\nfn main() { print(\"text\") exit(0) }", 1),
        ("silent", "fn main() { let n = 1 n += 1 }", 0),
    ];
    for (name, source, expected) in programs {
        let file = folder.join(format!("{name}.fg"));
        let exe = folder.join(name);
        std::fs::write(&file, source).unwrap();
        let fogu = env!("CARGO_BIN_EXE_fogu");
        let built = std::process::Command::new(fogu).arg("build").arg(&file).arg("-o").arg(&exe).output().unwrap();
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let (jit, native) = (format!("'{fogu}' '{}'", file.display()), format!("'{}'", exe.display()));
        for command in [jit, native] {
            for cores in ["1", "4"] {
                let run = |script: String| std::process::Command::new("sh").arg("-c").arg(script).env("FOGU_CORES", cores).output().unwrap();
                let full = run(format!("ulimit -f 0; trap '' XFSZ; exec {command} > '{}/out'", folder.display()));
                let errors = String::from_utf8_lossy(&full.stderr);
                assert_eq!(full.status.code(), Some(expected), "{name}, {cores} cores: {errors}");
                assert_eq!(errors.starts_with("error: the output could not be written: "), expected == 1, "{errors}");
                // who closes the output does not want it
                assert_eq!(run(format!("exec {command} >&-")).status.code(), Some(0), "{name}, closed");
            }
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The lines of a log that cannot be written to its file do not stop the program, and who runs it is told once.
#[cfg(unix)]
#[test]
fn a_log_that_is_not_written_is_told_once() {
    let folder = std::env::temp_dir().join(format!("fogu-lost-log-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("log.fg");
    let source = "import * as log from \"fogu:log\"
import { args } from \"fogu:process\"
fn main() {
    log.setOutput(args[0])?
    for i in 0..3 { log.info(`line ${i}`) }
    print(\"end\")
}";
    std::fs::write(&file, source).unwrap();
    let script = format!("ulimit -f 0; trap '' XFSZ; exec '{}' '{}' '{}/lines.log'", env!("CARGO_BIN_EXE_fogu"), file.display(), folder.display());
    let o = std::process::Command::new("sh").arg("-c").arg(script).output().unwrap();
    let errors = String::from_utf8_lossy(&o.stderr);
    assert_eq!((o.status.code(), String::from_utf8_lossy(&o.stdout).as_ref()), (Some(0), "end\n"), "{errors}");
    assert_eq!(errors.matches("fogu:log: lines are being lost").count(), 1, "{errors}");
    std::fs::remove_dir_all(&folder).unwrap();
}
