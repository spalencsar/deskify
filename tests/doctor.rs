use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn chromium_remains_usable_without_tauri_toolchain() {
    let root = tempfile::tempdir().unwrap();
    let browser = root.path().join("chromium");
    fs::write(&browser, "#!/bin/sh\necho Chromium 1.0\n").unwrap();
    let mut permissions = fs::metadata(&browser).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&browser, permissions).unwrap();

    let doctor = || {
        Command::new(env!("CARGO_BIN_EXE_deskify"))
            .arg("doctor")
            .env("HOME", root.path())
            .env("XDG_DATA_HOME", root.path().join("data"))
            .env("XDG_BIN_HOME", root.path().join("bin"))
            .env("PATH", root.path())
            .output()
            .unwrap()
    };

    let output = doctor();
    assert!(output.status.success());
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(report.contains("[warn] cargo"));
    assert!(report.contains("[ok] Chromium browser"));

    fs::remove_file(browser).unwrap();
    let output = doctor();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("[fail] Available backend"));
}
