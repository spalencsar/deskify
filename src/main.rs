mod app;
mod chromium;
mod desktop;
mod doctor;
mod icon;
mod install;
mod lifecycle;
mod tauri;
mod transaction;
mod tui;
mod types;
mod validation;
mod xdg;

use anyhow::Result;
use clap::Parser;
use std::io::IsTerminal;

use types::{Backend, BuildArgs, Cli, Commands, ProfileScope};
use validation::sanitize_app_id;

fn resolve_update_bool(
    enable: Option<bool>,
    disable: bool,
    existing: Option<bool>,
    default: bool,
    enable_flag: &str,
    disable_flag: &str,
) -> Result<bool> {
    if enable.unwrap_or(false) && disable {
        return Err(anyhow::anyhow!(
            "Cannot use {} and {} together.",
            enable_flag,
            disable_flag
        ));
    }
    if disable {
        Ok(false)
    } else {
        Ok(enable.unwrap_or(existing.unwrap_or(default)))
    }
}

fn main() -> Result<()> {
    if std::env::args_os().len() == 1
        && std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
    {
        transaction::lock_and_recover(false)?;
        return tui::run();
    }
    let cli = Cli::parse();
    let mutates_files = match &cli.command {
        Commands::Build {
            dry_run,
            print_config,
            ..
        }
        | Commands::Update {
            dry_run,
            print_config,
            ..
        } => !*dry_run && !*print_config,
        Commands::Remove { .. } => true,
        Commands::List { .. } | Commands::Doctor | Commands::Tui => false,
    };
    let _transaction_lock = transaction::lock_and_recover(mutates_files)?;

    match cli.command {
        Commands::Build {
            url,
            name,
            icon,
            fullscreen,
            no_decorations,
            user_agent,
            width,
            height,
            dark_mode,
            backend,
            browser_bin,
            profile_scope,
            print_config,
            dry_run,
        } => {
            let internal_id = sanitize_app_id(&name);
            let args = BuildArgs {
                url,
                name,
                internal_id,
                icon,
                fullscreen,
                no_decorations,
                user_agent,
                width,
                height,
                dark_mode,
                backend,
                browser_bin,
                profile_scope,
            };
            lifecycle::execute_build(&args, dry_run, print_config)?;
        }
        Commands::List { verbose } => {
            app::list_apps_with_options(verbose)?;
        }
        Commands::Doctor => {
            doctor::run_doctor()?;
        }
        Commands::Tui => {
            drop(_transaction_lock);
            tui::run()?;
        }
        Commands::Remove { id } => {
            app::remove_app_with_options(&id, true)?;
        }
        Commands::Update {
            id,
            url,
            name,
            icon,
            fullscreen,
            no_fullscreen,
            no_decorations,
            decorations,
            user_agent,
            width,
            height,
            dark_mode,
            light_mode,
            backend,
            browser_bin,
            profile_scope,
            dry_run,
            print_config,
        } => {
            let existing_cfg = app::read_app_config(&id)?;
            let resolved_url = if let Some(url) = url {
                url
            } else if let Some(cfg) = &existing_cfg {
                cfg.url.clone()
            } else if let Some(url) = app::read_desktop_entry_value(&id, "X-Deskify-URL")? {
                url
            } else {
                return Err(anyhow::anyhow!(
                    "Missing --url for update. Provide --url or rebuild once with a recent Deskify version so metadata can be persisted."
                ));
            };

            let resolved_name = if let Some(name) = name {
                name
            } else if let Some(cfg) = &existing_cfg {
                cfg.name.clone()
            } else {
                app::read_installed_app_display_name(&id)?.unwrap_or_else(|| id.clone())
            };

            let resolved_backend = if let Some(backend) = backend {
                backend
            } else if let Some(cfg) = &existing_cfg {
                cfg.backend
            } else if let Some(b) = app::read_desktop_entry_value(&id, "X-Deskify-Backend")? {
                match b.as_str() {
                    "chromium" => Backend::Chromium,
                    "tauri" => Backend::Tauri,
                    _ => Backend::Tauri,
                }
            } else {
                Backend::Tauri
            };

            let resolved_profile_scope = if let Some(scope) = profile_scope {
                scope
            } else if let Some(cfg) = &existing_cfg {
                cfg.profile_scope
            } else {
                ProfileScope::Isolated
            };

            let resolved_user_agent = if user_agent.is_some() {
                user_agent
            } else {
                existing_cfg.as_ref().and_then(|c| c.user_agent.clone())
            };
            let resolved_width = width.or_else(|| existing_cfg.as_ref().and_then(|c| c.width));
            let resolved_height = height.or_else(|| existing_cfg.as_ref().and_then(|c| c.height));
            let resolved_browser_bin =
                browser_bin.or_else(|| existing_cfg.as_ref().and_then(|c| c.browser_bin.clone()));

            let resolved_fullscreen = resolve_update_bool(
                fullscreen,
                no_fullscreen,
                existing_cfg.as_ref().map(|c| c.fullscreen),
                false,
                "--fullscreen",
                "--no-fullscreen",
            )?;
            let resolved_no_decorations = resolve_update_bool(
                no_decorations,
                decorations,
                existing_cfg.as_ref().map(|c| c.no_decorations),
                false,
                "--no-decorations",
                "--decorations",
            )?;
            let resolved_dark_mode = resolve_update_bool(
                dark_mode,
                light_mode,
                existing_cfg.as_ref().map(|c| c.dark_mode),
                false,
                "--dark-mode",
                "--light-mode",
            )?;

            let args = BuildArgs {
                url: resolved_url,
                name: resolved_name,
                internal_id: id.clone(),
                icon,
                fullscreen: resolved_fullscreen,
                no_decorations: resolved_no_decorations,
                user_agent: resolved_user_agent,
                width: resolved_width,
                height: resolved_height,
                dark_mode: resolved_dark_mode,
                backend: resolved_backend,
                browser_bin: resolved_browser_bin,
                profile_scope: resolved_profile_scope,
            };
            lifecycle::execute_update(&id, &args, dry_run, print_config)?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_update_bool_uses_existing_when_unchanged() {
        assert!(resolve_update_bool(None, false, Some(true), false, "--on", "--off").unwrap());
    }

    #[test]
    fn resolve_update_bool_can_disable_existing_true() {
        assert!(!resolve_update_bool(None, true, Some(true), false, "--on", "--off").unwrap());
    }

    #[test]
    fn resolve_update_bool_rejects_conflicting_flags() {
        let err = resolve_update_bool(Some(true), true, Some(false), false, "--on", "--off")
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("Cannot use --on and --off together"));
    }
}
