//! `fogu test`: runs the functions `test_*` of the files `*.test.fg`.
//!
//! Each test is a program of its own, in another process: its body takes the place of `main`. A failure,
//! a runtime error or a test that does not end says nothing about the others.

use super::{packages, project};
use crate::frontend::{self, modules::{Start, TEST_FILE as SUFFIX, TEST_PREFIX}};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: fogu test [file or folder]... [-t text] [--timeout 30s]";

struct Options {
    paths: Vec<PathBuf>,
    /// Only the tests with this in the name.
    filter: String,
    timeout: Duration,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options { paths: Vec::new(), filter: String::new(), timeout: Duration::from_secs(30) };
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "-t" => options.filter = args.next().ok_or(USAGE)?.clone(),
            "--timeout" => options.timeout = args.next().and_then(|t| duration(t)).ok_or(USAGE)?,
            a if a.starts_with('-') => return Err(format!("unknown option '{a}'\n{USAGE}")),
            path => options.paths.push(PathBuf::from(path)),
        }
    }
    Ok(options)
}

/// `500ms`, `30s`, `2m`.
fn duration(text: &str) -> Option<Duration> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let n: u64 = text[..digits].parse().ok().filter(|n| *n > 0)?;
    match &text[digits..] {
        "ms" => Some(Duration::from_millis(n)),
        "s" => Some(Duration::from_secs(n)),
        "m" => Some(Duration::from_secs(n.checked_mul(60)?)),
        _ => None,
    }
}

/// The files of a folder whose names end in `suffix`, in order. Another project inside it has its own tests.
pub fn collect(dir: &Path, suffix: &str, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let show = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut entries = std::fs::read_dir(dir).map_err(show)?.collect::<Result<Vec<_>, _>>().map_err(show)?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        // a link to a folder is not followed: it may go back
        let Ok(kind) = e.file_type() else { continue };
        let path = e.path();
        if kind.is_dir() {
            let skip = name.starts_with('.') || ["build", "dist", packages::MODULES, "node_modules"].contains(&&*name) || path.join(project::MANIFEST).exists();
            if !skip {
                collect(&path, suffix, out)?;
            }
        } else if name.ends_with(suffix) && !name.starts_with('.') {
            out.push(path);
        }
    }
    Ok(())
}

struct Test {
    file: String,
    name: String,
}

enum Outcome {
    Passed,
    /// With what the test wrote.
    Failed(String),
}

/// The names of the tests in a file, or the error that stops it from compiling.
fn tests_of(file: &str) -> Result<Vec<String>, String> {
    let src = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}\n"))?;
    frontend::compile_file(&src, file, Start::Tests)?;
    Ok(frontend::function_names(&src).into_iter().filter(|n| n.starts_with(TEST_PREFIX)).collect())
}

fn run_one(fogu: &Path, test: &Test, timeout: Duration) -> (Outcome, Duration) {
    let start = Instant::now();
    let failed = |text: String| (Outcome::Failed(text), start.elapsed());
    let mut command = Command::new(fogu);
    command.args(["jit", "--test", &test.name]).arg(&test.file);
    let child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return failed(format!("could not start the test: {e}\n")),
    };
    // both pipes are read all the time: a full one would stop the test
    let reader = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let out = reader(Box::new(child.stdout.take().expect("piped")));
    let err = reader(Box::new(child.stderr.take().expect("piped")));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(2)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let mut text = out.join().unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text += &err.join().unwrap_or_default();
    match status {
        Some(status) if status.success() => (Outcome::Passed, start.elapsed()),
        Some(status) => {
            if let Some(why) = super::crash(&status) {
                text += &format!("the test was ended by the system: {why}\n");
            }
            failed(text)
        }
        None => failed(format!("{text}the test did not end in {timeout:?}\n")),
    }
}

