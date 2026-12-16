fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    assert!(std::path::Path::new("prebuilt/std.pack").exists(), "run scripts/std.sh first");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // the same main stack as on the other systems: `fogu jit` runs the program in this process
        println!("cargo:rustc-link-arg=/STACK:8388608");
    }
}
