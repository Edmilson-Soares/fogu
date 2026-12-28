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
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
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
    let start_time = Instant::now();
    let mut command = Command::new(fogu);
    command.args(["jit", "--test", &test.name]).arg(&test.file).stdin(Stdio::null());
    // the programs that it starts are in its group, which is ended with it
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let (mut child, items) = match start(&mut command, &event_mark()) {
        Ok(started) => started,
        Err(e) => return (Outcome::Failed(format!("could not start the test: {e}\n")), start_time.elapsed()),
    };
    let (mut text, mut began, mut exited) = (String::new(), None, None);
    let ended = follow(&mut child, &items, timeout, &mut |item, now| match item {
        Item::Output(output) => {
            text += &output;
            false
        }
        Item::Event(event) => {
            // `begin`: it is compiled, and its time starts
            match event.split_once(' ') {
                Some(("exit", code)) => exited = code.parse::<u32>().ok(),
                // a task that ends the program, with its error
                Some(("task", rest)) => {
                    if let Some((_, error)) = rest.split_once(' ') {
                        text = whole_lines(std::mem::take(&mut text)) + &format!("error: {}\n", unescape(error));
                    }
                }
                _ if event == "begin" => began = Some(now),
                _ => {}
            }
            true
        }
    });
    let time = began.unwrap_or(start_time).elapsed();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    match ended {
        Ended::Status(status) if status.success() && exited.is_none() => (Outcome::Passed, time),
        Ended::Status(status) => {
            if let Some(why) = super::crash(&status) {
                text += &format!("the test was ended by the system: {why}\n");
            } else if let Some(code) = exited {
                text += &format!("the test ended the program with exit code {code}\n");
            }
            (Outcome::Failed(text), time)
        }
        Ended::TimedOut => (Outcome::Failed(format!("{text}the test did not end in {timeout:?}\n")), time),
        Ended::NotStarted(e) => (Outcome::Failed(format!("{text}could not start the test: {e}\n")), time),
    }
}

/// `fogu test`: whether everything passed.
pub fn run(args: &[String]) -> Result<bool, String> {
    let mut options = parse(args)?;
    #[cfg(unix)]
    fogu_std::base::test::end_groups_on_signals();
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
    /// A test: its `beforeEach`, its body (`test`) or its `afterEach` (with the number of the afterEach).
    Test(usize, &'static str, usize),
    /// The `beforeAll` of a group, with the tests that it prepares.
    BeforeAll(usize, Vec<usize>),
    /// An `afterAll` of a group, and its number.
    AfterAll(usize, usize),
    /// An `afterEach` of a test that already has its result: the cleanup that a process that ended owed.
    Cleanup(usize, usize),
}

/// What started a task (fg): a test, or the beforeAll or the afterAll of a group (`OWNER` in fogu-std).
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    Test(usize),
    BeforeAll(usize),
    AfterAll(usize),
}

impl Owner {
    fn of(code: i64) -> Option<Owner> {
        match code {
            0.. => Some(Owner::Test(code as usize)),
            -1 => None,
            _ => {
                let n = (-2 - code) as usize;
                Some(if n % 2 == 0 { Owner::BeforeAll(n / 2) } else { Owner::AfterAll(n / 2) })
            }
        }
    }

    /// Is it what was running?
    fn runs_in(&self, place: &Place) -> bool {
        match (*self, place) {
            (Owner::Test(id), Place::Test(t, ..) | Place::Cleanup(t, _)) => id == *t,
            (Owner::BeforeAll(g), Place::BeforeAll(h, _)) => g == *h,
            (Owner::AfterAll(g), Place::AfterAll(h, _)) => g == *h,
            _ => false,
        }
    }

    /// A test has its result; a hook that is not running has ended.
    fn has_ended(&self, state: &Registered) -> bool {
        match *self {
            Owner::Test(id) => state.done.contains(&id),
            _ => true,
        }
    }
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

/// On Windows, the number in the mark of the events of `fogu:test`, in the output: what the tests write does
/// not have it by chance.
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
    /// What failed after it had ended, in a task that it started.
    blamed: Vec<Owner>,
}

impl Registered {
    fn name(&self, id: usize) -> String {
        self.names.get(&id).cloned().unwrap_or_default()
    }

