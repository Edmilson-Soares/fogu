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

/// `build` writes its output and nothing else: not a source, not a file beside, and not that of another build.
#[test]
fn a_build_only_writes_its_output() {
    let dir = Scratch::new("build_output");
    let build = |file: &std::path::Path, out: Option<&str>| {
        let mut c = Command::new(FOGU);
        c.arg("build").arg(file);
        if let Some(out) = out {
            c.arg("-o").arg(dir.path(out));
        }
        c
    };
    let text = "fn main() { print(\"one\") }\n";
    let file = dir.write("a.fg", text);
    let script = dir.write("script", text);
    // on Windows the output is `script.exe`, which is another file
    let sources = [(&file, Some("a.fg")), (&file, Some("other.fg")), (&script, Some("script"))];
    for &(source, out) in &sources[..if cfg!(windows) { 2 } else { 3 }] {
        let o = build(source, out).output().unwrap();
        assert_eq!(code(&o), 1, "{out:?}: {}", stderr(&o));
        assert!(stderr(&o).contains("would replace a source file"), "{}", stderr(&o));
        assert_eq!(std::fs::read_to_string(source).unwrap(), text);
    }
    // without `-o`, the output of a source with no extension has its name
    #[cfg(unix)]
    {
        let o = build(&script, None).output().unwrap();
        assert_eq!((code(&o), std::fs::read_to_string(&script).unwrap().as_str()), (1, text), "{}", stderr(&o));
        std::fs::hard_link(&file, dir.path("link")).unwrap();
        assert_eq!(code(&build(&file, Some("link")).output().unwrap()), 1);
    }
    let beside = dir.write("b.o", "mine");
    let o = build(&file, Some("b")).output().unwrap();
    assert_eq!((code(&o), std::fs::read_to_string(beside).unwrap().as_str()), (0, "mine"), "{}", stderr(&o));

    // two at once, with names that only differ in what looks like an extension
    let other = dir.write("two.fg", "fn main() { print(\"two\") }\n");
    let (x, y) = if cfg!(windows) { ("app-1.2.exe", "app-1.3.exe") } else { ("app-1.2", "app-1.3") };
    for _ in 0..3 {
        let both = [build(&file, Some(x)).spawn().unwrap(), build(&other, Some(y)).spawn().unwrap()];
        assert!(both.into_iter().all(|mut b| b.wait().unwrap().success()));
        let said = [x, y].map(|out| stdout(&Command::new(dir.path(out)).output().unwrap()));
        assert_eq!(said, ["one\n", "two\n"]);
    }
}

/// A file that `fmt` cannot write stays whole, and a text of two lines is the same with the line ends of Windows.
#[test]
fn fmt_keeps_the_file_and_its_texts() {
    let dir = Scratch::new("fmt_keeps");
    let run = |args: &[&str], file: &std::path::Path| Command::new(FOGU).args(args).arg(file).output().unwrap();
    let file = dir.write("w.fg", "fn main() {\r\n  const s = `a\r\nb`\r\n  print(s.len(), \"c\r\nd\".len())\r\n}\r\n");
    assert_eq!(stdout(&run(&["run"], &file)), "3 3\n");
    let o = run(&["fmt"], &file);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(stdout(&run(&["run"], &file)), "3 3\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ugly = "fn main() {\n  print( 1 )\n}\n";
        let full = dir.write("full.fg", ugly);
        let script = format!("ulimit -f 0; trap '' XFSZ; exec '{FOGU}' fmt '{}'", full.display());
        let o = Command::new("sh").arg("-c").arg(script).output().unwrap();
        assert_ne!(code(&o), 0);
        assert_eq!(std::fs::read_to_string(&full).unwrap(), ugly);
        assert!(!std::fs::read_dir(full.parent().unwrap()).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().contains("fogu-tmp")));
        // the permissions stay
        std::fs::set_permissions(&full, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(code(&run(&["fmt"], &full)), 0);
        assert_eq!(std::fs::read_to_string(&full).unwrap(), "fn main() {\n    print(1)\n}\n");
        assert_eq!(std::fs::metadata(&full).unwrap().permissions().mode() & 0o777, 0o640);
    }
}

