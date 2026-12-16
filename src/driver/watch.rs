//! `--watch`: runs again when a file of the project changes. The program runs in another `fogu`, so that nothing
//! of it stays: each time it begins as new.

use super::{packages, project};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant, SystemTime};

/// For the `fogu` that runs the program: who started it.
const PARENT: &str = "FOGU_WATCHED_BY";
/// For a program to end when it is asked, as a server that finishes its answers.
const PATIENCE: Duration = Duration::from_secs(3);

type Files = BTreeMap<PathBuf, (Option<SystemTime>, u64)>;

/// `.fg`, `fogu.json` and `.env`, without hidden folders nor those of what is generated.
fn look(folder: &Path, out: &mut Files) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if !name.starts_with('.') && !["build", "dist", packages::MODULES, "node_modules", "target"].contains(&&*name) {
                look(&entry.path(), out);
            }
        } else if name.ends_with(".fg") || name == project::MANIFEST || name == ".env" {
            if let Ok(m) = std::fs::metadata(entry.path()) {
                out.insert(entry.path(), (m.modified().ok(), m.len()));
            }
        }
    }
}

fn files(folder: &Path) -> Files {
    let mut all = Files::new();
    look(folder, &mut all);
    all
}

fn changed<'a>(before: &'a Files, now: &'a Files) -> Option<&'a PathBuf> {
    let new = now.iter().find(|(path, state)| before.get(*path) != Some(*state));
    new.map(|(path, _)| path).or_else(|| before.keys().find(|path| !now.contains_key(*path)))
}

#[cfg(unix)]
extern "C" {
    fn kill(process: i32, signal: i32) -> i32;
}
#[cfg(unix)]
const SIGTERM: i32 = 15;

fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        // it is still ours, so the number is of no other process
        unsafe { kill(child.id() as i32, SIGTERM) };
        let start = Instant::now();
        while start.elapsed() < PATIENCE {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Runs `fogu` with these arguments, again and again. `checks`: it ends by itself, and is left to end.
pub fn run(args: &[String], folder: &Path, checks: bool) -> Result<u8, String> {
    let fogu = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = project::root_of(folder).unwrap_or(folder.to_path_buf());
    let mut before = files(&root);
    loop {
        let mut command = Command::new(&fogu);
        let mut child = command.args(args).env(PARENT, std::process::id().to_string()).spawn().map_err(|e| format!("could not start: {e}"))?;
        let mut ended = false;
        let now = 'wait: loop {
            if !ended {
                if let Ok(Some(status)) = child.try_wait() {
                    ended = true;
                    let how = status.code().map_or("stopped by the system".to_string(), |c| format!("exit code {c}"));
                    eprintln!("fogu: it ended ({how}); waiting for a change");
                }
            }
            let start = Instant::now();
            let mut now = files(&root);
            let pause = Duration::from_millis(200).max(start.elapsed() * 10);
            if changed(&before, &now).is_none() || (checks && !ended) {
                std::thread::sleep(pause);
                continue;
            }
            // an editor may write several files, or one in two times
            loop {
                std::thread::sleep(Duration::from_millis(50));
                let later = files(&root);
                if changed(&now, &later).is_none() {
                    break 'wait now;
                }
                now = later;
            }
        };
        let path = changed(&before, &now).map(|p| p.strip_prefix(&root).unwrap_or(p).display().to_string());
        if !ended {
            stop(&mut child);
        }
        eprintln!("fogu: {} changed, running again", path.unwrap_or_default());
        before = now;
    }
}

/// In the `fogu` that `run` started: without the first one, it would go on alone, for example with a port open.
pub fn follow_parent() {
    let Some(parent) = std::env::var_os(PARENT) else { return };
    // the program does not see it
    std::env::remove_var(PARENT);
    #[cfg(unix)]
    if let Some(parent) = parent.to_str().and_then(|p| p.parse::<u32>().ok()) {
        std::thread::spawn(move || {
            while std::os::unix::process::parent_id() == parent {
                std::thread::sleep(Duration::from_millis(300));
            }
            unsafe { kill(std::process::id() as i32, SIGTERM) };
            std::thread::sleep(PATIENCE);
            std::process::exit(1);
        });
    }
    #[cfg(not(unix))]
    let _ = parent;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_watched() {
        let dir = std::env::temp_dir().join(format!("fogu-watch-{}", std::process::id()));
        for folder in ["src", "build", ".git", "node_modules/a"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
            std::fs::write(dir.join(folder).join("a.fg"), "").unwrap();
        }
        std::fs::write(dir.join(".env"), "A=1").unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        let before = files(&dir);
        assert_eq!(before.keys().cloned().collect::<Vec<_>>(), [dir.join(".env"), dir.join("src/a.fg")]);
        assert_eq!(changed(&before, &files(&dir)), None);
        std::fs::write(dir.join("src/a.fg"), "x").unwrap();
        let after = files(&dir);
        assert_eq!(changed(&before, &after), Some(&dir.join("src/a.fg")));
        std::fs::remove_file(dir.join(".env")).unwrap();
        assert_eq!(changed(&after, &files(&dir)), Some(&dir.join(".env")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
