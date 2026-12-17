use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::{TempDir, tempdir};

use crate::types::{Backend, BuildArgs};
use crate::{app, chromium, icon, install, tauri, transaction, validation, xdg};

enum PreparedApp {
    Tauri {
        _dir: TempDir,
        bin_path: PathBuf,
        icon_path: PathBuf,
    },
    Chromium {
        _dir: TempDir,
        browser_path: PathBuf,
        icon_path: PathBuf,
    },
}

fn prepare_app(
    args: &BuildArgs,
    progress: &mut impl FnMut(&str),
    cancel: Option<&AtomicBool>,
) -> Result<PreparedApp> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        anyhow::bail!("Operation cancelled");
    }
    match args.backend {
        Backend::Tauri => {
            progress(&format!(
                "Generating native app '{}' for URL: {}",
                args.name, args.url
            ));

            let dir = tempdir().context("Failed to create temporary directory for building")?;
            progress(&format!(
                "Scaffolding Tauri project in {}",
                dir.path().display()
            ));

            let icon_path = dir.path().join("icon.png");
            icon::fetch_or_create_icon(&args.url, args.icon.as_ref(), &icon_path)?;
            tauri::generate_project(args, dir.path(), &icon_path)?;

            let bin_path =
                match tauri::build_project_with_progress(dir.path(), &mut *progress, cancel) {
                    Ok(path) => path,
                    Err(err) => {
                        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                            return Err(err);
                        }
                        let _ = dir.keep();
                        return Err(err.context("Project architecture failed to compile"));
                    }
                };

            Ok(PreparedApp::Tauri {
                _dir: dir,
                bin_path,
                icon_path,
            })
        }
        Backend::Chromium => {
            progress(&format!(
                "Preparing Chromium app '{}' for URL: {}",
                args.name, args.url
            ));
            let browser_path = chromium::resolve_chromium_binary(args.browser_bin.as_deref())?;
            let dir = tempdir().context("Failed to create temporary directory for icon")?;
            let icon_path = dir.path().join("icon.png");
            icon::fetch_or_create_icon(&args.url, args.icon.as_ref(), &icon_path)?;

            Ok(PreparedApp::Chromium {
                _dir: dir,
                browser_path,
                icon_path,
            })
        }
    }
}

fn install_prepared_app(args: &BuildArgs, prepared: &PreparedApp) -> Result<()> {
    match prepared {
        PreparedApp::Tauri {
            bin_path,
            icon_path,
            ..
        } => install::install_tauri_app(args, bin_path, icon_path)?,
        PreparedApp::Chromium {
            browser_path,
            icon_path,
            ..
        } => install::install_chromium_app(args, browser_path, icon_path)?,
    }
    app::write_app_config_from_args(args)
}

/// Builds and installs an app after optional preview handling.
pub fn execute_build(args: &BuildArgs, dry_run: bool, print_config: bool) -> Result<()> {
    if print_config {
        app::print_generated_config(args)?;
        return Ok(());
    }
    if dry_run {
        app::print_build_plan("Build", args, None);
        return Ok(());
    }

    if args.backend == Backend::Tauri {
        app::warn_tauri_backend();
    }
    let prepared = prepare_app(args, &mut |line| println!("{line}"), None)?;
    install_prepared_app(args, &prepared)
}

/// Stages and installs a replacement with recovery after an interrupted update.
pub fn execute_update(id: &str, args: &BuildArgs, dry_run: bool, print_config: bool) -> Result<()> {
    validation::validate_remove_id(id)?;

    if print_config {
        app::print_generated_config(args)?;
        return Ok(());
    }
    if dry_run {
        app::print_build_plan("Update", args, Some(id));
        println!("- Update action: replace existing app '{}'", id);
        return Ok(());
    }

    println!("Updating app '{}' -> '{}' ({})", id, args.name, args.url);
    if args.backend == Backend::Tauri {
        app::warn_tauri_backend();
    }
    let prepared = prepare_app(args, &mut |line| println!("{line}"), None)?;
    install_transactional(args, &prepared)?;
    println!("App '{}' successfully updated.", args.name);
    Ok(())
}

fn install_transactional(args: &BuildArgs, prepared: &PreparedApp) -> Result<()> {
    let id = &args.internal_id;
    let paths = xdg::desktop_paths(id)?;
    let config_path = app::app_config_path(id)?;
    let mut replacements = Vec::new();
    let desktop_entry = match &prepared {
        PreparedApp::Tauri { bin_path, .. } => {
            replacements.push(transaction::Replacement::Copy {
                target: paths.binary.clone(),
                source: bin_path.clone(),
            });
            install::tauri_desktop_entry(args, &paths.binary)
        }
        PreparedApp::Chromium { browser_path, .. } => {
            replacements.push(transaction::Replacement::Delete {
                target: paths.binary.clone(),
            });
            let profile_dir = if args.profile_scope == crate::types::ProfileScope::Isolated {
                let dir = xdg::chromium_profile_dir(id)?;
                fs::create_dir_all(&dir).context("Failed to create Chromium profile directory")?;
                Some(dir)
            } else {
                None
            };
            install::chromium_desktop_entry(args, browser_path, profile_dir.as_deref())
        }
    };
    let icon_path = match &prepared {
        PreparedApp::Tauri { icon_path, .. } | PreparedApp::Chromium { icon_path, .. } => icon_path,
    };
    replacements.push(transaction::Replacement::Copy {
        target: paths.icon,
        source: icon_path.clone(),
    });
    replacements.push(transaction::Replacement::Bytes {
        target: config_path,
        content: app::app_config_json(args)?,
    });
    replacements.push(transaction::Replacement::Bytes {
        target: paths.desktop_file,
        content: desktop_entry.into_bytes(),
    });
    transaction::apply(id, replacements)?;
    Ok(())
}

/// Creates an app without writing to the terminal, reporting progress to the caller.
pub fn create_with_progress(
    args: &BuildArgs,
    mut progress: impl FnMut(&str),
    cancel: &AtomicBool,
) -> Result<()> {
    let _lock = transaction::lock_and_recover(true)?;
    let paths = xdg::desktop_paths(&args.internal_id)?;
    if paths.desktop_file.exists() {
        anyhow::bail!("An app with ID '{}' already exists", args.internal_id);
    }
    let prepared = prepare_app(args, &mut progress, Some(cancel))?;
    if cancel.load(Ordering::Relaxed) {
        anyhow::bail!("Operation cancelled");
    }
    progress("Installing desktop integration...");
    install_transactional(args, &prepared)?;
    progress("App installed successfully");
    Ok(())
}

/// Updates an app without writing to the terminal, reporting progress to the caller.
pub fn update_with_progress(
    args: &BuildArgs,
    mut progress: impl FnMut(&str),
    cancel: &AtomicBool,
) -> Result<()> {
    let _lock = transaction::lock_and_recover(true)?;
    let paths = xdg::desktop_paths(&args.internal_id)?;
    if !paths.desktop_file.exists() {
        anyhow::bail!("App '{}' is not installed", args.internal_id);
    }
    let prepared = prepare_app(args, &mut progress, Some(cancel))?;
    if cancel.load(Ordering::Relaxed) {
        anyhow::bail!("Operation cancelled");
    }
    progress("Replacing installed files...");
    install_transactional(args, &prepared)?;
    progress("App updated successfully");
    Ok(())
}
