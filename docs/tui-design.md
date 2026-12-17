# Deskify TUI: product and interaction design

Status: alpha implementation in progress, December 2026. The TUI is a first-class way to manage
Deskify apps. It uses the same application operations as the CLI; existing CLI
commands remain available for scripts and automation.

## Experience goals

- Make the current state obvious: installed apps, selected backend, profile
  scope, prerequisites, and the result of the last action are visible where
  they matter.
- Give each action a clear path from selection to review to result. Building
  and updating must show progress and retain useful error details.
- Keep common actions fast from the keyboard. Every action is discoverable in
  the screen or in a short help overlay; mouse input is optional.
- Treat Chromium and Tauri equally in navigation and presentation. Explain
  their practical differences during backend selection without hiding either.
- Use a restrained visual system: consistent spacing, typography hierarchy,
  focus states, and a small set of semantic colors. The interface must remain
  readable without color or Unicode box drawing.

## Screen model

| Screen | Primary job | Main actions |
| --- | --- | --- |
| Apps | Find and inspect installed apps | Search, open details, launch, edit, remove |
| Create | Create an app with either backend | Enter URL/name, choose backend, review options, install |
| Doctor | Understand system readiness | See checks by backend, view remedies, rerun |
| Activity | Follow a running operation | See current step, elapsed time, scroll/search logs, copy error details |
| Help | Learn controls in context | Keyboard shortcuts and field explanations |

The Apps screen opens by default. A selected app shows its URL, backend,
profile scope, installed paths, and available actions. At wider terminal sizes
the list and details appear side by side; at 80 columns they use one focused
pane at a time. At smaller sizes, the app shows a concise resize message
instead of clipping controls or silently losing content.

Illustrative wide-screen layout (content and focus behavior, not a final
palette):

```text
 deskify                                      Apps   Create   Doctor    ? Help
 ────────────────────────────────────────────────────────────────────────────
 Search apps  /  _________________________________________       3 installed

 Apps                             Details
 ┌──────────────────────────────┐  ┌───────────────────────────────────────┐
 │ > ChatGPT          Chromium  │  │ ChatGPT                               │
 │   Dashboard        Tauri     │  │ https://chatgpt.com                   │
 │   Mail             Chromium  │  │ Backend       Chromium                │
 │                              │  │ Profile       Isolated                │
 │                              │  │ Status        Ready                   │
 │                              │  │                                       │
 │                              │  │ [ Launch ]  [ Edit ]  [ Remove ]     │
 └──────────────────────────────┘  └───────────────────────────────────────┘
 ────────────────────────────────────────────────────────────────────────────
 ↑↓ Select     Enter Details     n New app     / Search     ? Help     q Quit
```

## Interaction rules

- A persistent top area shows the product name, current screen, and global
  status. The footer shows only shortcuts that work in the current context.
- `Tab` and `Shift-Tab` move between form fields; arrow keys navigate lists;
  `Enter` activates the focused action; `Esc` closes the current overlay or
  returns one level. A help key reveals the full shortcut list.
- Search is immediate on the Apps screen and never mutates app data. Empty
  results explain how to clear the filter; a fresh installation offers a
  direct Create action.
- Forms validate URL, name, dimensions, and backend-specific options before
  review. The review screen shows the exact app ID, backend, profile choice,
  User-Agent value, and files that will change. The User-Agent field offers
  browser default, desktop and mobile presets, and custom input. Changing an
  existing app keeps its ID and custom User-Agent visible.
- Remove shows the app name and whether its Chromium profile will be deleted.
  Confirmation is explicit and keyboard accessible. Errors keep the form or
  selection intact so the user can retry or inspect details.
- A long Tauri build runs in an Activity screen. Output is captured and shown
  in a scrollable log without breaking terminal rendering. The current step
  and elapsed time remain visible. Cancellation must stop the child process
  and leave the installed app intact; if safe cancellation is not available,
  the control is not offered.
- Success and failure screens state what happened and offer a next action.
  Technical details are available on demand, while the primary message stays
  short and actionable.

## Visual system

The design uses a neutral base and one accent color for focus and primary
actions. Semantic colors identify success, warning, and error, always paired
with text or symbols. Borders and panels create hierarchy without filling the
terminal with decoration. Spacing follows a small repeatable scale, and text
uses consistent labels and capitalization. Terminal capability detection
selects Unicode or ASCII characters and a reduced-color palette as needed.

The first implementation uses a charcoal base with a cyan accent. Dark and light terminal themes both need a
readable fallback; colors must not be the only carrier of meaning.

## Architecture needed before UI work

The current CLI handlers print directly from `app.rs`, `install.rs`,
`lifecycle.rs`, and `doctor.rs`. Extract application operations that return
structured results and progress events. Keep command parsing and terminal
rendering in separate adapters. The TUI must call these operations directly
instead of spawning the Deskify CLI and parsing its output. Tauri build output
must be piped into progress events, with terminal cleanup guaranteed after
normal exit, errors, signals, and panics.

## Release quality bar

- Complete keyboard operation and visible focus across all screens.
- Correct layouts at 80x24 and wider, plus a clear response to smaller sizes.
- Empty, loading, success, failure, missing-prerequisite, and interrupted
  operation states are designed and exercised.
- Tests for navigation state, form validation, and action-to-service mapping;
  manual checks in real terminals for resize, color modes, and terminal reset.
- An install/update/remove smoke test for both backends, including a failed
  Tauri build and an interrupted update.
- Documentation with screenshots or terminal recordings of the finished UI.

The TUI should not be released as a thin menu around the current commands.
Implementation can proceed in vertical slices, but the public release waits
until the complete quality bar is met.

## Current validation

The first implementation supports app search, details, launch, create, edit,
remove, diagnostics, review, and scrollable build output with elapsed time.
Unit and integration tests cover the shared lifecycle and TUI state.
Pseudoterminal smoke tests covered Chromium creation, update, removal, launch,
and terminal restoration. They also covered a real Tauri build and removal,
and a failed Tauri update that preserved the previously installed app. A
`SIGTERM` and `Ctrl+C` during a Tauri update stopped the build process,
restored the terminal, and left the installed app intact.
The completed Activity screen now presents its next actions above the log;
the direct launch path was exercised after an update.
Resize checks passed at 50×15, 80×24, and 110×32 under the `xterm-256color`,
`foot`, and `alacritty` terminal types. `NO_COLOR` renders without true-color
escape sequences.

Before a public TUI release, visually review the finished interface in real
terminal windows, including light palettes. A persistent recovery journal is
already covered by an integration test.

App details now include installed file paths. Doctor provides a remedy for
warnings and failures, and Activity supports filtering and copying the full
log. The dark and light palettes can be selected with `DESKIFY_THEME`;
`NO_COLOR` remains available. All three palette modes passed pseudoterminal
checks. Measured text contrast against the panel is 13.4:1 in dark mode and
15.3:1 in light mode; muted text exceeds 6:1 in both. The final visual review
should check focus and spacing in actual Foot and Alacritty windows and capture
finished screens in real terminal windows. The README now includes rendered
captures from the actual Ratatui interface with illustrative data.
