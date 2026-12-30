// the code that writes the resources of the programs on Windows: here, for those of `fogu.exe`
#[allow(dead_code)]
#[path = "src/driver/resources.rs"]
mod resources;

const ICON: &str = "assets/branding/fogu/toolchain/fogu-toolchain.ico";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/driver/resources.rs");
    println!("cargo:rerun-if-changed={ICON}");
    assert!(std::path::Path::new("prebuilt/std.pack").exists(), "run scripts/std.sh first");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // the same main stack as on the other systems: `fogu jit` runs the program in this process
        println!("cargo:rustc-link-arg={}", stack(std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")));
        windows_resources();
        llvm_webassembly();
    }
}

/// What scripts/setup_llvm.sh adds to the official LLVM for Windows, which its `llvm-config` does not name.
fn llvm_webassembly() {
    println!("cargo:rerun-if-env-changed=LLVM_SYS_191_PREFIX");
    let Some(prefix) = std::env::var_os("LLVM_SYS_191_PREFIX") else { return };
    let Ok(files) = std::fs::read_dir(std::path::Path::new(&prefix).join("lib")) else { return };
    for file in files.flatten() {
        let name = file.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("LLVMWebAssembly") && name.ends_with(".lib") {
            println!("cargo:rustc-link-arg={}", file.path().display());
        }
    }
}

/// 8 MiB, in the words of Microsoft's linker or of those of MinGW and zig (through `gcc`/`clang`).
fn stack(msvc: bool) -> &'static str {
    if msvc { "/STACK:8388608" } else { "-Wl,--stack,8388608" }
}

/// The icon of the toolchain and the version, in `fogu.exe`: a `.res` file for Microsoft's linker, an object
/// for that of MinGW.
fn windows_resources() {
    let bytes = std::fs::read(ICON).unwrap_or_else(|e| panic!("{ICON}: {e}"));
    let icon = resources::Icon::read(&bytes).unwrap_or_else(|e| panic!("{ICON}: {e}"));
    let version = resources::Version { title: "Fôgu".into(), name: "fogu".into(), file: "fogu.exe".into(), version: std::env::var("CARGO_PKG_VERSION").unwrap() };
    let all = resources::Resources { icon: Some(icon), version: Some(version) };
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let file = if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let file = out.join("fogu.res");
        std::fs::write(&file, all.res().unwrap_or_else(|e| panic!("{e}"))).unwrap();
        file
    } else {
        let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        let machine = resources::Machine::from_arch(&arch).unwrap_or_else(|| panic!("no Windows resources for {arch}"));
        let file = out.join("fogu-resources.o");
        std::fs::write(&file, all.object(machine).unwrap_or_else(|e| panic!("{e}"))).unwrap();
        file
    };
    // only the executable, not the tests
    println!("cargo:rustc-link-arg-bins={}", file.display());
}
