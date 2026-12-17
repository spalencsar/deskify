use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

fn write_executable(path: &Path, contents: &str) {
    fs::write(path, contents).unwrap();
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn failed_update_preparation_keeps_existing_app() {
    let root = tempfile::tempdir().unwrap();
    let data_dir = root.path().join("data");
    let bin_dir = root.path().join("bin");
    let browser = root.path().join("browser");
    let icon_path = root.path().join("icon.png");

    write_executable(&browser, "#!/bin/sh\nexit 0\n");
    let icon = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 100, 200, 255]));
    icon.save(&icon_path).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_deskify"))
        .env("XDG_DATA_HOME", &data_dir)
        .env("XDG_BIN_HOME", &bin_dir)
        .args(["build", "--url", "https://example.com", "--name", "Example"])
        .arg("--browser-bin")
        .arg(&browser)
        .arg("--icon")
        .arg(&icon_path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let desktop_path = data_dir.join("applications/example.desktop");
    let original = fs::read(&desktop_path).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_deskify"))
        .env("XDG_DATA_HOME", &data_dir)
        .env("XDG_BIN_HOME", &bin_dir)
        .args(["update", "example", "--backend", "chromium"])
        .arg("--browser-bin")
        .arg(root.path().join("missing-browser"))
        .arg("--icon")
        .arg(&icon_path)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(fs::read(&desktop_path).unwrap(), original);

    let fake_cargo = root.path().join("cargo");
    write_executable(
        &fake_cargo,
        "#!/bin/sh\nif [ \"$1\" = tauri ] && [ \"$2\" = --version ]; then exit 0; fi\nexit 1\n",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_deskify"))
        .env("XDG_DATA_HOME", &data_dir)
        .env("XDG_BIN_HOME", &bin_dir)
        .env("PATH", root.path())
        .args(["update", "example", "--backend", "tauri"])
        .arg("--icon")
        .arg(&icon_path)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(fs::read(&desktop_path).unwrap(), original);
    assert!(data_dir.join("deskify/apps/example.json").exists());
}

#[test]
fn backend_switch_cleans_stale_binary_and_keeps_profile() {
    let root = tempfile::tempdir().unwrap();
    let data_dir = root.path().join("data");
    let bin_dir = root.path().join("bin");
    let browser = root.path().join("browser");
    let icon_path = root.path().join("icon.png");

    write_executable(&browser, "#!/bin/sh\nexit 0\n");
    let icon = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 100, 200, 255]));
    icon.save(&icon_path).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_deskify"))
        .env("XDG_DATA_HOME", &data_dir)
        .env("XDG_BIN_HOME", &bin_dir)
        .args(["build", "--url", "https://example.com", "--name", "Example"])
        .arg("--browser-bin")
        .arg(&browser)
        .arg("--icon")
        .arg(&icon_path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let profile = data_dir.join("deskify/profiles/example");
    fs::write(profile.join("sentinel"), "keep me").unwrap();

    let fake_cargo = root.path().join("cargo");
    write_executable(
        &fake_cargo,
        "#!/bin/sh\nif [ \"$1\" = tauri ] && [ \"$2\" = --version ]; then exit 0; fi\nif [ \"$1\" = tauri ] && [ \"$2\" = build ]; then\n  mkdir -p target/release\n  printf '#!/bin/sh\\nexit 0\\n' > target/release/deskify-app\n  chmod +x target/release/deskify-app\n  exit 0\nfi\nexit 1\n",
    );
    let path = format!(
        "{}:{}",
        root.path().display(),
        std::env::var("PATH").unwrap()
    );
    let output = Command::new(env!("CARGO_BIN_EXE_deskify"))
        .env("XDG_DATA_HOME", &data_dir)
        .env("XDG_BIN_HOME", &bin_dir)
        .env("PATH", &path)
        .args(["update", "example", "--backend", "tauri"])
        .arg("--icon")
        .arg(&icon_path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(bin_dir.join("example").is_file());
    assert!(data_dir.join("applications/example.desktop").is_file());
    assert_eq!(
        fs::read_to_string(profile.join("sentinel")).unwrap(),
        "keep me"
    );

    let output = Command::new(env!("CARGO_BIN_EXE_deskify"))
        .env("XDG_DATA_HOME", &data_dir)
        .env("XDG_BIN_HOME", &bin_dir)
        .args(["update", "example", "--backend", "chromium"])
        .arg("--icon")
        .arg(&icon_path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!bin_dir.join("example").exists());
    let desktop = fs::read_to_string(data_dir.join("applications/example.desktop")).unwrap();
    assert!(desktop.contains("X-Deskify-Backend=chromium"));
    assert_eq!(
        fs::read_to_string(profile.join("sentinel")).unwrap(),
        "keep me"
    );

    let icon_target = data_dir.join("icons/hicolor/128x128/apps/example.png");
    let config_target = data_dir.join("deskify/apps/example.json");
    let desktop_target = data_dir.join("applications/example.desktop");
    let journal = data_dir.join("deskify/transactions/example");
    fs::create_dir_all(&journal).unwrap();
    for (index, target) in [(1, &icon_target), (2, &config_target), (3, &desktop_target)] {
        fs::copy(target, journal.join(format!("backup-{index}"))).unwrap();
    }
    let original_icon = fs::read(&icon_target).unwrap();
    fs::write(&icon_target, b"interrupted update").unwrap();
    let manifest = serde_json::json!({
        "phase": "Committing",
        "entries": [
            {"target": bin_dir.join("example"), "stage": null, "backup": null},
            {"target": icon_target, "stage": icon_target.parent().unwrap().join(".deskify-example-1.stage"), "backup": journal.join("backup-1")},
            {"target": config_target, "stage": config_target.parent().unwrap().join(".deskify-example-2.stage"), "backup": journal.join("backup-2")},
            {"target": desktop_target, "stage": desktop_target.parent().unwrap().join(".deskify-example-3.stage"), "backup": journal.join("backup-3")}
        ]
    });
    fs::write(
        journal.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_deskify"))
        .env("XDG_DATA_HOME", &data_dir)
        .env("XDG_BIN_HOME", &bin_dir)
        .arg("list")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(&icon_target).unwrap(), original_icon);
    assert!(!journal.exists());
}
