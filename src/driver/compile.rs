//! `fogu --compile`, also `fogu build --compile` as in Fogu 0.8: the executable to distribute, in `dist/`, for this
//! system or for others. It has everything inside: on Linux, also the C library.

use super::project::{self, Project};
use super::service::Service;
use super::target::{self, System, Target, TARGETS};
use super::{build_executable_for, prebuilt, run_passes, toolchain, Passes};
use crate::frontend::modules::Start;
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: fogu --compile [file or folder] [-o <folder>] [--target <system>[,<system>]... | all] [-O0 to -O3]
       [--service] [--service-name <name>] [--display-name <name>] [--description <text>] [--start-type auto|manual|delayed]";

struct Options {
    input: Option<PathBuf>,
    folder: PathBuf,
    targets: Vec<&'static Target>,
    /// `--target all`: those that this machine cannot link are left out.
    all: bool,
    opt: u8,
    service: bool,
    /// The keys of `service` that the command line has.
    settings: Vec<(&'static str, String)>,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options { input: None, folder: PathBuf::from("dist"), targets: Vec::new(), all: false, opt: 2, service: false, settings: Vec::new() };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("`{a}` needs a value\n{USAGE}"));
        match a.as_str() {
            // `--build`, `--minimal` and `--full` chose between the runtimes of 0.8: here only what is used goes in
            "--compile" | "--build" | "--minimal" | "--full" => {}
            "-o" | "--outdir" => o.folder = PathBuf::from(value()?),
            "-O0" | "-O1" | "-O2" | "-O3" => o.opt = a.as_bytes()[2] - b'0',
            "--target" => {
                for name in value()?.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                    match name {
                        "all" => o.all = true,
                        "native" | "host" => o.targets.extend(target::own()),
                        name => o.targets.push(target::parse(name)?),
                    }
                }
            }
            "--service" => o.service = true,
            "--service-name" => o.settings.push(("name", value()?)),
            "--display-name" => o.settings.push(("displayName", value()?)),
            "--description" => o.settings.push(("description", value()?)),
            "--start-type" => o.settings.push(("startType", value()?)),
            "--embed" => return Err(EMBED.into()),
            a if a.starts_with('-') => return Err(format!("unknown option `{a}`\n{USAGE}")),
            a if o.input.is_none() => o.input = Some(PathBuf::from(a)),
            a => return Err(format!("unexpected argument `{a}`\n{USAGE}")),
        }
    }
    if o.all {
        o.targets = TARGETS.iter().filter(|t| t.is_static || t.system != System::Linux).collect();
    }
    let mut seen = Vec::new();
    o.targets.retain(|t| !seen.contains(&t.name) && { seen.push(t.name); true });
    Ok(o)
}

const EMBED: &str = "files inside the executable (`embed`) do not exist yet in this version: distribute them next to it";

/// The file where the program starts, and the project that names the executable.
fn program(input: Option<&Path>) -> Result<(PathBuf, Option<Project>), String> {
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    if let Some(file) = input.filter(|i| !i.is_dir()) {
        return Ok((file.to_path_buf(), project::find(&here)?));
    }
    let project = match input {
        Some(folder) => project::read(&here.join(folder))?.ok_or_else(|| format!("'{}' is not a project (no {})", folder.display(), project::MANIFEST))?,
        None => project::find(&here)?.ok_or_else(|| format!("missing input file, and this is not a project (no {})\n{USAGE}", project::MANIFEST))?,
    };
    if project.is_library() {
        return Err(format!("'{}' is a library: it has nothing to run", project.name));
    }
    // shorter paths in the messages
    Ok((project.entry.strip_prefix(&here).unwrap_or(&project.entry).to_path_buf(), Some(project)))
}

