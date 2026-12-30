//! `app` in `fogu.json`: the icon and the name that an executable shows. Only a Windows executable has a place
//! for them (its resources); a Mach-O or ELF executable has none, and its output does not change.
//!
//! Every Windows executable gets the icon of Fogu, unless its project gives another one or `"icon": false`.

use super::project::{self, IconSetting, Project, MANIFEST};
use super::resources::{Icon, Machine, Resources, Version, MAX_FILE};
use super::target::System;
use super::toolchain::Toolchain;
use std::path::{Path, PathBuf};

/// The default icon, inside the compiler: no file is needed where it runs.
pub static DEFAULT_ICON: &[u8] = include_bytes!("../../assets/branding/fogu/application/fogu-app.ico");
/// The sizes of it that go into the programs. The 64 and 128 of the file would add about 9 kB to each one, and
/// Windows makes them from the 256; 24 is the small icon at 150 %.
const DEFAULT_SIZES: [u32; 5] = [16, 24, 32, 48, 256];

/// The default icon as the programs have it.
pub fn default_icon() -> Result<Icon, String> {
    let mut icon = Icon::read(DEFAULT_ICON).map_err(|e| format!("internal compiler error: the default icon: {e}"))?;
    icon.images.retain(|i| DEFAULT_SIZES.contains(&i.side));
    Ok(icon)
}

/// The project of the file that is compiled.
pub(super) fn project_of(input: Option<&Path>) -> Result<Option<Project>, String> {
    let Some(input) = input else { return Ok(None) };
    let Ok(input) = super::canonicalize(input) else { return Ok(None) };
    project::find(input.parent().unwrap_or(&input))
}

/// What the executable `out` gets. The icon of the project is read and checked for every system, so that a
/// mistake shows up on the machine where it is made.
pub(super) fn resources(project: Option<&Project>, out: &Path) -> Result<Resources, String> {
    let setting = project.map_or(&IconSetting::Default, |p| &p.app.icon);
    let icon = match setting {
        IconSetting::Default => Some(default_icon()?),
        IconSetting::Off => None,
        IconSetting::File(file) => {
            let project = project.expect("a file comes from a project");
            let error = |e: String| format!("{}: \"app\": \"icon\": {file}: {e}", project.root.join(MANIFEST).display());
            Some(Icon::read(&read_icon(&project.root, file).map_err(error)?).map_err(error)?)
        }
    };
    let version = match project {
        Some(p) if p.app.name.is_some() => {
            let file = out.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let version = Version { title: p.app.name.clone().unwrap_or_default(), name: p.name.clone(), file, version: p.version.clone() };
            // checked now, before anything is compiled
            version.numbers().map_err(|e| format!("{}: \"version\": {e}", p.root.join(MANIFEST).display()))?;
            Some(version)
        }
        _ => None,
    };
    Ok(Resources { icon, version })
}

/// The file of `icon`, inside the project: a path relative to it that does not leave it, also through a link.
/// Only a regular file, and never more than `MAX_FILE` bytes, is read.
fn read_icon(root: &Path, file: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let outside = "the icon is a path relative to fogu.json, inside the project";
    let relative = Path::new(file);
    if relative.has_root() || relative.is_absolute() || relative.components().any(|c| matches!(c, std::path::Component::Prefix(_))) {
        return Err(outside.into());
    }
    let root = super::canonicalize(root).map_err(|e| e.to_string())?;
    let path = super::canonicalize(&root.join(relative)).map_err(|e| e.to_string())?;
    if !path.starts_with(&root) {
        return Err(format!("{outside}, and this one is in {}", path.display()));
    }
    let metadata = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if !metadata.is_file() {
        return Err("not a file".into());
    }
    let too_big = |n: u64| format!("the file has {n} bytes: an icon has at most {MAX_FILE} (1 MiB)");
    if metadata.len() > MAX_FILE as u64 {
        return Err(too_big(metadata.len()));
    }
    // it may grow after the question
    let mut bytes = Vec::new();
    std::fs::File::open(&path).and_then(|f| f.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes)).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_FILE {
        return Err(too_big(bytes.len() as u64));
    }
    Ok(bytes)
}

/// The file with the resources, next to `out`, in the form that its linker takes; `None` when the system has
/// no resources or there are none.
pub(super) fn file(resources: &Resources, system: System, arch: &str, compiler: &Toolchain, out: &Path) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    if system != System::Windows || resources.is_empty() {
        return Ok(None);
    }
    // Microsoft's linker converts a `.res` file itself; those of MinGW and zig take the object that `windres` makes
    if compiler.triple.is_some_and(|t| t.ends_with("msvc")) {
        return Ok(Some((out.with_extension("res"), resources.res()?)));
    }
    let machine = Machine::from_arch(arch).ok_or(format!("no Windows resources for the processor `{arch}`"))?;
    Ok(Some((out.with_extension("rsrc.o"), resources.object(machine)?)))
}

