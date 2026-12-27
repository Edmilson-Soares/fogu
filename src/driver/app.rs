//! `app` in `fogu.json`: the icon and the name that an executable shows. Only a Windows executable has a place
//! for them (its resources); a Mach-O or ELF executable has none, and its output does not change.
//!
//! Every Windows executable gets the icon of Fogu, unless its project gives another one or `"icon": false`.

use super::project::{self, IconSetting, Project, MANIFEST};
use super::resources::{Icon, Machine, Resources, Version};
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
            let path = project.root.join(file);
            let error = |e: String| format!("{}: \"app\": \"icon\": {file}: {e}", project.root.join(MANIFEST).display());
            let bytes = std::fs::read(&path).map_err(|e| error(e.to_string()))?;
            Some(Icon::read(&bytes).map_err(error)?)
        }
    };
    let version = project.and_then(|p| {
        let title = p.app.name.clone()?;
        let file = out.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Some(Version { title, name: p.name.clone(), file, version: p.version.clone() })
    });
    Ok(Resources { icon, version })
}

/// The file with the resources, next to `out`, in the form that its linker takes; `None` when the system has
/// no resources or there are none.
pub(super) fn file(resources: &Resources, system: System, arch: &str, compiler: &Toolchain, out: &Path) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    if system != System::Windows || resources.is_empty() {
        return Ok(None);
    }
    // Microsoft's linker converts a `.res` file itself; those of MinGW and zig take the object that `windres` makes
    if compiler.triple.is_some_and(|t| t.ends_with("msvc")) {
        return Ok(Some((out.with_extension("res"), resources.res())));
    }
    let machine = Machine::from_arch(arch).ok_or(format!("no Windows resources for the processor `{arch}`"))?;
    Ok(Some((out.with_extension("rsrc.o"), resources.object(machine))))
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
    let system = if system == System::MacOs { "a macOS executable" } else { "a Linux executable" };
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
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(256u32.to_be_bytes());
        png.extend(256u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        std::fs::write(dir.join("assets/icon.png"), &png).unwrap();
        let own = App { name: Some("Hello App".into()), icon: IconSetting::File("assets/icon.png".into()) };
        let r = resources(Some(&project(&dir, own)), out).unwrap();
        assert_eq!(r.icon.unwrap().images[0].data, png);
        assert_eq!(r.version, Some(Version { title: "Hello App".into(), name: "hello".into(), file: "hello.exe".into(), version: "1.2.0".into() }));

        // the mistakes say where they are
        std::fs::write(dir.join("assets/small.png"), &png[..16].iter().chain(&[0, 0, 0, 64, 0, 0, 0, 64, 8, 6]).copied().collect::<Vec<_>>()).unwrap();
        std::fs::write(dir.join("assets/icon.gif"), b"GIF89a").unwrap();
        for (file, message) in [
            ("assets/missing.png", "\"app\": \"icon\": assets/missing.png: "),
            ("assets/small.png", "64 x 64: too small"),
            ("assets/icon.gif", "not a PNG nor an ICO file"),
        ] {
            let app = App { name: None, icon: IconSetting::File(file.into()) };
            let error = resources(Some(&project(&dir, app)), out).unwrap_err();
            assert!(error.contains(message) && error.contains("fogu.json"), "{error}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