/// Is there what it takes to link for this target?
fn can_link(target: &'static Target) -> Result<(), String> {
    // the library with TLS is there for every target
    prebuilt::files(toolchain::find_for(Some(target))?.prebuilt(), true).map(drop)
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let options = parse(args)?;
    let (input, project) = program(options.input.as_deref())?;
    if project.as_ref().is_some_and(|p| p.embed) {
        return Err(EMBED.into());
    }
    let name = project.as_ref().map_or_else(|| input.file_stem().unwrap_or_default().to_string_lossy().into_owned(), |p| p.name.clone());
    let service = project.as_ref().map(|p| &p.service).map_or(Ok(None), |json| Service::read(json, &name)).map_err(|e| format!("{}: {e}", project::MANIFEST))?;
    let wanted = options.service || !options.settings.is_empty();
    let mut service = service.or_else(|| wanted.then(|| Service::read(&super::json::Json::Bool(true), &name).ok().flatten()).flatten());
    if let Some(service) = &mut service {
        options.settings.iter().try_for_each(|(key, text)| service.set(key, text))?;
    }

    let file = input.display().to_string();
    let source = std::fs::read_to_string(&input).map_err(|e| format!("{file}: {e}"))?;
    let (mut module, _) = crate::frontend::compile_file(&source, &file, Start::Main)?;
    let passes = Passes { opt: true, ssa: true, gvn: false, sccp: false };
    run_passes(&mut module, &passes)?;
    super::check_once(&mut module, &passes, options.opt)?;
    std::fs::create_dir_all(&options.folder).map_err(|e| format!("{}: {e}", options.folder.display()))?;

    // (what to compile for, the name of the executable)
    let mut plan: Vec<(Option<&'static Target>, String)> = Vec::new();
    for target in &options.targets {
        if let Some(why) = options.all.then(|| can_link(target).err()).flatten() {
            eprintln!("warning: {} was left out: {why}", target.platform());
            continue;
        }
        plan.push((Some(target), format!("{name}-{}", target.platform())));
    }
    if options.targets.is_empty() {
        let own = target::own().filter(|t| t.is_static);
        let why = own.and_then(|t| can_link(t).err());
        if let Some(why) = &why {
            eprintln!("note: the executable needs the C library of this system ({why})");
        }
        plan.push((own.filter(|_| why.is_none()), name.clone()));
    }
    if plan.is_empty() {
        return Err("there is no target that this machine can compile for".into());
    }
    for (target, name) in plan {
        // the name may have a dot, as `app-1.2`
        let windows = target.map_or(target::host(), |t| t.system) == System::Windows;
        let out = options.folder.join(if windows { format!("{name}.exe") } else { name });
        super::app::note_if_ignored(project.as_ref(), target.map_or(target::host(), |t| t.system));
        build_executable_for(&module, options.opt, target, Some(&input), &out)?;
        let size = std::fs::metadata(&out).map_err(|e| format!("{}: {e}", out.display()))?.len();
        println!("built {} ({})", out.display(), in_words(size));
        let Some(service) = &service else { continue };
        if target.map_or(target::host(), |t| t.system) != System::Linux {
            eprintln!("warning: \"service\" only has an effect for Linux: {} is the program, without the commands to install it", out.display());
            continue;
        }
        let unit = options.folder.join(format!("{}.service", service.name));
        let file = out.file_name().unwrap_or_default().to_string_lossy();
        std::fs::write(&unit, service.unit(&file)).map_err(|e| format!("{}: {e}", unit.display()))?;
        println!("wrote {}", unit.display());
    }
    Ok(0)
}

fn in_words(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} kB", bytes.div_ceil(1000)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// `fogu build --targets`
pub fn targets() {
    for t in &TARGETS {
        let state = if t.is_host() { "this machine" } else if can_link(t).is_ok() { "ready" } else { "no C compiler: install zig" };
        println!("{:<16} {:<32} {state}", t.platform(), t.name);
        if let Some(others) = t.others() {
            println!("{:<16} also: {others}", "");
        }
    }
}
