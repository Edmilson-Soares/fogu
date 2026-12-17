//! Implicit declaration by assignment: see `tests/implicit/run.sh`.

#[test]
fn implicit_declaration() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/implicit/run.sh");
    let o = std::process::Command::new("sh").arg(script).env("FOGU", env!("CARGO_BIN_EXE_fogu")).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
}
