//! M1 tests: see `tests/m1/run.sh`.

#[test]
fn m1_programs_on_jit_and_native() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/m1/run.sh");
    let o = std::process::Command::new("sh").arg(script).env("FOGU", env!("CARGO_BIN_EXE_fogu")).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
}
