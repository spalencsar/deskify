use anyhow::Result;
use std::env;
use std::process::Command;

use crate::chromium::resolve_chromium_binary;
use crate::xdg;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Warning,
    Failure,
}

#[derive(Debug, Clone)]
pub struct DoctorCheck {
    pub name: String,
    pub detail: String,
    pub status: CheckStatus,
    pub remedy: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DoctorReport {
    pub checks: Vec<DoctorCheck>,
    pub paths: Vec<(String, String)>,
}

impl DoctorReport {
    pub fn has_failure(&self) -> bool {
        self.checks
            .iter()
            .any(|check| check.status == CheckStatus::Failure)
    }
}

/// Collects diagnostic results without writing to the terminal.
pub fn collect_doctor_report() -> Result<DoctorReport> {
    let mut checks = Vec::new();
    let mut cargo_available = false;
    let mut rustc_available = false;
    for command in ["cargo", "rustc", "pkg-config"] {
        let output = Command::new(command).arg("--version").output();
        let (status, detail) = match output {
            Ok(output) if output.status.success() => (
                CheckStatus::Ok,
                String::from_utf8_lossy(&output.stdout).trim().to_string(),
            ),
            _ => (CheckStatus::Warning, "Not found or failed".to_string()),
        };
        if command == "cargo" {
            cargo_available = status == CheckStatus::Ok;
        } else if command == "rustc" {
            rustc_available = status == CheckStatus::Ok;
        }
        checks.push(DoctorCheck {
            name: command.to_string(),
            detail,
            status,
            remedy: (status != CheckStatus::Ok).then(|| match command {
                "cargo" | "rustc" => {
                    "Install the Rust toolchain for Tauri builds, then rerun Doctor.".to_string()
                }
                _ => "Install pkg-config using your distribution's package manager.".to_string(),
            }),
        });
    }

    let tauri_available = match Command::new("cargo").args(["tauri", "--version"]).output() {
        Ok(output) if output.status.success() => {
            checks.push(DoctorCheck {
                name: "Tauri CLI".to_string(),
                detail: String::from_utf8_lossy(&output.stdout).trim().to_string(),
                status: CheckStatus::Ok,
                remedy: None,
            });
            true
        }
        _ => {
            checks.push(DoctorCheck {
                name: "Tauri CLI".to_string(),
                detail: "Required for the Tauri backend".to_string(),
                status: CheckStatus::Warning,
                remedy: Some(
                    "Install with: cargo install tauri-cli --version '^2.0.0'".to_string(),
                ),
            });
            false
        }
    };

    let webkit = Command::new("pkg-config")
        .args(["--modversion", "webkit2gtk-4.1"])
        .output();
    let (status, detail) = match webkit {
        Ok(output) if output.status.success() => (
            CheckStatus::Ok,
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        ),
        _ => (CheckStatus::Warning, "Not found via pkg-config".to_string()),
    };
    let webkit_available = status == CheckStatus::Ok;
    checks.push(DoctorCheck {
        name: "WebKitGTK 4.1".to_string(),
        detail,
        status,
        remedy: (status != CheckStatus::Ok).then(|| {
            "Install the WebKitGTK 4.1 development package for your distribution.".to_string()
        }),
    });

    let chromium_available = match resolve_chromium_binary(None) {
        Ok(path) => {
            checks.push(DoctorCheck {
                name: "Chromium browser".to_string(),
                detail: path.display().to_string(),
                status: CheckStatus::Ok,
                remedy: None,
            });
            true
        }
        Err(_) => {
            checks.push(DoctorCheck {
                name: "Chromium browser".to_string(),
                detail: "No supported browser found in PATH".to_string(),
                status: CheckStatus::Warning,
                remedy: Some(
                    "Install Chromium, Chrome, Brave, or another supported Chromium browser."
                        .to_string(),
                ),
            });
            false
        }
    };
    if !chromium_available
        && !(tauri_available && webkit_available && cargo_available && rustc_available)
    {
        checks.push(DoctorCheck {
            name: "Available backend".to_string(),
            detail: "No complete Deskify backend detected".to_string(),
            status: CheckStatus::Failure,
            remedy: Some(
                "Install a Chromium browser or the Tauri CLI plus WebKitGTK 4.1.".to_string(),
            ),
        });
    }

    let mut paths = vec![
        (
            "Executable dir".to_string(),
            xdg::executable_dir()?.display().to_string(),
        ),
        (
            "Applications dir".to_string(),
            xdg::applications_dir()?.display().to_string(),
        ),
        (
            "Icons dir".to_string(),
            xdg::icons_dir()?.display().to_string(),
        ),
    ];
    if let Ok(exe) = env::current_exe() {
        paths.push(("Deskify path".to_string(), exe.display().to_string()));
    }
    Ok(DoctorReport { checks, paths })
}

/// Prints a diagnostic report for the CLI.
pub fn run_doctor() -> Result<()> {
    let report = collect_doctor_report()?;
    println!("Deskify doctor\n-------------");
    for check in &report.checks {
        let tag = match check.status {
            CheckStatus::Ok => "ok",
            CheckStatus::Warning => "warn",
            CheckStatus::Failure => "fail",
        };
        println!("[{tag}] {}: {}", check.name, check.detail);
        if let Some(remedy) = &check.remedy {
            println!("       Next: {remedy}");
        }
    }
    for (name, path) in &report.paths {
        println!("[info] {}: {}", name, path);
    }
    if report.has_failure() {
        Err(anyhow::anyhow!("Doctor found critical issues"))
    } else {
        println!("Doctor completed: no critical issues detected.");
        Ok(())
    }
}