/// `fogu test`: whether everything passed.
pub fn run(args: &[String]) -> Result<bool, String> {
    let mut options = parse(args)?;
    if options.paths.is_empty() {
        let here = std::env::current_dir().map_err(|e| e.to_string())?;
        let root = project::find(&here)?.map_or(here.clone(), |p| p.root);
        options.paths.push(root);
    }
    let mut files = Vec::new();
    for path in &options.paths {
        if path.is_dir() {
            collect(path, SUFFIX, &mut files)?;
        } else if path.is_file() && path.to_string_lossy().ends_with(SUFFIX) {
            files.push(path.clone());
        } else if path.is_file() {
            return Err(format!("{}: the name of a test file ends in {SUFFIX}", path.display()));
        } else {
            return Err(format!("{}: there is no such file or folder", path.display()));
        }
    }
    let here = std::env::current_dir().unwrap_or_default();
    let mut tests = Vec::new();
    let mut broken = 0;
    let found = files.len();
    for file in files {
        // shorter paths in the messages
        let file = file.strip_prefix(&here).unwrap_or(&file).display().to_string();
        match tests_of(&file) {
            Ok(names) => tests.extend(names.into_iter().filter(|n| n.contains(&options.filter)).map(|name| Test { file: file.clone(), name })),
            Err(e) => {
                println!("{file}\n  FAIL  does not compile");
                print_indented(&e);
                broken += 1;
            }
        }
    }
    if tests.is_empty() && broken == 0 {
        return Err(match (found, options.filter.as_str()) {
            (0, _) => format!("no test files: their names end in {SUFFIX}"),
            (_, "") => "no tests: they are functions called test_...".to_string(),
            (_, filter) => format!("no test has '{filter}' in its name"),
        });
    }
    // once for all: the tests run at the same time
    for folder in tests.iter().map(|t| Path::new(&t.file)).collect::<std::collections::BTreeSet<_>>() {
        super::native::prepare(folder)?;
    }
    let start = Instant::now();
    let failed = run_all(&tests, options.timeout)?;
    let broken = if broken > 0 { format!(", {broken} file(s) that do not compile") } else { String::new() };
    println!("\n{} passed, {failed} failed{broken} [{} ms]", tests.len() - failed, start.elapsed().as_millis());
    Ok(failed == 0 && broken.is_empty())
}

/// Runs the tests at the same time and shows them in order; returns how many failed.
fn run_all(tests: &[Test], timeout: Duration) -> Result<usize, String> {
    let fogu = std::env::current_exe().map_err(|e| e.to_string())?;
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(tests.len());
    let next = AtomicUsize::new(0);
    let (send, receive) = mpsc::channel();
    let mut failed = 0;
    std::thread::scope(|s| {
        for _ in 0..workers {
            let (send, next, fogu) = (send.clone(), &next, &fogu);
            s.spawn(move || {
                while let Some((i, test)) = { let i = next.fetch_add(1, Ordering::Relaxed); tests.get(i).map(|t| (i, t)) } {
                    let _ = send.send((i, run_one(fogu, test, timeout)));
                }
            });
        }
        drop(send);
        let mut done: Vec<Option<(Outcome, Duration)>> = tests.iter().map(|_| None).collect();
        let mut shown = 0;
        for (i, result) in receive {
            done[i] = Some(result);
            while let Some((outcome, time)) = done.get_mut(shown).and_then(Option::take) {
                let test = &tests[shown];
                if shown == 0 || tests[shown - 1].file != test.file {
                    println!("{}", test.file);
                }
                match outcome {
                    Outcome::Passed => println!("  ok    {} ({} ms)", test.name, time.as_millis()),
                    Outcome::Failed(text) => {
                        println!("  FAIL  {} ({} ms)", test.name, time.as_millis());
                        print_indented(&text);
                        failed += 1;
                    }
                }
                shown += 1;
            }
        }
    });
    Ok(failed)
}

fn print_indented(text: &str) {
    for line in text.trim_end().lines() {
        println!("        {line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration("500ms"), Some(Duration::from_millis(500)));
        assert_eq!(duration("30s"), Some(Duration::from_secs(30)));
        assert_eq!(duration("2m"), Some(Duration::from_secs(120)));
        for bad in ["", "30", "s", "0s", "-1s", "1h", "99999999999999999999s", "18446744073709551615m"] {
            assert_eq!(duration(bad), None, "{bad}");
        }
    }
}
