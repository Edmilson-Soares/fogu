//! `fogu test`: runs the tests of the files `*.test.fg`: those that their top level registers,
//! `test("name", fn)` in `describe(...)` groups, and their functions `test_*`.
//!
//! A function `test_*` is a program of its own, in another process: its body takes the place of `main`.
//! The registered tests of a file run in one process, one after the other, as in Fogu 0.8; `fogu:test`
//! tells where it is with events, lines with a mark. A test that ends the process (a failed expectation,
//! a runtime error, a crash, the time limit) has failed, and the file starts again after it, in a copy of
//! the process that compiled it (on Unix). Either way, a failure says nothing about the other tests.

use super::{packages, project};
use crate::frontend::{self, modules::{Start, TEST_FILE as SUFFIX, TEST_PREFIX}};
use std::io::Read;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: fogu test [file or folder]... [-t text | --filter text] [--timeout 30s]";

struct Options {
    paths: Vec<PathBuf>,
    /// Only the tests with this in the name.
    filter: String,
    timeout: Duration,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options { paths: Vec::new(), filter: String::new(), timeout: Duration::from_secs(30) };
    // as in Fogu 0.8; `--timeout` wins
    if let Ok(t) = std::env::var("FOGU_TEST_TIMEOUT") {
        options.timeout = duration(&t).ok_or(format!("FOGU_TEST_TIMEOUT: '{t}' is not a time such as 30s\n{USAGE}"))?;
    }
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "-t" | "--filter" => options.filter = args.next().ok_or(USAGE)?.clone(),
            "--timeout" => options.timeout = args.next().and_then(|t| duration(t)).ok_or(USAGE)?,
            a if a.starts_with('-') => return Err(format!("unknown option '{a}'\n{USAGE}")),
            path => options.paths.push(PathBuf::from(path)),
        }
    }
    Ok(options)
}

/// `500ms`, `30s` (or `30`, as in 0.8), `2m`.
fn duration(text: &str) -> Option<Duration> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let n: u64 = text[..digits].parse().ok().filter(|n| *n > 0)?;
    match &text[digits..] {
        "ms" => Some(Duration::from_millis(n)),
        "s" | "" => Some(Duration::from_secs(n)),
        "m" => Some(Duration::from_secs(n.checked_mul(60)?)),
        _ => None,
    }
}

/// The test files of a folder, in order. Another project inside it has its own tests.
fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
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
                collect(&path, out)?;
            }
        } else if name.ends_with(SUFFIX) && !name.starts_with('.') {
            out.push(path);
        }
    }
    Ok(())
}

/// What runs in a process, or in several: a function `test_*`, or the tests that a file registers.
struct Test {
    file: String,
    /// The function; "" for the registered tests.
    name: String,
}

enum Outcome {
    Passed,
    /// With what the test wrote.
    Failed(String),
    Skipped,
    Todo,
}

/// The result of a test.
struct Report {
    name: String,
    outcome: Outcome,
    time: Duration,
}

/// The names of the functions `test_*` of a file, and whether its top level registers tests; or the
/// error that stops it from compiling.
fn tests_of(file: &str) -> Result<(Vec<String>, bool), String> {
    let src = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}\n"))?;
    frontend::compile_file(&src, file, Start::Tests)?;
    let functions = frontend::function_names(&src).into_iter().filter(|n| n.starts_with(TEST_PREFIX)).collect();
    Ok((functions, frontend::registers_tests(&src)))
}