    /// "group > afterAll", or "afterAll" for the file; the same for "beforeAll".
    fn hook(&self, g: usize, hook: &str) -> String {
        match self.groups.get(&g) {
            Some(name) if g != 0 => format!("{name} > {hook}"),
            _ => hook.to_string(),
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
    }
}

/// The tests that a file registers: they run in one process, and after a test or a hook that ends it, in
/// another one that first does the cleanup that it owed, and then goes on.
fn run_registered(fogu: &Path, file: &str, filter: &str, timeout: Duration) -> Vec<Report> {
    #[cfg(unix)]
    let mut runs = Runs { fogu, file, filter, timeout, mark: event_mark(), server: None };
    #[cfg(not(unix))]
    let mut runs = Runs { fogu, file, filter, timeout, mark: event_mark() };
    let mut file_state = Registered::default();
    let state = &mut file_state;
    loop {
        let before = (state.done.len(), state.owed.clone(), state.reports.len(), state.blamed.len());
        let mut place = Place::Top;
        let mut output = String::new();
        let mut started = Instant::now();
        let mut finished = false;
        let mut events = 0;
        // whose task is failing (`OWNER` in fogu-std)
        let mut blame = None;
        // and its error, apart: the main core may still say events that it had written
        let mut task_error = None;
        // the code of `exit(code)`
        let mut exited = None;
        let list = state.done.iter().map(usize::to_string).collect::<Vec<_>>().join(",");
        let (cleanup, groups) = state.owed.settings();
        let ended = runs.run(&list, &cleanup, &groups, &mut |item, now| {
            let event = match item {
                Item::Output(text) => {
                    output += &text;
                    return false;
                }
                Item::Event(event) => event,
            };
            events += 1;
            let event = event.trim_end_matches(['\n', '\r']);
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
                    place = Place::Test(number, "beforeEach", 0);
                    state.owed.test = Some((number, 0));
                    output.clear();
                    started = now;
                }
                "call" => {
                    let (what, more) = (id, rest);
                    let mut numbers = more.split(' ').filter_map(|n| n.parse::<usize>().ok());
                    let n = numbers.next().unwrap_or(usize::MAX);
                    match what {
                        "beforeEach" => place = Place::Test(n, "beforeEach", 0),
                        "test" => place = Place::Test(n, "test", 0),
                        "afterEach" => {
                            let i = numbers.next().unwrap_or(0);
                            state.owed.test = Some((n, i + 1));
                            if state.done.contains(&n) {
                                // the cleanup of a test of the process before
                                place = Place::Cleanup(n, i);
                                output.clear();
                            } else {
                                place = Place::Test(n, "afterEach", i);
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
                            place = Place::AfterAll(n, k);
                            output.clear();
                            started = now;
                        }
                        _ => {}
                    }
                }
                "pass" | "fail" => {
                    let outcome = if kind == "pass" { Outcome::Passed } else { Outcome::Failed(whole_lines(std::mem::take(&mut output)) + &message(rest)) };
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
                    let text = whole_lines(std::mem::take(&mut output)) + &message(rest);
                    let name = state.hook(number, "afterAll");
                    state.reports.push(Report { name, outcome: Outcome::Failed(text), time: now - started });
                }
                "note" => {
                    let note = message(rest);
                    if matches!(place, Place::Cleanup(..)) {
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
                    // whose task ends the process, with its error if it has one (`task 3 message`); what comes
                    // after is the rest of the error
                    blame = id.parse::<i64>().ok().and_then(Owner::of);
                    output.clear();
                    task_error = (!rest.is_empty()).then(|| message(rest));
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
        // the error of the task that ended the process, not what the main core wrote meanwhile
        let mut text = task_error.unwrap_or(output);
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        // why it ended, for the test, the hook or the file
        let crash = status.as_ref().and_then(super::crash);
        let said = |what: &str| match (&crash, exited) {
            (Some(crash), _) => format!("the {what} was ended by the system: {crash}\n"),
            (None, Some(code)) if why.is_empty() => format!("the {what} ended the program with exit code {code}\n"),
            _ if why.is_empty() => String::new(),
            _ => format!("the {what} {why}\n"),
        };
        // a task of a test or a hook that has ended: that one fails, and what the task interrupted runs again
        let ended_before = blame.filter(|owner| !state.blamed.contains(owner) && !owner.runs_in(&place) && owner.has_ended(state));
        if let Some(owner) = ended_before {
            let failure = format!("{text}{}", said("task").replace("the task ", "the task (fg) "));
            match owner {
                Owner::Test(id) => state.fail_after(id, &format!("{failure}in a task (fg) that the test started, which failed after the test had ended\n")),
                Owner::BeforeAll(g) | Owner::AfterAll(g) => {
                    let hook = if matches!(owner, Owner::BeforeAll(_)) { "beforeAll" } else { "afterAll" };
                    let name = state.hook(g, hook);
                    let text = format!("{failure}in a task (fg) that the {hook} started, which failed after the {hook} had ended\n");
                    state.reports.push(Report { name, outcome: Outcome::Failed(text), time: Duration::ZERO });
                }
            }
            state.blamed.push(owner);
            // the hook that it interrupted runs again, in the cleanup (a test runs again whole)
            match place {
                Place::Test(id, "afterEach", i) | Place::Cleanup(id, i) => state.owed.test = Some((id, i)),
                Place::AfterAll(g, k) => {
                    if let Some(owed) = state.owed.groups.iter_mut().find(|(owed, _)| *owed == g) {
                        owed.1 = k;
                    }
                }
                _ => {}
            }
            continue;
        }
        // a task of a hook, again (it runs again with what it is for)
        if let Some(owner @ (Owner::BeforeAll(g) | Owner::AfterAll(g))) = blame.filter(|owner| !owner.runs_in(&place)) {
            let hook = state.hook(g, if matches!(owner, Owner::BeforeAll(_)) { "beforeAll" } else { "afterAll" });
            text += &format!("in a task (fg) that {hook} started\n");
        }
        match place {
            Place::Test(id, phase, _) => {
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
            Place::AfterAll(g, _) => {
                let name = state.hook(g, "afterAll");
                state.reports.push(Report { name, outcome: Outcome::Failed(text + &said("hook")), time: started.elapsed() });
            }
            Place::Cleanup(id, _) => {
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

/// What a process of the tests gives: what it writes (out and error together), or one of its events.
enum Item {
    Output(String),
    Event(String),
}

/// Starts a process, with what it writes and its events in their order. On Unix the events have a pipe of
/// their own, file descriptor 3 of the process (FOGU_TEST_EVENTS=fd:3), and each is answered on 4, which
/// the programs that it starts do not get: what the tests write is only output. On Windows they are lines of the output with a mark
/// (`event_mark`). Either way the tests are trusted code: this keeps a test from writing an event by
/// accident, not one that sets out to.
fn start(command: &mut Command, mark: &str) -> Result<(std::process::Child, mpsc::Receiver<Item>), String> {
    let show = |e: std::io::Error| e.to_string();
    let (reader, writer) = std::io::pipe().map_err(show)?;
    command.stdout(writer.try_clone().map_err(show)?).stderr(writer);
    #[cfg(unix)]
    let (events, events_writer, answers) = {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        let (events, events_writer) = std::io::pipe().map_err(show)?;
        let (answers_reader, answers) = std::io::pipe().map_err(show)?;
        let (fd, answers_fd) = (events_writer.as_raw_fd(), answers_reader.as_raw_fd());
        command.env("FOGU_TEST_EVENTS", "fd:3");
        // Safety: only fcntl, dup2 and close, between fork and exec
        unsafe { command.pre_exec(move || fogu_std::base::test::events_to_3(fd, answers_fd)) };
        let _ = mark;
        (events, (events_writer, answers_reader), answers)
    };
    #[cfg(not(unix))]
    command.env("FOGU_TEST_EVENTS", mark);
    let child = command.spawn().map_err(show);
    // the ends of the pipes that the process has: they end with it
    command.stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    drop(events_writer);
    let child = child?;
    let (send, items) = mpsc::channel();
    #[cfg(unix)]
    std::thread::spawn(move || {
        fogu_std::base::test::follow(reader.into(), events.into(), answers.into(), |event, text| send.send(if event { Item::Event(text) } else { Item::Output(text) }).is_ok())
    });
    #[cfg(not(unix))]
    {
        let start = format!("\u{1}fogu-test {mark} ");
        std::thread::spawn(move || {
            use std::io::BufRead;
            let mut reader = std::io::BufReader::new(reader);
            let mut line = Vec::new();
            while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let text = String::from_utf8_lossy(&line).into_owned();
                line.clear();
                let items = match text.find(&start) {
                    Some(at) => vec![Item::Output(text[..at].to_string()), Item::Event(text[at + start.len()..].trim_end_matches(['\n', '\r']).to_string())],
                    None => vec![Item::Output(text)],
                };
                for item in items {
                    if send.send(item).is_err() {
                        return;
                    }
                }
            }
        });
    }
    Ok((child, items))
}

/// Ends what is left of a process of the tests, and the programs that it started (its group).
fn end_group(pid: u32) {
    #[cfg(unix)]
    fogu_std::base::test::kill_group(pid as i32);
    #[cfg(not(unix))]
    let _ = pid;
}

/// Follows a process that `start` started, until it ends: then the run ends, even if a program that it
/// started still has its output, and the programs of its group are ended. `item` sees what it writes and
/// its events, and says whether it was an event: each one starts the time limit again. Until the first,
/// the program is compiled.
fn follow(child: &mut std::process::Child, items: &mpsc::Receiver<Item>, timeout: Duration, item: &mut dyn FnMut(Item, Instant) -> bool) -> Ended {
    #[cfg(unix)]
    fogu_std::base::test::follow_group(child.id() as i32);
    let mut since = Instant::now();
    let mut limit = timeout.max(COMPILING);
    let mut exited = false;
    let mut timed_out = false;
    loop {
        // after the end, what it wrote is already in the pipes
        let left = if exited { Duration::from_millis(100) } else { limit.saturating_sub(since.elapsed()).min(Duration::from_millis(10)) };
        match items.recv_timeout(left) {
            Ok(next) => {
                let now = Instant::now();
                if item(next, now) && !exited {
                    since = now;
                    limit = timeout;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                has_ended(child, true);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) if exited => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if has_ended(child, false) {
                    exited = true;
                } else if since.elapsed() >= limit {
                    timed_out = true;
                    break;
                }
            }
        }
    }
    // the process has ended or is ended, and is not yet taken away: its group is ended with it
    end_group(child.id());
    let _ = child.kill();
    match child.wait() {
        _ if timed_out => Ended::TimedOut,
        Ok(status) => Ended::Status(status),
        Err(e) => Ended::NotStarted(e.to_string()),
    }
}

/// Has the process ended? On Unix it is not taken away (`waitpid`), so that its group can still be ended.
fn has_ended(child: &mut std::process::Child, wait: bool) -> bool {
    #[cfg(unix)]
    return fogu_std::base::test::ended(child.id() as i32, wait);
    #[cfg(not(unix))]
    {
        if wait {
            let _ = child.wait();
            return true;
        }
        child.try_wait().map_or(true, |status| status.is_some())
    }
}

/// The processes that run the registered tests of a file. On Unix, `fogu jit` compiles the file once and
/// waits (`fogu_std::base::test::serve`); each run is a copy of that process, made with `fork`, which only
/// has to run. Elsewhere, each run compiles the file again.
struct Runs<'a> {
    fogu: &'a Path,
    file: &'a str,
    filter: &'a str,
    timeout: Duration,
    /// Of the events, on Windows.
    mark: String,
    #[cfg(unix)]
    server: Option<Server>,
}

#[cfg(unix)]
struct Server {
    process: std::process::Child,
    input: std::process::ChildStdin,
    items: mpsc::Receiver<Item>,
}

#[cfg(unix)]
impl Drop for Server {
    fn drop(&mut self) {
        fogu_std::base::test::forget_server(self.process.id() as i32);
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// An event of `fogu_std::base::test::serve`, `ready`, `pid` or `status`, with its number.
#[cfg(unix)]
fn server_event(event: &str) -> Option<(&str, i64)> {
    let (kind, number) = event.split_once(' ').unwrap_or((event, "0"));
    ["ready", "pid", "status"].contains(&kind).then(|| (kind, number.parse().unwrap_or(0)))
}

impl Runs<'_> {
    fn command(&self) -> Command {
        let mut command = Command::new(self.fogu);
        command.args(["jit"]).arg(self.file).stdin(Stdio::null());
        command.env("FOGU_TEST_FILTER", self.filter);
        command
    }

    /// Runs the registered tests of the file once; `item` sees what they write and their events, and says
    /// whether it was an event. Each event starts the time limit again: each call of a test or a hook has
    /// its own.
    fn run(&mut self, done: &str, cleanup: &str, groups: &str, item: &mut dyn FnMut(Item, Instant) -> bool) -> Ended {
        #[cfg(unix)]
        if std::env::var_os("FOGU_TEST_NO_FORK").is_none() {
            return self.run_copy(done, cleanup, groups, item);
        }
        self.run_fresh(done, cleanup, groups, item)
    }

    /// The same, in a copy of the process that compiled the file, in a group of its own. The run ends when
    /// the copy ends, and then what is left of its group is ended.
    #[cfg(unix)]
    fn run_copy(&mut self, done: &str, cleanup: &str, groups: &str, item: &mut dyn FnMut(Item, Instant) -> bool) -> Ended {
        use std::io::Write;
        use std::os::unix::process::ExitStatusExt;
        if self.server.is_none() {
            let mut command = self.command();
            command.env("FOGU_TEST_SERVER", "1").stdin(Stdio::piped());
            let (mut process, items) = match start(&mut command, &self.mark) {
                Ok(started) => started,
                Err(e) => return Ended::NotStarted(e),
            };
            let input = process.stdin.take().expect("piped");
            fogu_std::base::test::follow_server(process.id() as i32);
            let server = Server { process, input, items };
            // what it says before it is ready is why it is not
            let mut said = String::new();
            loop {
                match server.items.recv_timeout(COMPILING) {
                    Ok(Item::Event(e)) if server_event(&e).is_some_and(|(kind, _)| kind == "ready") => break,
                    Ok(Item::Output(text)) => said += &text,
                    Ok(Item::Event(_)) => {}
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
            match server.items.recv_timeout(left) {
                Ok(next) => {
                    let now = Instant::now();
                    let control = match &next {
                        Item::Event(e) => server_event(e),
                        Item::Output(_) => None,
                    };
                    match control {
                        // only the first: a test could say another
                        Some(("pid", _)) if pid > 0 => {}
                        Some(("pid", n)) => {
                            pid = n;
                            since = now;
                        }
                        Some(("status", status)) => {
                            // the process that copies has ended its group already, before taking it away
                            return killed.unwrap_or(Ended::Status(std::process::ExitStatus::from_raw(status as i32)));
                        }
                        _ => {
                            if item(next, now) && killed.is_none() {
                                since = now;
                            }
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) if killed.is_none() && pid > 0 => {
                    // the process that copies ends it and its group: it knows that it has not taken it away
                    fogu_std::base::test::end_copy_of(server.process.id() as i32);
                    killed = Some(Ended::TimedOut);
                    since = Instant::now();
                }
                Err(_) => {
                    // the process that copies is gone: the copy, if it is left, ends at its next event, when it
                    // finds no answer (it may have been taken away: it is not signalled)
                    self.server = None;
                    return killed.unwrap_or(Ended::NotStarted("the process of the tests ended".into()));
                }
            }
        }
    }

    /// The same, with a new `fogu jit` (on Windows, or with FOGU_TEST_NO_FORK, which is for testing this).
    fn run_fresh(&mut self, done: &str, cleanup: &str, groups: &str, item: &mut dyn FnMut(Item, Instant) -> bool) -> Ended {
        let mut command = self.command();
        command.env("FOGU_TEST_DONE", done).env("FOGU_TEST_CLEANUP", cleanup).env("FOGU_TEST_GROUPS", groups);
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let (mut child, items) = match start(&mut command, &self.mark) {
            Ok(started) => started,
            Err(e) => return Ended::NotStarted(e),
        };
        follow(&mut child, &items, self.timeout, item)
    }
}

/// What a test wrote, ended by a newline if it has none, before a message.
fn whole_lines(mut text: String) -> String {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text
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
