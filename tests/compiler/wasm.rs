//! `--target wasm32-wasi`: what it refuses, where, and that the rest is the same program. `scripts/wasm.sh` runs those
//! of the other tests.

use super::*;
use fogu::frontend::modules::Start;

fn refused(src: &str) -> String {
    match fogu::frontend::compile_for(src, "t.fg", Start::Main, true) {
        Ok(_) => panic!("accepted:\n{src}"),
        Err(e) => e,
    }
}

fn accepted(src: &str) {
    if let Err(e) = fogu::frontend::compile_for(src, "t.fg", Start::Main, true) {
        panic!("refused: {e}\n{src}");
    }
}

#[test]
fn tasks_are_refused_where_they_start() {
    let e = refused("fn work() { }\nfn main() {\n    fg work()\n}\n");
    assert!(e.contains("error: WebAssembly has no tasks ('fg')") && e.contains("t.fg:3:"), "{e}");
    let e = refused("fn work(): int { return 1 }\nfn main() {\n    const t = fg work()\n    print(<-t)\n}\n");
    assert!(e.contains("no tasks") && e.contains("t.fg:3:"), "{e}");
    // in a function that only another one, or a value, gets to
    let e = refused("fn work() { }\nfn a() { fg work() }\nfn b() { a() }\nfn main() { const f = b f() }\n");
    assert!(e.contains("t.fg:2:"), "{e}");
}

#[test]
fn what_the_system_does_not_have_is_refused_at_the_call_of_the_program() {
    for (src, says) in [
        ("import * as http from \"fogu:http\"\nfn main() {\n    const r, e = http.get(\"http://x\")\n    print(e != nil)\n}\n", "needs the network"),
        ("import * as tcp from \"fogu:net/tcp\"\nfn main() {\n    const c, e = tcp.connect(\"x:80\")\n    print(e != nil)\n}\n", "needs the network"),
        ("import * as process from \"fogu:process\"\nfn main() {\n    const p, e = process.spawn(\"ls\", [])\n    print(e != nil)\n}\n", "needs other programs"),
        ("import * as process from \"fogu:process\"\nfn main() {\n\n    print(process.execPath())\n}\n", "needs the file of the program"),
        ("import * as shell from \"fogu:shell\"\nfn main() {\n    const o, e = shell.run(\"ls\")\n    print(e != nil)\n}\n", "needs other programs"),
    ] {
        let e = refused(src);
        assert!(e.contains(says) && e.contains("of fogu:") && e.contains("which WebAssembly does not have") && e.contains("docs/WASM.md"), "{e}");
        assert!(e.contains("--> t.fg:3:") || e.contains("--> t.fg:4:"), "{e}");
    }
}

#[test]
fn what_nobody_gets_to_is_not_refused() {
    accepted("fn work() { }\nfn never() { fg work() }\nfn main() { print(1) }\n");
    accepted("import * as http from \"fogu:http\"\nimport * as process from \"fogu:process\"\nfn main() { print(process.os) }\n");
    // channels work without tasks
    accepted("fn main() {\n    const c = chan<int>(1)\n    c <- 1\n    print(<-c)\n}\n");
}

/// The file has the format of WebAssembly, and `node` runs it when it is here.
#[test]
fn a_program_runs() {
    if !Command::new("zig").arg("version").output().is_ok_and(|o| o.status.success()) {
        return;
    }
    let dir = Scratch::new("wasm");
    let f = dir.write("a.fg", "fn main() {\n    let all: list<int> = []\n    for i in 0..5 { all.push(i * i) }\n    print(all, 9223372036854775807 - all[4])\n    print(all[7])\n}\n");
    let out = dir.path("a.wasm");
    for level in ["-O0", "-O2"] {
        let o = Command::new(FOGU).args(["build", level, "--target", "wasm32-wasi", "-o"]).arg(&out).arg(&f).output().unwrap();
        if stderr(&o).contains("built without the library") {
            return;
        }
        assert!(o.status.success(), "{}", stderr(&o));
        assert!(std::fs::read(&out).unwrap().starts_with(b"\0asm"));
        let Ok(o) = Command::new("node").arg(root().join("scripts/wasm-run.mjs")).arg(&out).output() else { continue };
        assert_eq!(stdout(&o), "[0, 1, 4, 9, 16] 9223372036854775791\n", "{}", stderr(&o));
        assert_eq!(o.status.code(), Some(1));
        assert!(stderr(&o).contains("a.fg:5"), "{}", stderr(&o));
    }
}
