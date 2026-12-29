//! `fogu test` and `fogu:test`.

use super::integration::code;
use super::*;

fn at(dir: &Path, args: &[&str]) -> Output {
    Command::new(fogu::driver::canonicalize(Path::new(FOGU)).unwrap()).args(args).current_dir(dir).output().unwrap()
}

/// The output without the times, which change.
fn clean(o: &Output) -> String {
    let text = stdout(o);
    let line = |l: &str| l.rsplit_once([' ', '(']).filter(|_| l.ends_with(" ms)") || l.ends_with(" ms]")).map_or(l.to_string(), |_| l[..l.rfind(['(', '[']).unwrap()].trim_end().to_string());
    let line = |l: &str| if l.ends_with(".test.fg") { line(l).replace('\\', "/") } else { line(l) };
    text.lines().map(line).collect::<Vec<_>>().join("\n")
}

const FAILURES: &str = r#"import * as test from "fogu:test"
import { near } from "fogu:test"

fn open(): (int, error) { return nil, error("no file") }
fn missing(): int? { return nil }

fn test_equal() {
    print("written before")
    test.equal(1 + 1, 3)
    print("never")
}
fn test_text() { test.equal("a", "b") }
fn test_not_equal() { test.notEqual(2, 2) }
fn test_true() { test.isTrue(1 > 2) }
fn test_false() { test.isFalse(true) }
fn test_near() { near(1.0, 1.5, 0.1) }
fn test_nan() { near(0.0 / 0.0, 1.0, 5.0) }
fn test_lengths() { test.equalLists([1], [1, 2]) }
fn test_lists() { test.equalLists(["a", "b"], ["a", "c"]) }
fn test_not_nil() { test.notNil(missing()) }
fn test_nil() {
    const _, err = open()
    test.isNil(err)
}
fn test_fail() { test.fail("on purpose") }
fn test_question() { print(open()?) }
fn test_runtime() {
    const list = [1]
    print(list[5])
}
"#;

#[test]
fn every_failure_says_why_and_where() {
    let dir = Scratch::new("fogu_test_failures");
    dir.write("a.test.fg", FAILURES);
    let o = at(&dir.path(""), &["test"]);
    assert_eq!(code(&o), 1);
    let expected = "a.test.fg
  FAIL  test_equal
        written before
        error: a.test.fg:9: expected 3, got 2
  FAIL  test_text
        error: a.test.fg:12: expected b, got a
  FAIL  test_not_equal
        error: a.test.fg:13: expected something other than 2
  FAIL  test_true
        error: a.test.fg:14: expected true, got false
  FAIL  test_false
        error: a.test.fg:15: expected false, got true
  FAIL  test_near
        error: a.test.fg:16: expected 1.5 within 0.1, got 1.0
  FAIL  test_nan
        error: a.test.fg:17: expected 1.0 within 5.0, got NaN
  FAIL  test_lengths
        error: a.test.fg:18: expected 2 elements, got 1
  FAIL  test_lists
        error: a.test.fg:19: at index 1: expected c, got b
  FAIL  test_not_nil
        error: a.test.fg:20: expected a value, got nil
  FAIL  test_nil
        error: a.test.fg:23: expected nil, got a value
  FAIL  test_fail
        error: a.test.fg:25: on purpose
  FAIL  test_question
        error: no file
          at a.test.fg:4
  FAIL  test_runtime
        error: index 5 out of bounds (length 1)
          at a.test.fg:29

0 passed, 14 failed";
    assert_eq!(clean(&o), expected);
}

