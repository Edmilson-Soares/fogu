//! `fogu:shell`: a small shell that is the same on every system. It has pipes, `&&`, `||`, `;`, redirections, variables,
//! `$(...)`, quotes, `*` and `~`, and the usual commands are in here; the others are programs of the system. The value
//! of a variable is never read as part of the command.
//!
//! A command ends before the next one of its pipe starts. The whole line runs in another thread, and the other tasks
//! of the program go on.

mod commands;
mod files;
mod line;

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::output::fogu_flush;
use crate::runtime::text::{bytes, Str};
use crate::runtime::worker::{Effect, PROGRAMS};
use crate::system::{name as os_name, path_text, reason};
use commands::{builtin, fail, find_program_in, BUILTINS};
use files::{glob, Pattern};
use line::{parse, quote, Cmd, Op, Part, Redir, Script, Word};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// `$(...)` inside `$(...)`.
const DEEPEST: usize = 50;
/// The code of a line that did not end in its time, as in `timeout`.
const LATE: i32 = 124;

#[derive(Clone)]
struct Ctx {
    cwd: PathBuf,
    env: BTreeMap<String, String>,
    last: i32,
    exited: bool,
    /// With the commands that are in here.
    native: bool,
    /// What is written goes to the terminal as it happens.
    terminal: bool,
    limit: Option<Instant>,
    depth: usize,
}

impl Ctx {
    fn late(&self) -> bool {
        self.limit.is_some_and(|l| Instant::now() >= l)
    }
}

