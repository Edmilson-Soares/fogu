//! M5 tests: see `tests/m5/run.sh`.

#[test]
fn m5_modules() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/m5/run.sh");
    let o = std::process::Command::new("sh").arg(script).env("FOGU", env!("CARGO_BIN_EXE_fogu")).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
}