#[test]
fn what_passes_and_what_is_found() {
    let dir = Scratch::new("fogu_test_passes");
    let root = dir.path("");
    assert_eq!(code(&at(&root, &["new", "--lib", "thing"])), 0);
    let root = root.join("thing");
    let o = at(&root, &["test"]);
    assert_eq!((code(&o), clean(&o).as_str()), (0, "lib.test.fg\n  ok    test_greet\n\n1 passed, 0 failed"), "{}", stderr(&o));

    let passes = r#"import { equal, near, equalLists, isNil, notNil, isTrue, isFalse, notEqual } from "fogu:test"
let count = 0
fn test_values() {
    equal(1, 1) equal("a", String("a")) equal(true, true) equal(2.5, 2.5) equal('x', "x")
    notEqual(1, 2) isTrue(true) isFalse(false) near(0.1 + 0.2, 0.3, 1e-9) near(1.0 / 0.0, 1.0 / 0.0, 0.0)
    equalLists([1, 2], [1, 2])
    notNil(error("x"))
    return
}
// each test is a program of its own: the variables start again
fn test_first() { count += 1 equal(count, 1) }
fn test_second() { count += 1 equal(count, 1) }
"#;
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/values.test.fg"), passes).unwrap();
    // these have no tests of this project
    for other in ["build", ".hidden", "node_modules", "example"] {
        std::fs::create_dir(root.join(other)).unwrap();
        std::fs::write(root.join(other).join("x.test.fg"), "fn test_x() { print(1 / 0) }\n").unwrap();
    }
    std::fs::write(root.join("example/fogu.json"), "{\"name\": \"example\"}").unwrap();
    let o = at(&root.join("src"), &["test"]);
    assert_eq!(code(&o), 0, "{}", stdout(&o));
    assert!(clean(&o).ends_with("4 passed, 0 failed"), "{}", stdout(&o));
    let o = at(&root, &["test", "src", "-t", "first"]);
    assert_eq!(clean(&o), "src/values.test.fg\n  ok    test_first\n\n1 passed, 0 failed");
    assert_eq!(code(&at(&root, &["check", "src/values.test.fg"])), 0);
}

#[test]
fn a_test_that_does_not_end_is_stopped() {
    let dir = Scratch::new("fogu_test_timeout");
    dir.write("a.test.fg", "fn test_forever() { while true { } }\nfn test_other() { }\n");
    let o = at(&dir.path(""), &["test", "--timeout", "1s"]);
    assert_eq!(code(&o), 1);
    assert!(stdout(&o).contains("the test did not end in 1s") && stdout(&o).contains("ok    test_other"), "{}", stdout(&o));
}

#[test]
fn mistakes_are_reported() {
    let dir = Scratch::new("fogu_test_mistakes");
    let root = dir.path("");
    let fails = |args: &[&str], status: i32, message: &str| {
        let o = at(&root, args);
        let text = stdout(&o) + &stderr(&o);
        assert_eq!(code(&o), status, "{args:?}: {text}");
        assert!(text.contains(message), "{args:?}: {text}");
    };
    fails(&["test"], 2, "no test files");
    fails(&["test", "missing"], 2, "there is no such file or folder");
    fails(&["test", "--fast"], 2, "unknown option '--fast'");
    fails(&["test", "--timeout", "soon"], 2, "usage: fogu test");
    dir.write("a.fg", "fn main() { }\n");
    fails(&["test", "a.fg"], 2, "ends in .test.fg");
    for (text, message) in [
        ("fn helper() { }\n", "write test(\"name\", fn), or functions called test_"),
        ("fn test_a(x: int) { }\n", "'test_a' takes no parameters"),
        ("fn test_a(): int { return 1 }\n", "'test_a' returns no value"),
        ("fn test_a() { }\nfn test_a() { }\n", "'test_a' is already declared"),
        ("fn test_a() { }\nfn main() { }\n", "a library has no 'main' function"),
        ("import { equal } from \"fogu:test\"\nfn test_a() { equal(1) }\n", "'equal' takes 2 argument(s), got 1"),
        ("import { equal } from \"fogu:test\"\nfn test_a() { equal(1, \"a\") }\n", "a.test.fg:2:15"),
    ] {
        dir.write("a.test.fg", text);
        fails(&["test"], if text.contains("helper") { 2 } else { 1 }, message);
    }
}
