//! M4 tests: see `tests/m4/run.sh`.

#[test]
fn m4_concurrency() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/m4/run.sh");
    let o = std::process::Command::new("sh").arg(script).env("FOGU", env!("CARGO_BIN_EXE_fogu")).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
}