fn run_one(fogu: &Path, test: &Test, timeout: Duration) -> (Outcome, Duration) {
    let start = Instant::now();
    let failed = |text: String| (Outcome::Failed(text), start.elapsed());
    let mut command = Command::new(fogu);
    command.args(["jit", "--test", &test.name]).arg(&test.file);
    // only for `begin`: the time limit is for what runs, and not for the compiling
    let mark = event_mark();
    command.env("FOGU_TEST_EVENTS", &mark);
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
    let (began, begin) = mpsc::channel();
    let out = {
        let mut pipe = std::io::BufReader::new(child.stdout.take().expect("piped"));
        let begin_line = format!("\u{1}fogu-test {mark} begin\n");
        std::thread::spawn(move || {
            use std::io::BufRead;
            let (mut bytes, mut line) = (Vec::new(), Vec::new());
            while pipe.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                match line.windows(begin_line.len()).position(|w| w == begin_line.as_bytes()) {
                    Some(at) => {
                        bytes.extend_from_slice(&line[..at]);
                        let _ = began.send(Instant::now());
                    }
                    None => bytes.extend_from_slice(&line),
                }
                line.clear();
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let err = reader(Box::new(child.stderr.take().expect("piped")));
    let mut since = None;
    let status = loop {
        if since.is_none() {
            since = begin.try_recv().ok();
        }
        let limit = if since.is_some() { timeout } else { timeout.max(COMPILING) };
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if since.unwrap_or(start).elapsed() < limit => std::thread::sleep(Duration::from_millis(2)),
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
            collect(path, &mut files)?;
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
            Ok((names, registers)) => {
                tests.extend(names.into_iter().filter(|n| n.contains(&options.filter)).map(|name| Test { file: file.clone(), name }));
                if registers {
                    tests.push(Test { file: file.clone(), name: String::new() });
                }
            }
            Err(e) => {
                println!("{file}\n  FAIL  does not compile");
                print_indented(&e);
                broken += 1;
            }
        }
    }
    let nothing = |found: usize| match (found, options.filter.as_str()) {
        (0, _) => format!("no test files: their names end in {SUFFIX}"),
        (_, "") => "no tests: write test(\"name\", fn), or functions called test_...".to_string(),
        (_, filter) => format!("no test has '{filter}' in its name"),
    };
    if tests.is_empty() && broken == 0 {
        return Err(nothing(found));
    }
    // once for all: the tests run at the same time
    for folder in tests.iter().map(|t| Path::new(&t.file)).collect::<std::collections::BTreeSet<_>>() {
        super::native::prepare(folder)?;
    }
    let start = Instant::now();
    let count = run_all(&tests, &options)?;
    if count.passed + count.failed + count.skipped + count.todo == 0 && broken == 0 {
        // the registered tests are known only when they run
        return Err(nothing(found));
    }
    let mut summary = format!("{} passed, {} failed", count.passed, count.failed);
    if count.skipped > 0 {
        summary += &format!(", {} skipped", count.skipped);
    }
    if count.todo > 0 {
        summary += &format!(", {} to do", count.todo);
    }
    if broken > 0 {
        summary += &format!(", {broken} file(s) that do not compile");
    }
    println!("\n{summary} [{} ms]", start.elapsed().as_millis());
    Ok(count.failed == 0 && broken == 0)
}

#[derive(Default)]
struct Count {
    passed: usize,
    failed: usize,
    skipped: usize,
    todo: usize,
}

/// Runs the tests at the same time and shows them in order.
fn run_all(tests: &[Test], options: &Options) -> Result<Count, String> {
    let fogu = std::env::current_exe().map_err(|e| e.to_string())?;
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(tests.len());
    let next = AtomicUsize::new(0);
    let (send, receive) = mpsc::channel();
    let mut count = Count::default();
    std::thread::scope(|s| {
        for _ in 0..workers {
            let (send, next, fogu) = (send.clone(), &next, &fogu);
            s.spawn(move || {
                while let Some((i, test)) = { let i = next.fetch_add(1, Ordering::Relaxed); tests.get(i).map(|t| (i, t)) } {
                    let reports = if test.name.is_empty() {
                        run_registered(fogu, &test.file, &options.filter, options.timeout)
                    } else {
                        let (outcome, time) = run_one(fogu, test, options.timeout);
                        vec![Report { name: test.name.clone(), outcome, time }]
                    };
                    let _ = send.send((i, reports));
                }
            });
        }
        drop(send);
        let mut done: Vec<Option<Vec<Report>>> = tests.iter().map(|_| None).collect();
        let mut shown = 0;
        let mut file = None;
        for (i, result) in receive {
            done[i] = Some(result);
            while let Some(reports) = done.get_mut(shown).and_then(Option::take) {
                let test = &tests[shown];
                for report in reports {
                    if file != Some(&test.file) {
                        println!("{}", test.file);
                        file = Some(&test.file);
                    }
                    let (name, ms) = (&report.name, report.time.as_millis());
                    match report.outcome {
                        Outcome::Passed => {
                            println!("  ok    {name} ({ms} ms)");
                            count.passed += 1;
                        }
                        Outcome::Failed(text) => {
                            println!("  FAIL  {name} ({ms} ms)");
                            print_indented(&text);
                            count.failed += 1;
                        }
                        Outcome::Skipped => {
                            println!("  skip  {name}");
                            count.skipped += 1;
                        }
                        Outcome::Todo => {
                            println!("  todo  {name}");
                            count.todo += 1;
                        }
                    }
                }
                shown += 1;
            }
        }
    });
    Ok(count)
}

/// What the process of a file is doing.
#[derive(Clone, PartialEq)]
enum Place {
    /// Its top level, or `fogu:test` between two calls.
    Top,
    /// A test: its `beforeEach`, its body (`test`) or its `afterEach`.
    Test(usize, &'static str),
    /// The `beforeAll` of a group, with the tests that it prepares.
    BeforeAll(usize, Vec<usize>),
    /// An `afterAll` of a group.
    AfterAll(usize),
    /// An `afterEach` of a test that already has its result: the cleanup that a process that ended owed.
    Cleanup(usize),
}

/// The cleanup that a process owes when it ends: what the next one does first.
#[derive(Clone, Default, PartialEq)]
struct Owed {
    /// A test whose `afterEach` have not all run, and the first of them that is left.
    test: Option<(usize, usize)>,
    /// The groups that the process entered (their `beforeAll` ran) and did not leave (their `afterAll` did
    /// not all run), outer groups first, with the first `afterAll` that is left.
    groups: Vec<(usize, usize)>,
}

impl Owed {
    /// For the next process: FOGU_TEST_CLEANUP and FOGU_TEST_GROUPS (inner groups first).
    fn settings(&self) -> (String, String) {
        let test = self.test.map_or(String::new(), |(id, next)| format!("{id}:{next}"));
        let groups = self.groups.iter().rev().map(|(g, next)| format!("{g}:{next}")).collect::<Vec<_>>().join(",");
        (test, groups)
    }
}

/// The number in the mark of the lines of `fogu:test` for one file: what the tests write cannot have it by
/// chance, and they cannot read it (`fogu_std::base::test::setting`).
fn event_mark() -> String {
    use std::hash::{BuildHasher, Hasher};
    let number = std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{number:016x}")
}

/// What `fogu test` knows of the registered tests of a file, across the processes that run them.
#[derive(Default)]
struct Registered {
    reports: Vec<Report>,
    names: HashMap<usize, String>,
    groups: HashMap<usize, String>,
    done: Vec<usize>,
    owed: Owed,
    /// The tests that failed after they ended, in a task that they started.
    blamed: Vec<usize>,
}

impl Registered {
    fn name(&self, id: usize) -> String {
        self.names.get(&id).cloned().unwrap_or_default()
    }

    /// "group > afterAll", or "afterAll" for the file.
    fn after_all(&self, g: usize) -> String {
        match self.groups.get(&g) {
            Some(name) if g != 0 => format!("{name} > afterAll"),
            _ => "afterAll".to_string(),
        }
    }

    fn report(&mut self, id: usize, outcome: Outcome, time: Duration) {
        self.reports.push(Report { name: self.name(id), outcome, time });
        if !self.done.contains(&id) {
            self.done.push(id);
        }
    }

    /// What a hook that failed after a test adds to its report.
    fn note(&mut self, id: usize, note: &str) {
        let name = self.name(id);
        if let Some(Report { outcome: Outcome::Failed(text), .. }) = self.reports.iter_mut().rev().find(|r| r.name == name) {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            *text += note;
        }
    }

    /// A test that had passed failed after all: `failure` is in a task that it started.
    fn fail_after(&mut self, id: usize, failure: &str) {
        let name = self.name(id);
        if let Some(report) = self.reports.iter_mut().rev().find(|r| r.name == name) {
            if let Outcome::Passed = report.outcome {
                report.outcome = Outcome::Failed(String::new());
            }
        }
        self.note(id, failure);
        self.blamed.push(id);
    }
}

/// The tests that a file registers: they run in one process, and after a test or a hook that ends it, in
/// another one that first does the cleanup that it owed, and then goes on.
fn run_registered(fogu: &Path, file: &str, filter: &str, timeout: Duration) -> Vec<Report> {
    #[cfg(unix)]
    let mut runs = Runs { fogu, file, filter, timeout, mark: event_mark(), server: None };
    #[cfg(not(unix))]
    let mut runs = Runs { fogu, file, filter, timeout, mark: event_mark() };
    let event_start = format!("\u{1}fogu-test {} ", runs.mark);
    let mut file_state = Registered::default();
    let state = &mut file_state;
    loop {
        let before = (state.done.len(), state.owed.clone(), state.reports.len(), state.blamed.len());
        let mut place = Place::Top;
        let mut output = String::new();
        let mut started = Instant::now();
        let mut finished = false;
        let mut events = 0;
        // the test whose task is failing
        let mut blame = None;
        // the code of `exit(code)`
        let mut exited = None;
        let list = state.done.iter().map(usize::to_string).collect::<Vec<_>>().join(",");
        let (cleanup, groups) = state.owed.settings();
        let ended = runs.run(&list, &cleanup, &groups, &mut |line, now| {
            let Some(at) = line.find(&event_start) else {
                output += line;
                return false;
            };
            output += &line[..at];
            events += 1;
            let event = line[at + event_start.len()..].trim_end_matches(['\n', '\r']);
            let (kind, rest) = event.split_once(' ').unwrap_or((event, ""));
            let (id, rest) = rest.split_once(' ').unwrap_or((rest, ""));
            let number = id.parse::<usize>().unwrap_or(usize::MAX);
            let message = |rest: &str| format!("error: {}\n", unescape(rest));
            match kind {
                "test" => {
                    state.names.insert(number, unescape(rest));
                }
                "group" => {
                    state.groups.insert(number, unescape(rest));
                }
                "start" => {
                    place = Place::Test(number, "beforeEach");
                    state.owed.test = Some((number, 0));
                    output.clear();
                    started = now;
                }
                "call" => {
                    let (what, more) = (id, rest);
                    let mut numbers = more.split(' ').filter_map(|n| n.parse::<usize>().ok());
                    let n = numbers.next().unwrap_or(usize::MAX);
                    match what {
                        "beforeEach" => place = Place::Test(n, "beforeEach"),
                        "test" => place = Place::Test(n, "test"),
                        "afterEach" => {
                            let i = numbers.next().unwrap_or(0);
                            state.owed.test = Some((n, i + 1));
                            if state.done.contains(&n) {
                                // the cleanup of a test of the process before
                                place = Place::Cleanup(n);
                                output.clear();
                                        } else {
                                place = Place::Test(n, "afterEach");
                            }
                        }
                        "beforeAll" => {
                            if !matches!(place, Place::BeforeAll(g, _) if g == n) {
                                place = Place::BeforeAll(n, Vec::new());
                            }
                        }
                        "afterAll" => {
                            let k = numbers.next().unwrap_or(0);
                            if let Some(owed) = state.owed.groups.iter_mut().find(|(g, _)| *g == n) {
                                owed.1 = k + 1;
                            }
                            place = Place::AfterAll(n);
                            output.clear();
                            started = now;
                                }
                        _ => {}
                    }
                }
                "pass" | "fail" => {
                    let outcome = if kind == "pass" { Outcome::Passed } else { Outcome::Failed(std::mem::take(&mut output) + &message(rest)) };
                    // without `start`: its beforeAll failed
                    let time = if matches!(place, Place::Test(..)) { now - started } else { Duration::ZERO };
                    state.report(number, outcome, time);
                    if state.owed.test.is_some_and(|(t, _)| t == number) {
                        state.owed.test = None;
                    }
                    if matches!(place, Place::Test(..)) {
                        place = Place::Top;
                    }
                }
                "skip" | "todo" => {
                    let outcome = if kind == "skip" { Outcome::Skipped } else { Outcome::Todo };
                    state.report(number, outcome, Duration::ZERO);
                }
                "enter" => {
                    state.owed.groups.push((number, 0));
                    place = Place::BeforeAll(number, rest.split(',').filter_map(|n| n.parse().ok()).collect());
                    output.clear();
                }
                "leave" => {
                    state.owed.groups.retain(|(g, _)| *g != number);
                    place = Place::Top;
                }
                "hookfail" => {
                    let text = std::mem::take(&mut output) + &message(rest);
                    let name = state.after_all(number);
                    state.reports.push(Report { name, outcome: Outcome::Failed(text), time: now - started });
                }
                "note" => {
                    let note = message(rest);
                    if matches!(place, Place::Cleanup(_)) {
                        output.clear();
                    }
                    state.note(number, &note);
                }
                "end" => {
                    finished = true;
                    place = Place::Top;
                }
                "exit" => {
                    exited = Some(number);
                    return true;
                }
                "task" => {
                    // what comes after is the error of the task
                    blame = Some(number);
                    output.clear();
                    return true;
                }
                _ => {}
            }
            if place == Place::Top {
                output.clear();
            }
            true
        });
        let (status, why) = match ended {
            Ended::Status(status) if finished && status.success() => return file_state.reports,
            Ended::Status(status) => (Some(status), String::new()),
            Ended::TimedOut => (None, format!("did not end in {timeout:?}")),
            Ended::NotStarted(e) => (None, format!("could not start the tests: {e}")),
        };
        let mut text = output;
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        if let Some(why) = status.as_ref().and_then(super::crash) {
            text += &format!("the test was ended by the system: {why}\n");
        }
        let said = |what: &str| match exited {
            Some(code) if why.is_empty() => format!("the {what} ended the program with exit code {code}\n"),
            _ if why.is_empty() => String::new(),
            _ => format!("the {what} {why}\n"),
        };
        // a task of a test that has ended: that test fails, and what the task interrupted runs again (a
        // test that it interrupted has its afterEach first, `owed`)
        let ended_before = blame.filter(|&o| state.done.contains(&o) && !state.blamed.contains(&o) && !matches!(place, Place::Test(id, _) if id == o));
        if let Some(owner) = ended_before {
            state.fail_after(owner, &format!("{text}in a task (fg) that the test started, which failed after the test had ended\n"));
            continue;
        }
        match place {
            Place::Test(id, phase) => {
                let text = match phase {
                    "test" => text + &said("test"),
                    _ => prefixed(&(text + &said("hook")), &format!("{phase} failed: ")),
                };
                let time = started.elapsed();
                state.report(id, Outcome::Failed(text), time);
            }
            Place::BeforeAll(_, ids) => {
                let text = prefixed(&(text + &said("hook")), "beforeAll failed: ");
                for id in ids.into_iter().filter(|id| !state.done.contains(id)).collect::<Vec<_>>() {
                    state.report(id, Outcome::Failed(text.clone()), Duration::ZERO);
                }
            }
            Place::AfterAll(g) => {
                let name = state.after_all(g);
                state.reports.push(Report { name, outcome: Outcome::Failed(text + &said("hook")), time: started.elapsed() });
            }
            Place::Cleanup(id) => {
                let note = prefixed(&(text + &said("hook")), "afterEach failed: ");
                state.note(id, &note);
            }
            Place::Top => {
                // before the tests or after them: the file itself
                let text = if finished { text + "the program did not end well after its tests\n" } else { text + &said("file") };
                state.reports.push(Report { name: "(the top level of the file)".into(), outcome: Outcome::Failed(text), time: started.elapsed() });
                return file_state.reports;
            }
        }
        if events == 0 || (state.done.len(), state.owed.clone(), state.reports.len(), state.blamed.len()) == before {
            return file_state.reports;
        }
    }
}

/// The text of an event: `\\` is `\` and `\n` a new line (`oneLine` in `std/test.fg`).
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, chars.clone().next()) {
            ('\\', Some('n')) => {
                out.push('\n');
                chars.next();
            }
            ('\\', Some('\\')) => {
                out.push('\\');
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

/// `error: a.test.fg:3: message` -> `error: a.test.fg:3: beforeEach failed: message`, in the last error.
fn prefixed(text: &str, what: &str) -> String {
    let Some(start) = text.rfind("error: ").filter(|&i| i == 0 || text.as_bytes()[i - 1] == b'\n') else {
        // before the last line: `beforeAll failed: the hook did not end in 1s`
        let body = text.trim_end_matches('\n');
        let last = body.rfind('\n').map_or(0, |i| i + 1);
        return format!("{}{what}{}\n", &body[..last], &body[last..]);
    };
    let line = &text[start + "error: ".len()..];
    // after the place, if it has one: `file.fg:3: `
    let place = line.find(": ").filter(|&i| {
        let head = &line[..i];
        head.rsplit_once(':').is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    let at = start + "error: ".len() + place.map_or(0, |i| i + 2);
    format!("{}{what}{}", &text[..at], &text[at..])
}

enum Ended {
    Status(std::process::ExitStatus),
    TimedOut,
    NotStarted(String),
}

/// The longest that `fogu jit` may take to compile a test file, before it runs.
const COMPILING: Duration = Duration::from_secs(300);

/// A process with what it writes, out and error, in one stream and in order, a line at a time.
fn start(command: &mut Command) -> Result<(std::process::Child, mpsc::Receiver<String>), String> {
    let (reader, writer) = std::io::pipe().map_err(|e| e.to_string())?;
    command.stdout(writer.try_clone().map_err(|e| e.to_string())?).stderr(writer);
    let child = command.spawn().map_err(|e| e.to_string());
    // the ends of the pipe that the process has: the stream ends with it
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let child = child?;
    let (send, lines) = mpsc::channel();
    std::thread::spawn(move || {
        use std::io::BufRead;
        let mut reader = std::io::BufReader::new(reader);
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            if send.send(String::from_utf8_lossy(&line).into_owned()).is_err() {
                return;
            }
            line.clear();
        }
    });
    Ok((child, lines))
}

/// The processes that run the registered tests of a file. On Unix, `fogu jit` compiles the file once and
/// waits (`fogu_std::base::test::serve`); each run is a copy of that process, made with `fork`, which only
/// has to run. Elsewhere, each run compiles the file again.
struct Runs<'a> {
    fogu: &'a Path,
    file: &'a str,
    filter: &'a str,
    timeout: Duration,
    /// Of the events.
    mark: String,
    #[cfg(unix)]
    server: Option<Server>,
}

#[cfg(unix)]
struct Server {
    process: std::process::Child,
    input: std::process::ChildStdin,
    lines: mpsc::Receiver<String>,
}

#[cfg(unix)]
impl Drop for Server {
    fn drop(&mut self) {
        // the end of its input ends it
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// An event of `fogu_std::base::test::serve`, `ready`, `pid` or `status`, with its number and what came before
/// it in the line (what a copy wrote without ending the line).
#[cfg(unix)]
fn server_event<'a>(line: &'a str, mark: &str) -> Option<(&'a str, i64, &'a str)> {
    let start = format!("\u{1}fogu-test {mark} ");
    let at = line.find(&start)?;
    let event = line[at + start.len()..].trim_end_matches(['\n', '\r']);
    let (kind, number) = event.split_once(' ').unwrap_or((event, "0"));
    ["ready", "pid", "status"].contains(&kind).then(|| (kind, number.parse().unwrap_or(0), &line[..at]))
}

impl Runs<'_> {
    fn command(&self) -> Command {
        let mut command = Command::new(self.fogu);
        command.args(["jit"]).arg(self.file).stdin(Stdio::null());
        command.env("FOGU_TEST_EVENTS", &self.mark).env("FOGU_TEST_FILTER", self.filter);
        command
    }

    /// Runs the registered tests of the file once; `event` sees each line that they write, and says whether
    /// it was an event. Each event starts the time limit again: each call of a test or a hook has its own.
    fn run(&mut self, done: &str, cleanup: &str, groups: &str, event: &mut dyn FnMut(&str, Instant) -> bool) -> Ended {
        #[cfg(unix)]
        if std::env::var_os("FOGU_TEST_NO_FORK").is_none() {
            return self.run_copy(done, cleanup, groups, event);
        }
        self.run_fresh(done, cleanup, groups, event)
    }

    /// The same, in a copy of the process that compiled the file. The run ends when the copy ends, even if a
    /// program that it started still has its output.
    #[cfg(unix)]
    fn run_copy(&mut self, done: &str, cleanup: &str, groups: &str, event: &mut dyn FnMut(&str, Instant) -> bool) -> Ended {
        use std::io::Write;
        use std::os::unix::process::ExitStatusExt;
        if self.server.is_none() {
            let mut command = self.command();
            command.env("FOGU_TEST_SERVER", "1").stdin(Stdio::piped());
            let (mut process, lines) = match start(&mut command) {
                Ok(started) => started,
                Err(e) => return Ended::NotStarted(e),
            };
            let input = process.stdin.take().expect("piped");
            let server = Server { process, input, lines };
            // what it says before it is ready is why it is not
            let mut said = String::new();
            loop {
                match server.lines.recv_timeout(COMPILING) {
                    Ok(line) if server_event(&line, &self.mark).is_some_and(|(kind, ..)| kind == "ready") => break,
                    Ok(line) => said += &line,
                    Err(_) => return Ended::NotStarted(said),
                }
            }
            self.server = Some(server);
        }
        let server = self.server.as_mut().expect("started");
        if writeln!(server.input, "{done}\t{cleanup}\t{groups}").and_then(|_| server.input.flush()).is_err() {
            self.server = None;
            return Ended::NotStarted("the process of the tests ended".into());
        }
        let (mut pid, mut killed) = (0, None);
        let mut since = Instant::now();
        loop {
            // after the copy is ended, its status comes at once
            let left = if killed.is_some() { Duration::from_secs(5).saturating_sub(since.elapsed()) } else { self.timeout.saturating_sub(since.elapsed()) };
            match server.lines.recv_timeout(left) {
                Ok(line) => {
                    let now = Instant::now();
                    let server = server_event(&line, &self.mark);
                    if let Some((_, _, before)) = server.filter(|(_, _, before)| !before.is_empty()) {
                        event(before, now);
                    }
                    match server {
                        Some(("pid", n, _)) => {
                            pid = n;
                            since = now;
                        }
                        Some(("status", status, _)) => return killed.unwrap_or(Ended::Status(std::process::ExitStatus::from_raw(status as i32))),
                        _ => {
                            if event(&line, now) && killed.is_none() {
                                since = now;
                            }
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) if killed.is_none() && pid > 0 => {
                    fogu_std::base::test::kill(pid as i32);
                    killed = Some(Ended::TimedOut);
                    since = Instant::now();
                }
                Err(_) => {
                    self.server = None;
                    return killed.unwrap_or(Ended::NotStarted("the process of the tests ended".into()));
                }
            }
        }
    }

    /// The same, with a new `fogu jit` (on Windows, or with FOGU_TEST_NO_FORK, which is for testing this).
    /// The run ends when the process ends, even if a program that it started still has its output.
    fn run_fresh(&mut self, done: &str, cleanup: &str, groups: &str, event: &mut dyn FnMut(&str, Instant) -> bool) -> Ended {
        let mut command = self.command();
        command.env("FOGU_TEST_DONE", done).env("FOGU_TEST_CLEANUP", cleanup).env("FOGU_TEST_GROUPS", groups);
        let (mut child, lines) = match start(&mut command) {
            Ok(started) => started,
            Err(e) => return Ended::NotStarted(e),
        };
        // until `begin`, the program is compiled: the time limit is for what it runs
        let mut since = Instant::now();
        let mut limit = self.timeout.max(COMPILING);
        let mut status = None;
        loop {
            // after the end, what it wrote is already in the stream
            let left = if status.is_some() { Duration::from_millis(100) } else { limit.saturating_sub(since.elapsed()).min(Duration::from_millis(10)) };
            match lines.recv_timeout(left) {
                Ok(line) => {
                    let now = Instant::now();
                    if event(&line, now) && status.is_none() {
                        since = now;
                        limit = self.timeout;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return match status.map_or_else(|| child.wait(), Ok) {
                        Ok(status) => Ended::Status(status),
                        Err(e) => Ended::NotStarted(e.to_string()),
                    };
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(status) = status {
                        return Ended::Status(status);
                    }
                    match child.try_wait() {
                        Ok(Some(ended)) => status = Some(ended),
                        Ok(None) if since.elapsed() < limit => {}
                        _ => {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Ended::TimedOut;
                        }
                    }
                }
            }
        }
    }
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
    fn events_keep_their_text() {
        assert_eq!(unescape("a\\nb"), "a\nb");
        assert_eq!(unescape("a\\\\nb"), "a\\nb");
        assert_eq!(unescape("tab\there\\"), "tab\there\\");
    }

    #[test]
    fn durations() {
        assert_eq!(duration("500ms"), Some(Duration::from_millis(500)));
        assert_eq!(duration("30s"), Some(Duration::from_secs(30)));
        assert_eq!(duration("2m"), Some(Duration::from_secs(120)));
        assert_eq!(duration("30"), Some(Duration::from_secs(30)));
        for bad in ["", "s", "0", "0s", "-1s", "1h", "99999999999999999999s", "18446744073709551615m"] {
            assert_eq!(duration(bad), None, "{bad}");
        }
    }
}
