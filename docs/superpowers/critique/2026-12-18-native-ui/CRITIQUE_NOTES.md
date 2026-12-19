# UX critique of the native UI: notes (2026-12-18)

## Target

- **What:** `crates/native` (`fxfm-native`, Slint), the shell that is to replace the Tauri webview
  UI (`ui/`) in phase 10 of `docs/superpowers/specs/2026-12-04-rust-native-ui-design.md`.
- **Revision:** branch `rust-only` at `c34aa61`.
- **Audience:** a keyboard-first power user moving from Total Commander (TC) on Windows to macOS
  (and Linux), using fxfm daily on local disks, SMB shares and SFTP servers.
- **Category:** dual-pane, keyboard-first file manager.
- **Design rule (owner):** TC is the only reference for behaviour, keys and UI. Other file
  managers are benchmarked for information only; a gap counts when TC also has the feature, or
  when it is a safety or accessibility baseline.
- **Coverage:**
  - the main window: panels, empty folder, status line and F-key bar;
  - the queued dialogs: F5, F7, F8, File exists, Quit;
  - the menus: drive menu, hotlist, context menu;
  - Find files, Synchronize dirs, Multi-rename, Options and Ctrl+F;
  - the copy used for errors and empty states;
  - accessibility.
- **Excluded:**
  - packaging (phase 9);
  - visual craft (spacing, colour palette): route to unslop if wanted;
  - parity gaps already listed in the spec's phase 8/10 "Not yet" lists, unless they matter
    for the UX lenses below.

## How it was walked

- **Live:** a debug build in a test instance (temporary HOME, test data only), with keys sent
  only while fxfm-native was frontmost and the user idle. Screenshots were taken of the main
  window, an empty folder, the F8 Delete, F5 Copy and F7 New folder dialogs, the Shift+F10,
  Alt+F1, Ctrl+D, Ctrl+F, Ctrl+M, Alt+F7 and Ctrl+S surfaces, and Options → Search (taken
  earlier today).
- **Harness limit:** System Events (osascript) key codes reach the app without modifiers. The
  first run's key log shows `control: false` for Ctrl+D, so modifier surfaces were captured
  again with CGEvent key events. This is a test limit, not an app defect.
- **Static:** label versus handler, vocabulary, empty and error states, safety nets and
  accessibility, read in `crates/native/src` and `ui/*.slint`; see CRITIQUE_INTERNAL.md.
- **Benchmark:** TC (changelog), macOS Finder (Apple support), ForkLift 4 and Double Commander
  (official docs); see CRITIQUE_BENCHMARK.md.

## Benchmark candidates considered

- **Total Commander:** the owner's reference.
- **macOS Finder:** the platform convention on the target OS.
- **ForkLift 4:** a native macOS dual-pane manager with good docs.
- **Double Commander:** a cross-platform TC-like manager. It is information only: the owner
  models fxfm on TC, not on Double Commander.
- **Commander One and Marta:** dropped because their documentation is thin.