#[derive(Default)]
struct Out {
    code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn path_string(p: &Path) -> String {
    String::from_utf8_lossy(&path_text(p)).into_owned()
}

fn resolve(cwd: &Path, p: &str) -> PathBuf {
    cwd.join(os_name(p.as_bytes()))
}

fn home() -> Option<String> {
    std::env::var("HOME").ok().or_else(|| std::env::var("USERPROFILE").ok()).filter(|h| !h.is_empty())
}

fn expand_home(p: &str) -> String {
    match (p.strip_prefix('~'), home()) {
        (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("{h}{rest}"),
        _ => p.to_string(),
    }
}

/// A word gives one argument, or several if it stands for the names of files.
fn expand(w: &Word, ctx: &Ctx) -> Result<Vec<String>, String> {
    let mut all: Pattern = Vec::new();
    for (i, p) in w.iter().enumerate() {
        let text = match p {
            Part::Lit(s, false) if i == 0 => expand_home(s),
            Part::Lit(s, _) | Part::Glob(s) => s.clone(),
            Part::Var(name) if name == "?" => ctx.last.to_string(),
            Part::Var(name) => ctx.env.get(name).cloned().unwrap_or_default(),
            Part::Sub(source) => {
                if ctx.depth == DEEPEST {
                    return Err("too many $(...) inside each other".into());
                }
                // what it changes, as its folder, stays there
                let mut inner = Ctx { terminal: false, depth: ctx.depth + 1, ..ctx.clone() };
                let out = run_script(&parse(source)?, &mut inner, None)?;
                String::from_utf8_lossy(&out.stdout).trim_end_matches(['\n', '\r']).to_string()
            }
        };
        let special = matches!(p, Part::Glob(_));
        all.extend(text.chars().map(|c| (c, special)));
    }
    if all.iter().any(|c| c.1) {
        let found = glob(&ctx.cwd, &all);
        if !found.is_empty() {
            return Ok(found);
        }
    }
    Ok(vec![all.into_iter().map(|c| c.0).collect()])
}

fn run_script(script: &Script, ctx: &mut Ctx, input: Option<&[u8]>) -> Result<Out, String> {
    let mut all = Out::default();
    for (op, pipeline) in &script.items {
        if ctx.exited {
            break;
        }
        if (*op == Op::And && ctx.last != 0) || (*op == Op::Or && ctx.last == 0) {
            continue;
        }
        let out = run_pipeline(pipeline, ctx, input)?;
        ctx.last = out.code;
        all.stdout.extend(out.stdout);
        all.stderr.extend(out.stderr);
        if ctx.late() {
            all.stderr.extend(b"the time ended\n");
            ctx.last = LATE;
            ctx.exited = true;
        }
        all.code = ctx.last;
    }
    Ok(all)
}

fn run_pipeline(cmds: &[Cmd], ctx: &mut Ctx, input: Option<&[u8]>) -> Result<Out, String> {
    let mut input = input.map(<[u8]>::to_vec);
    if let [cmd] = cmds {
        return run_cmd(cmd, ctx, input);
    }
    let mut all = Out::default();
    for (i, cmd) in cmds.iter().enumerate() {
        // what a command of a pipe changes, as its folder, stays there
        let last = i + 1 == cmds.len();
        let mut inner = Ctx { terminal: ctx.terminal && last, ..ctx.clone() };
        let out = run_cmd(cmd, &mut inner, input.take())?;
        if ctx.terminal && !last {
            write_terminal(&[], &out.stderr);
        } else {
            all.stderr.extend(out.stderr);
        }
        all.code = out.code;
        if last {
            all.stdout = out.stdout;
        } else {
            input = Some(out.stdout);
        }
    }
    Ok(all)
}

/// Was it written?
fn write_terminal(stdout: &[u8], stderr: &[u8]) -> bool {
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    let written = out.write_all(stdout).and_then(|_| out.flush());
    let _ = err.write_all(stderr);
    if let Err(e) = &written {
        let _ = err.write_all(format!("shell: the output was not written: {}\n", reason(e)).as_bytes());
    }
    written.is_ok()
}

fn write_file(ctx: &Ctx, w: &Word, data: &[u8], append: bool) -> Result<(), String> {
    let name = expand(w, ctx)?.join(" ");
    let file = std::fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(resolve(&ctx.cwd, &name));
    file.and_then(|mut f| f.write_all(data)).map_err(|e| format!("{name}: {}", reason(&e)))
}

fn run_cmd(cmd: &Cmd, ctx: &mut Ctx, mut input: Option<Vec<u8>>) -> Result<Out, String> {
    let mut args = Vec::new();
    for w in &cmd.words {
        args.extend(expand(w, ctx)?);
    }
    let mut assigned = Vec::new();
    for (k, w) in &cmd.assigns {
        assigned.push((k.clone(), expand(w, ctx)?.join(" ")));
    }
    for r in &cmd.redirs {
        if let Redir::In(w) = r {
            let name = expand(w, ctx)?.join(" ");
            match std::fs::read(resolve(&ctx.cwd, &name)) {
                Ok(d) => input = Some(d),
                Err(e) => return ended(ctx, fail(1, format!("{name}: {}", reason(&e)))?),
            }
        }
    }
    let elsewhere = cmd.redirs.iter().any(|r| !matches!(r, Redir::In(_)));
    let mut out = if args.is_empty() {
        // `NAME=value` alone is a variable of the line
        ctx.env.extend(assigned);
        Out::default()
    } else {
        let before: Vec<_> = assigned.into_iter().map(|(k, v)| (k.clone(), ctx.env.insert(k, v))).collect();
        let out = exec_one(&args, ctx, input, ctx.terminal && !elsewhere);
        for (k, old) in before {
            match old {
                Some(v) => ctx.env.insert(k, v),
                None => ctx.env.remove(&k),
            };
        }
        out.or_else(|why| fail(1, why))?
    };
    for r in &cmd.redirs {
        match r {
            Redir::ErrToOut => out.stdout.append(&mut out.stderr),
            Redir::OutToErr => out.stderr.append(&mut out.stdout),
            _ => {}
        }
    }
    for r in &cmd.redirs {
        let written = match r {
            Redir::Out(w, append) => write_file(ctx, w, &std::mem::take(&mut out.stdout), *append),
            Redir::Err(w, append) => write_file(ctx, w, &std::mem::take(&mut out.stderr), *append),
            Redir::All(w) => {
                let mut data = std::mem::take(&mut out.stdout);
                data.append(&mut out.stderr);
                write_file(ctx, w, &data, false)
            }
            _ => Ok(()),
        };
        if let Err(why) = written {
            out.stderr.extend(format!("{why}\n").into_bytes());
            out.code = 1;
        }
    }
    ended(ctx, out)
}

/// With the terminal, what a command of this shell wrote goes there now.
fn ended(ctx: &Ctx, mut out: Out) -> Result<Out, String> {
    if ctx.terminal && !write_terminal(&std::mem::take(&mut out.stdout), &std::mem::take(&mut out.stderr)) {
        out.code = 1;
    }
    Ok(out)
}

/// What comes from a program, as it comes.
fn reader(pipe: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
    let (give, take) = channel();
    if let Some(mut pipe) = pipe {
        std::thread::spawn(move || {
            let mut part = vec![0; 64 * 1024];
            while let Ok(n @ 1..) = pipe.read(&mut part) {
                if give.send(part[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    take
}

/// All of it. A program that was left behind may keep the output open: after the limit nobody waits for it.
fn all(from: Receiver<Vec<u8>>, limit: Option<Instant>) -> Vec<u8> {
    let mut data = Vec::new();
    loop {
        let part = match limit {
            None => from.recv().ok(),
            Some(l) => from.recv_timeout(l.saturating_duration_since(Instant::now()).max(Duration::from_millis(1))).ok(),
        };
        match part {
            Some(p) => data.extend(p),
            None => return data,
        }
    }
}

fn exec_one(args: &[String], ctx: &mut Ctx, input: Option<Vec<u8>>, terminal: bool) -> Result<Out, String> {
    let name = args[0].as_str();
    if ctx.native && BUILTINS.contains(&name) {
        return builtin(name, &args[1..], ctx, input.unwrap_or_default());
    }
    let Some(program) = find_program_in(name, &ctx.env, &ctx.cwd) else {
        return fail(127, format!("{name}: command not found"));
    };
    // a batch file of Windows too: `Command` escapes its arguments, or refuses the ones that it cannot
    let mut c = Command::new(&program);
    c.args(&args[1..]).current_dir(&ctx.cwd).env_clear().envs(&ctx.env);
    c.stdin(match (&input, terminal) {
        (Some(_), _) => Stdio::piped(),
        (None, true) => Stdio::inherit(),
        (None, false) => Stdio::null(),
    });
    if !terminal {
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let mut child = c.spawn().map_err(|e| format!("{name}: {}", reason(&e)))?;
    if let (Some(mut stdin), Some(input)) = (child.stdin.take(), input) {
        // it may read only a part, or nothing
        std::thread::spawn(move || drop(stdin.write_all(&input)));
    }
    let (stdout, stderr) = (reader(child.stdout.take()), reader(child.stderr.take()));
    let status = match ctx.limit {
        None => child.wait(),
        Some(limit) => loop {
            match child.try_wait() {
                Ok(None) if Instant::now() < limit => std::thread::sleep(Duration::from_millis(2)),
                Ok(None) => {
                    let _ = child.kill();
                    break child.wait();
                }
                Ok(Some(status)) => break Ok(status),
                Err(e) => break Err(e),
            }
        },
    };
    let status = status.map_err(|e| format!("{name}: {}", reason(&e)))?;
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal = None;
    Ok(Out { code: status.code().unwrap_or(128 + signal.unwrap_or(0)), stdout: all(stdout, ctx.limit), stderr: all(stderr, ctx.limit) })
}

// ---- for the program ----

struct State {
    env: Vec<(String, String)>,
    text: Buffer,
    errors: Buffer,
    problem: Buffer,
    code: i64,
}
per_thread! { static STATE: State = State { env: Vec::new(), text: Buffer::new(), errors: Buffer::new(), problem: Buffer::new(), code: 0 }; }

unsafe fn text(s: Str) -> String {
    String::from_utf8_lossy(bytes(s)).into_owned()
}

fn environment() -> BTreeMap<String, String> {
    let word = |s: std::ffi::OsString| s.to_string_lossy().into_owned();
    std::env::vars_os().map(|(k, v)| (word(k), word(v))).collect()
}

/// A variable for the next line.
#[no_mangle]
pub unsafe extern "C" fn fogu_shell_env(name: Str, value: Str) {
    STATE.get().env.push((text(name), text(value)));
}

/// Runs a line. `flags`: 1, there is an input; 2, only programs of the system; 4, the output goes to the terminal.
/// 0 if the line is badly written, or if what it wrote is not text.
#[no_mangle]
pub unsafe extern "C" fn fogu_shell_run(line: Str, cwd: Str, input: Str, ms: i64, flags: i64) -> i64 {
    fogu_flush();
    let (line, folder, input) = (text(line), text(cwd), (flags & 1 != 0).then(|| bytes(input).to_vec()));
    let extra = std::mem::take(&mut STATE.get().env);
    let done = PROGRAMS.call(Effect::Reads, move || {
        let script = parse(&line)?;
        let here = std::env::current_dir().map_err(|e| format!("the current folder: {}", reason(&e)))?;
        let cwd = resolve(&here, &expand_home(&folder));
        if !cwd.is_dir() {
            return Err(format!("{folder}: no such folder"));
        }
        let mut env = environment();
        env.extend(extra);
        let limit = u64::try_from(ms).ok().filter(|ms| *ms > 0).and_then(|ms| Instant::now().checked_add(Duration::from_millis(ms)));
        let mut ctx = Ctx { cwd, env, last: 0, exited: false, native: flags & 2 == 0, terminal: flags & 4 != 0, limit, depth: 0 };
        let out = run_script(&script, &mut ctx, input.as_deref())?;
        if out.stdout.contains(&0) {
            return Err("the output is not text: it has a zero byte".into());
        }
        Ok(out)
    });
    let state = STATE.get();
    match done {
        Ok(mut out) => {
            out.stderr.retain(|c| *c != 0);
            state.text.set(out.stdout);
            state.errors.set(out.stderr);
            state.code = out.code.into();
            1
        }
        Err(why) => {
            state.problem.set(why);
            0
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_shell_code() -> i64 {
    STATE.get().code
}
/// 0, the output; 1, the errors; 2, why it did not run; 3, the output without the ends of line at its end.
#[no_mangle]
pub unsafe extern "C" fn fogu_shell_text(which: i64) -> Str {
    let state = STATE.get();
    if which == 3 {
        while state.text.0.last().is_some_and(|c| b"\r\n".contains(c)) {
            state.text.0.pop();
        }
    }
    match which {
        0 | 3 => state.text.pointer(),
        1 => state.errors.pointer(),
        _ => state.problem.pointer(),
    }
}
#[no_mangle]
pub unsafe extern "C" fn fogu_shell_quote(s: Str) -> Str {
    let state = STATE.get();
    state.text.set(quote(&text(s)));
    state.text.pointer()
}
/// "" if there is none.
#[no_mangle]
pub unsafe extern "C" fn fogu_shell_which(name: Str) -> Str {
    let found = find_program_in(&text(name), &environment(), &std::env::current_dir().unwrap_or_default());
    let state = STATE.get();
    state.text.set(found.map_or(Vec::new(), path_text));
    state.text.pointer()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(src: &str, input: &str) -> (i32, String, String) {
        let env = [("NAME".to_string(), "fogu world".to_string())].into_iter().collect();
        let mut ctx = Ctx { cwd: std::env::current_dir().unwrap(), env, last: 0, exited: false, native: true, terminal: false, limit: None, depth: 0 };
        let o = run_script(&parse(src).unwrap(), &mut ctx, Some(input.as_bytes())).unwrap();
        (o.code, String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
    }

    #[test]
    fn pipes_and_operators() {
        assert_eq!(sh("echo b a c | tr ' ' '\\n' | sort", "").1, "a\nb\nc\n");
        assert_eq!(sh("false && echo no || echo yes", "").1, "yes\n");
        assert_eq!(sh("echo 1; echo 2", "").1, "1\n2\n");
        assert_eq!(sh("printf_does_not_exist", "").0, 127);
        assert_eq!(sh("exit 3; echo no", ""), (3, "".into(), "".into()));
        assert_eq!(sh("seq 3 | grep -c .", "").1, "3\n");
    }

    #[test]
    fn quotes_and_variables() {
        assert_eq!(sh("echo \"$NAME\" '$NAME' ${NAME}!", "").1, "fogu world $NAME fogu world!\n");
        assert_eq!(sh("X=1; echo $X; echo $(echo inner | tr a-z A-Z)", "").1, "1\nINNER\n");
        assert_eq!(sh("echo \"a  b\" c", "").1, "a  b c\n");
        assert_eq!(sh("X='; echo no'; echo $X", "").1, "; echo no\n");
        assert_eq!(sh("false; echo $?", "").1, "1\n");
    }

    #[test]
    fn text_tools() {
        assert_eq!(sh("sort -u | uniq -c", "b\na\nb\n").1, "      1 a\n      1 b\n");
        assert_eq!(sh("head -n 2", "1\n2\n3\n").1, "1\n2\n");
        assert_eq!(sh("tail -1", "1\n2\n3\n").1, "3\n");
        assert_eq!(sh("cut -d , -f 2", "a,b,c\nd,e,f\n").1, "b\ne\n");
        assert_eq!(sh("grep -in HELLO", "x\nhello there\n").1, "2:hello there\n");
        assert_eq!(sh("grep -F a.b", "axb\na.b\n").1, "a.b\n");
        assert_eq!(sh("wc -l", "1\n2\n").1, "2\n");
        assert_eq!(sh("sort -n -r", "10\n9\n100\n").1, "100\n10\n9\n");
        assert_eq!(sh("ls -Z", "").2, "ls: the option '-Z' is not known\n");
    }

    #[test]
    fn lines_that_are_wrong() {
        for line in ["echo 'open", "echo a |", "&& echo", "(echo a)", "echo a &", "echo >", "echo $(a"] {
            assert!(parse(line).is_err(), "{line}");
        }
        assert_eq!((quote("it's").as_str(), quote("plain-word").as_str()), ("'it'\\''s'", "plain-word"));
    }
}
