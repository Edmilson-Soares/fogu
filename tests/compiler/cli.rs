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
