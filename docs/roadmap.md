# Deskify roadmap

Status: working plan, December 2026. Deskify supports Chromium app mode and
per-app Tauri wrappers. Both backends are product paths and should receive the
same care in testing, documentation, and lifecycle behavior.

## Product direction

Deskify should make a website behave like a well-integrated Linux desktop app
through a small, scriptable CLI. Users choose between an installed Chromium
browser and the system WebView based on site compatibility and runtime needs.
The CLI, saved app configuration, desktop integration, and lifecycle semantics
should be the same for either backend.

The shared-runtime idea remains an architectural option, especially for Tauri.
It is a hypothesis to validate after the current lifecycle is reliable. A
shared runtime must not require a separate CLI or incompatible app metadata.

## Phase 1: reliable foundation

- Keep `build`, `update`, `list`, and `remove` behavior consistent across both
  backends. Prepare the replacement before changing an installed app.
- Separate CLI parsing, app configuration, backend preparation, and filesystem
  installation into explicit steps. Keep backend-specific details inside the
  backend modules.
- Make installation and update recoverable: stage files, replace them safely,
  and preserve the previous app and Chromium profile if a step fails.
- Validate URLs and window options at the CLI boundary. Make errors actionable.
- Add tests around lifecycle failures, configuration migration, desktop entry
  generation, and XDG paths. Run a manual smoke test for both backends.

**Exit criteria:** CI passes; a failed preparation or installation leaves the
previous app launchable; both backends can be built, listed, updated, and
removed on a supported Linux system.

Current progress (December 2026): replacement preparation happens before an
update changes installed files. Update files are staged beside their targets;
a persistent journal records backups and lets the next Deskify command recover
an interrupted update. Backend switches preserve Chromium profiles, and
integration tests cover switches in both directions. A manual desktop smoke
test remains open.

## Phase 2: backend parity and compatibility

- Define which window, profile, icon, and browser options each backend can
  actually honor. Report unsupported options before installation.
- Exercise Chromium and Tauri on the supported Linux distributions and record
  the results. Test browser discovery, WebKitGTK prerequisites, desktop launch,
  and cleanup.
- Document resource use, startup behavior, and site compatibility with
  reproducible measurements. Use those results to guide defaults and support.

**Exit criteria:** each documented option has verified behavior or a clear
backend-specific limitation; release smoke tests cover both backends.

## Phase 3: professional terminal interface

An alpha TUI now covers app discovery, creation, editing, removal, diagnostics,
and build progress. Chromium and Tauri smoke tests, interrupted update
handling, failure recovery, and terminal-size checks have run. Visual review
in real terminal windows remains before public release. The current UX pass
added installed paths, actionable Doctor guidance, Activity log search and
copying, and light and dark palettes.

- Build the [TUI experience](tui-design.md) as a first-class product surface
  for app management, creation, diagnostics, and long-running operations.
- Extract structured application results and progress events so the CLI and
  TUI share behavior without parsing each other's output.
- Validate the finished interface against the keyboard, layout, state, and
  backend-parity quality bar in the design proposal before public release.

**Exit criteria:** both backends can be managed end to end through a polished
keyboard-driven TUI while the existing CLI remains fully scriptable.

## Phase 4: shared-runtime decision

- Prototype a Tauri runtime that reads the existing per-app configuration at
  launch. Compare startup time, memory, disk use, isolation, and maintenance
  cost against per-app wrappers.
- Decide whether to adopt it based on the measurements and migration cost.
  Keep the existing app IDs and configuration schema stable during migration.
- Review Chromium's existing shared browser runtime separately; avoid adding
  another wrapper layer without a measured benefit.

**Exit criteria:** a documented decision, a migration path for installed apps
if adopted, and no loss of backend parity.

## Release discipline

Ship small changes with tests and release notes. Before a public release, run
formatting, Clippy, tests, and `cargo check`, then smoke-test install, update,
launch, and removal for both backends. Keep the README, changelog, and package
metadata in sync.