/// The error of a task that ended is told once, whatever ends the program.
#[test]
fn the_error_of_a_task_is_told_at_every_end() {
    let dir = Scratch::new("task_errors");
    let file = dir.write("t.fg", "import * as process from \"fogu:process\"
fn save(): error { return error(\"not saved\") }
fn main() {
    const how = process.args[0]
    const t = fg save()
    select { case <-timeout(300ms): }       // a machine with much to do may take a while to start it
    if how == \"receive\" { const e = <-t if e != nil { print(\"received\") } }
    if how == \"exit\" { process.exit(0) }
    if how == \"256\" { process.exit(256) }
    if how == \"crash\" { print([1, 2][process.args.len() + 4]) }
    if how == \"deadlock\" { const c = chan<int>() <-c }
}
");
    let exe = fogu::driver::executable_name(dir.path("t"));
    assert_eq!(code(&Command::new(FOGU).arg("build").arg(&file).arg("-o").arg(&exe).output().unwrap()), 0);
    for cores in ["1", "4"] {
        for (how, status, times) in [("end", 0, 1), ("receive", 0, 0), ("exit", 0, 1), ("256", 255, 1), ("crash", 1, 1), ("deadlock", 1, 1)] {
            let o = Command::new(&exe).arg(how).env("FOGU_CORES", cores).output().unwrap();
            assert_eq!((code(&o), stderr(&o).matches("not saved").count()), (status, times), "{how}, {cores} cores: {}", stderr(&o));
        }
    }
}

/// An input with a zero byte is not text: the program ends and says so, and `readBytes` takes it.
#[test]
fn an_input_that_is_not_text_is_an_error() {
    use std::io::Write;
    let dir = Scratch::new("zero_input");
    for (read, status, expected) in [("stdin.readBytes().len()", 0, "8\n"), ("stdin.readAll().len()", 1, ""), ("stdin.readLine()", 1, "")] {
        let file = dir.write("z.fg", &format!("import {{ stdin }} from \"fogu:process\"\nfn main() {{ print({read}) }}\n"));
        let mut p = Command::new(FOGU).arg(&file).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        p.stdin.take().unwrap().write_all(b"one\0two\0").unwrap();
        let o = p.wait_with_output().unwrap();
        assert_eq!((code(&o), stdout(&o).as_str()), (status, expected), "{read}: {}", stderr(&o));
        assert_eq!(stderr(&o).contains("has a zero byte"), status == 1, "{}", stderr(&o));
    }
}

/// Who sends to a channel that no other task has is told, once for each `fg`; who can still be received is not.
#[test]
fn a_task_that_waits_for_ever_to_send_is_told() {
    let dir = Scratch::new("stuck_send");
    let file = dir.write("s.fg", "import * as process from \"fogu:process\"
let kept = chan<int>()
fn numbers(out: chan<int>) { for i in 0..3 { out <- i } }
fn two(out: chan<int>, other: chan<int>) { out <- 1 other <- 2 }
fn either(out: chan<int>) { select { case out <- 1: case <-timeout(5ms): } }
fn first(): int {
    const c = chan<int>()
    fg numbers(c)
    return <-c ?? -1
}
fn never() {
    const c = chan<int>()
    fg numbers(c)
}
fn several() {
    const c = chan<int>()
    fg numbers(c)
    fg numbers(c)
    select { case <-timeout(5ms): }
}
fn global() { fg numbers(kept) }
fn in_a_list(all: &mut []chan<int>) {
    const c = chan<int>()
    fg numbers(c)
    all.push(c)
}
fn chosen() {
    const c = chan<int>()
    fg either(c)
}
fn another(c: chan<int>, d: chan<int>) { kept = c c = d kept <- 1 }
fn pair() {
    const c = chan<int>()
    const d = chan<int>()
    fg two(c, d)
    print(<-c, <-d)
}
fn main() {
    const how = process.args[0]
    let all: []chan<int> = []
    const mine = chan<int>()
    if how == \"first\" { for _ in 0..20 { first() } }
    if how == \"never\" { never() }
    if how == \"several\" { several() }
    if how == \"global\" { global() }
    if how == \"list\" { in_a_list(&mut all) }
    if how == \"chosen\" { chosen() }
    if how == \"pair\" { pair() }
    if how == \"another\" { fg another(chan<int>(), chan<int>()) }
    if how == \"main\" { fg numbers(mine) }
    select { case <-timeout(30ms): }
}
");
    let exe = fogu::driver::executable_name(dir.path("s"));
    let o = Command::new(FOGU).arg("build").arg(&file).arg("-o").arg(&exe).output().unwrap();
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    for cores in ["1", "4"] {
        for (how, lines) in [("first", &[8][..]), ("never", &[13]), ("several", &[17, 18]), ("global", &[]), ("list", &[]), ("chosen", &[]), ("pair", &[]), ("another", &[]), ("main", &[])] {
            let o = Command::new(&exe).arg(how).env("FOGU_CORES", cores).output().unwrap();
            let errors = stderr(&o);
            let mut told: Vec<usize> = errors.lines().map(|l| l.split("s.fg:").nth(1).unwrap().split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()).collect();
            told.sort();
            assert_eq!((code(&o), told.as_slice()), (0, lines), "{how}, {cores} cores: {errors}");
        }
    }
}
