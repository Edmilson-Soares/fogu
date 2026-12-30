//! The usual commands, the same on every system, and where the others are.

use super::files::{copy_all, flags, inside, move_to, remove, runs};
use super::{home, path_string, resolve, Ctx, Out};
use crate::base::regex;
use crate::system::reason;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const BUILTINS: &[&str] = &[
    "echo", "cat", "ls", "pwd", "cd", "mkdir", "rm", "cp", "mv", "touch", "grep", "head", "tail", "wc", "sort",
    "uniq", "cut", "tr", "tee", "basename", "dirname", "which", "env", "export", "true", "false", "exit", "sleep",
    "seq",
];

fn clean(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => p,
    }
}

/// The suffixes tried after a program name: on Windows each `PATHEXT` extension
/// (`.COM;.EXE;.BAT;.CMD` by default), as cmd.exe does. The bare name comes first
/// only when it already has an extension (`node.exe`); without one it is never
/// tried: Windows cannot start an extension-less file (the `npm` shell script
/// next to `npm.cmd` fails with os error 193).
pub fn program_suffixes(name: &str, pathext: Option<&str>, windows: bool) -> Vec<String> {
    if !windows {
        return vec![String::new()];
    }
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let has_ext = file.rfind('.').is_some_and(|i| i > 0 && i + 1 < file.len());
    let pathext = pathext.filter(|p| !p.trim().is_empty()).unwrap_or(".COM;.EXE;.BAT;.CMD");
    let exts = pathext.split(';').map(str::trim).filter(|e| !e.is_empty()).map(|e| e.to_lowercase());
    if has_ext { std::iter::once(String::new()).chain(exts).collect() } else { exts.collect() }
}

pub fn find_program_in(name: &str, env: &BTreeMap<String, String>, cwd: &Path) -> Option<PathBuf> {
    let pathext = env.iter().find(|(k, _)| k.eq_ignore_ascii_case("PATHEXT")).map(|(_, v)| v.as_str());
    let exts = program_suffixes(name, pathext, cfg!(windows));
    let try_path = |p: PathBuf| -> Option<PathBuf> {
        for e in &exts {
            let candidate = if e.is_empty() { p.clone() } else { PathBuf::from(format!("{}{}", p.display(), e)) };
            if runs(&candidate) {
                return Some(candidate);
            }
        }
        None
    };
    if name.contains('/') || name.contains('\\') {
        return try_path(cwd.join(name));
    }
    let path = env.iter().find(|(k, _)| k.eq_ignore_ascii_case("PATH")).map(|(_, v)| v.clone()).unwrap_or_default();
    std::env::split_paths(&path).find_map(|dir| try_path(cwd.join(dir).join(name)))
}

pub fn ok(stdout: impl Into<Vec<u8>>) -> Result<Out, String> {
    Ok(Out { code: 0, stdout: stdout.into(), stderr: Vec::new() })
}

pub fn fail(code: i32, msg: String) -> Result<Out, String> {
    Ok(Out { code, stdout: Vec::new(), stderr: format!("{}\n", msg).into_bytes() })
}

/// Concatenated contents of the operands (`-` or none: stdin).
fn inputs(files: &[String], ctx: &Ctx, stdin: &[u8], cmd: &str) -> Result<Vec<u8>, String> {
    if files.is_empty() {
        return Ok(stdin.to_vec());
    }
    let mut data = Vec::new();
    for f in files {
        if f == "-" {
            data.extend_from_slice(stdin);
        } else {
            data.extend(std::fs::read(resolve(&ctx.cwd, f)).map_err(|e| format!("{}: {}: {}", cmd, f, reason(&e)))?);
        }
    }
    Ok(data)
}

fn text_lines(data: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(data).lines().map(String::from).collect()
}

fn join_lines(lines: &[String]) -> Vec<u8> {
    let mut s = lines.join("\n");
    if !lines.is_empty() {
        s.push('\n');
    }
    s.into_bytes()
}

