//! `fogu fmt`: gives the files the usual layout (`frontend::format`).

use super::{project, tests::collect};
use crate::frontend::format::format;
use std::io::Read;
use std::path::PathBuf;

const USAGE: &str = "usage: fogu fmt [file or folder]... [--check]\n       fogu fmt --stdin [file]";

/// Whether everything was fine: with `--check`, that no file would change.
pub fn run(args: &[String]) -> Result<bool, String> {
    let (mut check, mut stdin) = (false, false);
    let mut paths = Vec::new();
    for a in args {
        match a.as_str() {
            "--check" => check = true,
            "--stdin" => stdin = true,
            a if a.starts_with('-') => return Err(format!("unknown option '{a}'\n{USAGE}")),
            path => paths.push(PathBuf::from(path)),
        }
    }
    if stdin {
        if check || paths.len() > 1 {
            return Err(USAGE.into());
        }
        // for editors: the text comes in and goes out, and nothing is written; the file is only a name
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text).map_err(|e| format!("cannot read the text: {e}"))?;
        let name = paths.first().map_or("<stdin>".into(), |p| p.display().to_string());
        return match format(&text) {
            Ok(out) => {
                print!("{out}");
                Ok(true)
            }
            Err(e) => {
                eprint!("{}", e.render(&name, &text));
                Ok(false)
            }
        };
    }
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    if paths.is_empty() {
        paths.push(project::find(&here)?.map_or(here.clone(), |p| p.root));
    }
    let mut files = Vec::new();
    for path in &paths {
        if path.is_dir() {
            collect(path, ".fg", &mut files)?;
        } else if path.is_file() {
            files.push(path.clone());
        } else {
            return Err(format!("{}: there is no such file or folder", path.display()));
        }
    }
    if files.is_empty() {
        return Err("no .fg files".into());
    }
    let (mut changed, mut failed) = (0, 0);
    let total = files.len();
    for file in files {
        let name = file.strip_prefix(&here).unwrap_or(&file).display().to_string();
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{name}: {e}"))?;
        match format(&text) {
            Ok(out) if out == text => {}
            Ok(out) => {
                if !check {
                    super::replace_file(&file, out.as_bytes()).map_err(|e| format!("{name}: {e}"))?;
                }
                println!("{name}");
                changed += 1;
            }
            Err(e) => {
                eprint!("{}", e.render(&name, &text));
                failed += 1;
            }
        }
    }
    let what = if check { "would change" } else { "changed" };
    let left = if failed > 0 { format!(", {failed} with errors, left as they are") } else { String::new() };
    println!("{changed} of {total} file(s) {what}{left}");
    Ok(failed == 0 && !(check && changed > 0))
}