/// `fogu build` and `fogu --compile` for macOS or Linux, in a project that chose an icon: it is left out.
pub(super) fn note_if_ignored(project: Option<&Project>, system: System) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SAID: AtomicBool = AtomicBool::new(false);
    let Some(project) = project.filter(|p| matches!(p.app.icon, IconSetting::File(_)) || p.app.name.is_some()) else { return };
    if system == System::Windows || SAID.swap(true, Ordering::Relaxed) {
        return;
    }
    let what = if matches!(project.app.icon, IconSetting::File(_)) { "the icon" } else { "the name" };
    let system = match system {
        System::MacOs => "a macOS executable",
        System::Wasi => "a WebAssembly module",
        _ => "a Linux executable",
    };
    eprintln!("note: {what} of \"app\" only goes into Windows executables: {system} has no place for it (see \"app\" in docs/PACKAGES.md)");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::project::App;

    fn project(root: &Path, app: App) -> Project {
        Project { root: root.to_path_buf(), name: "hello".into(), version: "1.2.0".into(), app, ..Project::default() }
    }

    #[test]
    fn chooses_the_icon() {
        let out = Path::new("dist/hello.exe");
        let default = default_icon().unwrap();
        assert_eq!(default.images.iter().map(|i| i.side).collect::<Vec<_>>(), DEFAULT_SIZES);
        // a file without a project, and a project without `app`
        assert_eq!(resources(None, out).unwrap(), Resources { icon: Some(default.clone()), version: None });
        let dir = std::env::temp_dir().join(format!("fogu-app-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        assert_eq!(resources(Some(&project(&dir, App::default())), out).unwrap().icon, Some(default));
        let off = App { name: None, icon: IconSetting::Off };
        assert!(resources(Some(&project(&dir, off)), out).unwrap().is_empty());

        // its own, and its name
        let png = crate::driver::resources::png_for_tests(256, 256, 8, 6);
        std::fs::write(dir.join("assets/icon.png"), &png).unwrap();
        let own = App { name: Some("Hello App".into()), icon: IconSetting::File("assets/icon.png".into()) };
        let r = resources(Some(&project(&dir, own)), out).unwrap();
        assert_eq!(r.icon.unwrap().images[0].data, png);
        assert_eq!(r.version, Some(Version { title: "Hello App".into(), name: "hello".into(), file: "hello.exe".into(), version: "1.2.0".into() }));

        // the mistakes say where they are
        std::fs::write(dir.join("assets/small.png"), crate::driver::resources::png_for_tests(64, 64, 8, 6)).unwrap();
        std::fs::write(dir.join("assets/icon.gif"), b"GIF89a").unwrap();
        std::fs::write(dir.join("assets/big.ico"), vec![0; MAX_FILE + 1]).unwrap();
        std::fs::create_dir_all(dir.join("assets/folder.png")).unwrap();
        // outside the project: next to it, and through links
        let outside = dir.with_extension("outside.png");
        std::fs::write(&outside, &png).unwrap();
        #[cfg(unix)]
        {
            let _ = std::os::unix::fs::symlink(&outside, dir.join("assets/link.png"));
            let _ = std::os::unix::fs::symlink("/dev/zero", dir.join("assets/zero.png"));
            let _ = std::os::unix::fs::symlink("../assets", dir.join("assets/inside"));
        }
        let absolute = outside.display().to_string();
        let mut cases = vec![
            ("assets/missing.png", "\"app\": \"icon\": assets/missing.png: "),
            ("assets/small.png", "64 x 64: too small"),
            ("assets/icon.gif", "not a PNG nor an ICO file"),
            ("assets/big.ico", "the file has 1048577 bytes: an icon has at most 1048576"),
            ("assets/folder.png", "not a file"),
            (absolute.as_str(), "the icon is a path relative to fogu.json, inside the project"),
            ("/etc/hosts", "the icon is a path relative to fogu.json, inside the project"),
        ];
        let up = format!("../{}", outside.file_name().unwrap().to_string_lossy());
        cases.push((up.as_str(), "inside the project, and this one is in"));
        if cfg!(unix) {
            cases.push(("assets/link.png", "inside the project, and this one is in"));
            cases.push(("assets/zero.png", "inside the project, and this one is in"));
        }
        for (file, message) in cases {
            let app = App { name: None, icon: IconSetting::File(file.into()) };
            let error = resources(Some(&project(&dir, app)), out).unwrap_err();
            assert!(error.contains(message) && error.contains("fogu.json"), "{error}");
        }
        // a link that stays inside is fine
        if cfg!(unix) {
            let app = App { name: None, icon: IconSetting::File("assets/inside/icon.png".into()) };
            assert!(resources(Some(&project(&dir, app)), out).is_ok());
        }
        // the numbers of the version fit in Windows, or it is an error before compiling
        let mut p = project(&dir, App { name: Some("Hello".into()), icon: IconSetting::Off });
        p.version = "1.70000.0".into();
        let error = resources(Some(&p), out).unwrap_err();
        assert!(error.contains("fogu.json: \"version\": the version 1.70000.0: a number of a Windows version is at most 65535"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&outside);
    }
}