pub fn builtin(name: &str, args: &[String], ctx: &mut Ctx, stdin: Vec<u8>) -> Result<Out, String> {
    match name {
        "true" => ok(""),
        "false" => Ok(Out { code: 1, ..Default::default() }),
        "echo" => {
            let (newline, rest) = match args.first().map(String::as_str) {
                Some("-n") => (false, &args[1..]),
                _ => (true, args),
            };
            let mut s = rest.join(" ");
            if newline {
                s.push('\n');
            }
            ok(s)
        }
        "pwd" => ok(format!("{}\n", path_string(&ctx.cwd))),
        "cd" => {
            let target = args.first().cloned().or_else(home).unwrap_or_else(|| ".".into());
            let dir = resolve(&ctx.cwd, &target);
            if !dir.is_dir() {
                return fail(1, format!("cd: {}: No such file or directory", target));
            }
            ctx.cwd = dir.canonicalize().map(clean).unwrap_or(dir);
            ok("")
        }
        "export" => {
            for a in args {
                if let Some((k, v)) = a.split_once('=') {
                    ctx.env.insert(k.to_string(), v.to_string());
                }
            }
            ok("")
        }
        "env" => ok(ctx.env.iter().map(|(k, v)| format!("{}={}\n", k, v)).collect::<String>()),
        "exit" => {
            ctx.exited = true;
            let code = args.first().and_then(|a| a.parse().ok()).unwrap_or(ctx.last);
            Ok(Out { code, ..Default::default() })
        }
        "sleep" => {
            let words = args.first().map_or("0", String::as_str);
            let seconds = words.strip_suffix('s').unwrap_or(words).parse::<f64>().ok();
            let Some(mut left) = seconds.and_then(|s| Duration::try_from_secs_f64(s).ok()) else {
                return fail(1, format!("sleep: invalid time interval '{words}'"));
            };
            if let Some(limit) = ctx.limit {
                left = left.min(limit.saturating_duration_since(Instant::now()));
            }
            std::thread::sleep(left);
            ok("")
        }
        "seq" => {
            let Ok(nums) = args.iter().map(|a| a.parse()).collect::<Result<Vec<i64>, _>>() else {
                return fail(1, "seq: only whole numbers".into());
            };
            let (a, step, b) = match nums.as_slice() {
                [b] => (1, 1, *b),
                [a, b] => (*a, 1, *b),
                [a, s, b] => (*a, *s, *b),
                _ => return fail(1, "seq: usage: seq [first [step]] last".into()),
            };
            if step == 0 {
                return fail(1, "seq: step cannot be 0".into());
            }
            let mut out = String::new();
            let mut n = a;
            while (step > 0 && n <= b) || (step < 0 && n >= b) {
                out.push_str(&format!("{}\n", n));
                let Some(next) = n.checked_add(step).filter(|_| !ctx.late()) else { break };
                n = next;
            }
            ok(out)
        }
        "cat" => match inputs(args, ctx, &stdin, "cat") {
            Ok(d) => ok(d),
            Err(e) => fail(1, e),
        },
        "ls" => {
            let f = flags(name, args, "", "aA1l")?;
            let all = f.set.contains(&'a') || f.set.contains(&'A');
            let long = f.set.contains(&'l');
            let targets = if f.rest.is_empty() { vec![".".to_string()] } else { f.rest.clone() };
            let mut out = String::new();
            let mut code = 0;
            let mut errs = String::new();
            for (n, t) in targets.iter().enumerate() {
                let p = resolve(&ctx.cwd, t);
                let line = |name: &str, path: &Path| -> String {
                    if long {
                        let md = std::fs::metadata(path).ok();
                        let kind = if path.is_dir() { "d" } else { "-" };
                        format!("{} {:>10} {}\n", kind, md.map(|m| m.len()).unwrap_or(0), name)
                    } else {
                        format!("{}\n", name)
                    }
                };
                if p.is_dir() {
                    if targets.len() > 1 {
                        out.push_str(&format!("{}{}:\n", if n > 0 { "\n" } else { "" }, t));
                    }
                    let mut names: Vec<(String, PathBuf)> = std::fs::read_dir(&p)
                        .map(|rd| rd.flatten().map(|e| (e.file_name().to_string_lossy().to_string(), e.path())).collect())
                        .unwrap_or_default();
                    names.sort();
                    for (name, path) in names {
                        if all || !name.starts_with('.') {
                            out.push_str(&line(&name, &path));
                        }
                    }
                } else if p.exists() {
                    out.push_str(&line(t, &p));
                } else {
                    code = 2;
                    errs.push_str(&format!("ls: cannot access '{}': No such file or directory\n", t));
                }
            }
            Ok(Out { code, stdout: out.into_bytes(), stderr: errs.into_bytes() })
        }
        "mkdir" => {
            let f = flags(name, args, "", "p")?;
            for d in &f.rest {
                let p = resolve(&ctx.cwd, d);
                let r = if f.set.contains(&'p') { std::fs::create_dir_all(&p) } else { std::fs::create_dir(&p) };
                if let Err(e) = r {
                    if !(f.set.contains(&'p') && p.is_dir()) {
                        return fail(1, format!("mkdir: cannot create directory '{}': {}", d, reason(&e)));
                    }
                }
            }
            ok("")
        }
        "touch" => {
            for t in args {
                let p = resolve(&ctx.cwd, t);
                let now = std::time::SystemTime::now();
                let r = std::fs::OpenOptions::new().create(true).append(true).open(&p).and_then(|f| f.set_modified(now));
                if let Err(e) = r {
                    return fail(1, format!("touch: {}: {}", t, reason(&e)));
                }
            }
            ok("")
        }
        "rm" => remove(&flags(name, args, "", "rRf")?, ctx),
        "cp" | "mv" => {
            let f = flags(name, args, "", "rRf")?;
            if f.rest.len() < 2 {
                return fail(1, format!("{}: missing destination", name));
            }
            let (srcs, dst) = f.rest.split_at(f.rest.len() - 1);
            let dst_path = resolve(&ctx.cwd, &dst[0]);
            if srcs.len() > 1 && !dst_path.is_dir() {
                return fail(1, format!("{}: target '{}' is not a directory", name, dst[0]));
            }
            for s in srcs {
                let sp = resolve(&ctx.cwd, s);
                let target = if dst_path.is_dir() {
                    dst_path.join(sp.file_name().unwrap_or_default())
                } else {
                    dst_path.clone()
                };
                if let (Ok(from), Ok(to)) = (sp.canonicalize(), target.canonicalize()) {
                    if from == to {
                        return fail(1, format!("{name}: '{s}' and '{}' are the same", dst[0]));
                    }
                }
                if sp.is_dir() && inside(&target, &sp) {
                    return fail(1, format!("{name}: '{s}' cannot go inside itself"));
                }
                let r = if name == "mv" {
                    move_to(&sp, &target)
                } else if sp.is_dir() {
                    if !(f.set.contains(&'r') || f.set.contains(&'R')) {
                        return fail(1, format!("cp: -r not specified; omitting directory '{}'", s));
                    }
                    copy_all(&sp, &target)
                } else {
                    std::fs::copy(&sp, &target).map(|_| ())
                };
                if let Err(e) = r {
                    return fail(1, format!("{}: '{}': {}", name, s, reason(&e)));
                }
            }
            ok("")
        }
        "grep" => {
            let f = flags(name, args, "e", "ivnclqFEw")?;
            let mut rest = f.rest.clone();
            let pattern = match f.values.get(&'e') {
                Some(p) => p.clone(),
                None if !rest.is_empty() => rest.remove(0),
                None => return fail(2, "grep: usage: grep [-ivnclFE] pattern [file...]".into()),
            };
            let pat = if f.set.contains(&'F') { regex::escape_text(&pattern) } else { pattern.clone() };
            let pat = if f.set.contains(&'w') { format!(r"\b(?:{})\b", pat) } else { pat };
            let pat = if f.set.contains(&'i') { format!("(?i){pat}") } else { pat };
            let mut re = match regex::Matcher::new(&pat) {
                Ok(r) => r,
                Err(e) => return fail(2, format!("grep: {e}")),
            };
            let invert = f.set.contains(&'v');
            let many = rest.len() > 1;
            let mut out = String::new();
            let mut total = 0;
            let sources: Vec<(String, Result<Vec<u8>, String>)> = if rest.is_empty() {
                vec![(String::new(), Ok(stdin.clone()))]
            } else {
                rest.iter().map(|r| (r.clone(), inputs(std::slice::from_ref(r), ctx, &stdin, "grep"))).collect()
            };
            let mut errs = String::new();
            for (fname, data) in sources {
                let data = match data {
                    Ok(d) => d,
                    Err(e) => {
                        errs.push_str(&format!("{}\n", e));
                        continue;
                    }
                };
                let mut count = 0;
                for (n, line) in text_lines(&data).iter().enumerate() {
                    if re.is_match(line) != invert {
                        count += 1;
                        if !f.set.contains(&'c') && !f.set.contains(&'l') && !f.set.contains(&'q') {
                            let prefix = if many { format!("{}:", fname) } else { String::new() };
                            let num = if f.set.contains(&'n') { format!("{}:", n + 1) } else { String::new() };
                            out.push_str(&format!("{}{}{}\n", prefix, num, line));
                        }
                    }
                }
                if f.set.contains(&'c') {
                    out.push_str(&if many { format!("{}:{}\n", fname, count) } else { format!("{}\n", count) });
                } else if f.set.contains(&'l') && count > 0 {
                    out.push_str(&format!("{}\n", if fname.is_empty() { "(standard input)" } else { &fname }));
                }
                total += count;
            }
            let code = if !errs.is_empty() { 2 } else if total > 0 { 0 } else { 1 };
            Ok(Out { code, stdout: out.into_bytes(), stderr: errs.into_bytes() })
        }
        "head" | "tail" => {
            let f = flags(name, args, "nc", "")?;
            if let Some(v) = f.values.values().find(|v| v.trim_start_matches('+').parse::<usize>().is_err()) {
                return fail(1, format!("{name}: '{v}' is not a number"));
            }
            let n: usize = f.values.get(&'n').and_then(|v| v.trim_start_matches('+').parse().ok()).unwrap_or(10);
            let data = match inputs(&f.rest, ctx, &stdin, name) {
                Ok(d) => d,
                Err(e) => return fail(1, e),
            };
            if let Some(c) = f.values.get(&'c').and_then(|v| v.parse::<usize>().ok()) {
                let d = if name == "head" { data[..c.min(data.len())].to_vec() } else { data[data.len().saturating_sub(c)..].to_vec() };
                return ok(d);
            }
            let lines = text_lines(&data);
            let pick: Vec<String> = if name == "head" {
                lines.into_iter().take(n).collect()
            } else if f.values.get(&'n').is_some_and(|v| v.starts_with('+')) {
                lines.into_iter().skip(n.saturating_sub(1)).collect()
            } else {
                let skip = lines.len().saturating_sub(n);
                lines.into_iter().skip(skip).collect()
            };
            ok(join_lines(&pick))
        }
        "wc" => {
            let f = flags(name, args, "", "lwcm")?;
            let data = match inputs(&f.rest, ctx, &stdin, "wc") {
                Ok(d) => d,
                Err(e) => return fail(1, e),
            };
            let s = String::from_utf8_lossy(&data);
            let (l, w, c) = (s.matches('\n').count(), s.split_whitespace().count(), data.len());
            let only: Vec<usize> = [('l', l), ('w', w), ('c', c), ('m', s.chars().count())]
                .iter()
                .filter(|(k, _)| f.set.contains(k))
                .map(|(_, v)| *v)
                .collect();
            let nums = if only.is_empty() { vec![l, w, c] } else { only };
            ok(format!("{}\n", nums.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" ")))
        }
        "sort" => {
            let f = flags(name, args, "tk", "nfru")?;
            let data = match inputs(&f.rest, ctx, &stdin, "sort") {
                Ok(d) => d,
                Err(e) => return fail(1, e),
            };
            let mut lines = text_lines(&data);
            let key = |l: &String| -> String {
                match f.values.get(&'k').and_then(|k| k.split(',').next()?.parse::<usize>().ok()) {
                    Some(k) => {
                        let fields: Vec<&str> = match f.values.get(&'t') {
                            Some(t) => l.split(t.as_str()).collect(),
                            None => l.split_whitespace().collect(),
                        };
                        fields.get(k.saturating_sub(1)).map(|s| s.to_string()).unwrap_or_default()
                    }
                    None => l.clone(),
                }
            };
            if f.set.contains(&'n') {
                let num = |l: &String| key(l).trim().parse::<f64>().unwrap_or(0.0);
                lines.sort_by(|a, b| num(a).partial_cmp(&num(b)).unwrap_or(std::cmp::Ordering::Equal));
            } else if f.set.contains(&'f') {
                lines.sort_by_key(|l| key(l).to_lowercase());
            } else {
                lines.sort_by_key(|l| key(l));
            }
            if f.set.contains(&'r') {
                lines.reverse();
            }
            if f.set.contains(&'u') {
                lines.dedup();
            }
            ok(join_lines(&lines))
        }
        "uniq" => {
            let f = flags(name, args, "", "cdu")?;
            let data = match inputs(&f.rest, ctx, &stdin, "uniq") {
                Ok(d) => d,
                Err(e) => return fail(1, e),
            };
            let mut groups: Vec<(String, usize)> = Vec::new();
            for l in text_lines(&data) {
                match groups.last_mut() {
                    Some((last, n)) if *last == l => *n += 1,
                    _ => groups.push((l, 1)),
                }
            }
            let out: Vec<String> = groups
                .into_iter()
                .filter(|(_, n)| !(f.set.contains(&'d') && *n < 2) && !(f.set.contains(&'u') && *n > 1))
                .map(|(l, n)| if f.set.contains(&'c') { format!("{:>7} {}", n, l) } else { l })
                .collect();
            ok(join_lines(&out))
        }
        "cut" => {
            let f = flags(name, args, "dfc", "")?;
            let data = match inputs(&f.rest, ctx, &stdin, "cut") {
                Ok(d) => d,
                Err(e) => return fail(1, e),
            };
            let delim = f.values.get(&'d').cloned().unwrap_or_else(|| "\t".into());
            let spec = match f.values.get(&'f').or_else(|| f.values.get(&'c')) {
                Some(s) => s.clone(),
                None => return fail(1, "cut: you must specify a list of fields (-f) or characters (-c)".into()),
            };
            let wanted = |i: usize| -> bool {
                spec.split(',').any(|r| match r.split_once('-') {
                    Some((a, b)) => i >= a.parse().unwrap_or(1) && (b.is_empty() || i <= b.parse().unwrap_or(usize::MAX)),
                    None => r.parse() == Ok(i),
                })
            };
            let by_char = f.values.contains_key(&'c');
            let out: Vec<String> = text_lines(&data)
                .iter()
                .map(|l| {
                    if by_char {
                        l.chars().enumerate().filter(|(i, _)| wanted(i + 1)).map(|(_, c)| c).collect()
                    } else if !l.contains(delim.as_str()) {
                        l.clone()
                    } else {
                        l.split(delim.as_str())
                            .enumerate()
                            .filter(|(i, _)| wanted(i + 1))
                            .map(|(_, s)| s)
                            .collect::<Vec<_>>()
                            .join(&delim)
                    }
                })
                .collect();
            ok(join_lines(&out))
        }
        "tr" => {
            let f = flags(name, args, "", "d")?;
            let s = String::from_utf8_lossy(&stdin).to_string();
            let set = |s: &str| -> Vec<char> {
                match s {
                    "[:lower:]" => ('a'..='z').collect(),
                    "[:upper:]" => ('A'..='Z').collect(),
                    "[:digit:]" => ('0'..='9').collect(),
                    "[:space:]" => vec![' ', '\t', '\n', '\r'],
                    _ => {
                        let c: Vec<char> = s.chars().collect();
                        let mut out = Vec::new();
                        let mut i = 0;
                        while i < c.len() {
                            if i + 2 < c.len() && c[i + 1] == '-' {
                                out.extend(c[i]..=c[i + 2]);
                                i += 3;
                            } else {
                                out.push(match (c[i], c.get(i + 1)) {
                                    ('\\', Some('n')) => {
                                        i += 1;
                                        '\n'
                                    }
                                    ('\\', Some('t')) => {
                                        i += 1;
                                        '\t'
                                    }
                                    (ch, _) => ch,
                                });
                                i += 1;
                            }
                        }
                        out
                    }
                }
            };
            let a = set(f.rest.first().map(String::as_str).unwrap_or(""));
            if f.set.contains(&'d') {
                return ok(s.chars().filter(|c| !a.contains(c)).collect::<String>());
            }
            let b = set(f.rest.get(1).map(String::as_str).unwrap_or(""));
            if b.is_empty() {
                return fail(1, "tr: missing second set".into());
            }
            ok(s.chars()
                .map(|c| a.iter().position(|x| *x == c).map(|i| b[i.min(b.len() - 1)]).unwrap_or(c))
                .collect::<String>())
        }
        "tee" => {
            let f = flags(name, args, "", "a")?;
            for t in &f.rest {
                let p = resolve(&ctx.cwd, t);
                let r = std::fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .append(f.set.contains(&'a'))
                    .truncate(!f.set.contains(&'a'))
                    .open(&p)
                    .and_then(|mut file| file.write_all(&stdin));
                if let Err(e) = r {
                    return fail(1, format!("tee: {}: {}", t, reason(&e)));
                }
            }
            ok(stdin)
        }
        "basename" => {
            let Some(p) = args.first() else { return fail(1, "basename: missing operand".into()) };
            let base = p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("").to_string();
            let base = match args.get(1) {
                Some(suffix) if base.ends_with(suffix.as_str()) && base != *suffix => base[..base.len() - suffix.len()].to_string(),
                _ => base,
            };
            ok(format!("{}\n", base))
        }
        "dirname" => {
            let Some(p) = args.first() else { return fail(1, "dirname: missing operand".into()) };
            let t = p.trim_end_matches(['/', '\\']);
            let d = match t.rfind(['/', '\\']) {
                Some(0) => "/".to_string(),
                Some(i) => t[..i].to_string(),
                None => ".".to_string(),
            };
            ok(format!("{}\n", d))
        }
        "which" => {
            let mut out = String::new();
            let mut code = 0;
            for a in args {
                if BUILTINS.contains(&a.as_str()) && ctx.native {
                    out.push_str(&format!("{}: shell built-in command\n", a));
                } else if let Some(p) = find_program_in(a, &ctx.env, &ctx.cwd) {
                    out.push_str(&format!("{}\n", path_string(&p)));
                } else {
                    code = 1;
                }
            }
            Ok(Out { code, stdout: out.into_bytes(), stderr: Vec::new() })
        }
        _ => unreachable!(),
    }
}

