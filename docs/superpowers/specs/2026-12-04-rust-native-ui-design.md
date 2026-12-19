# fxfm without a webview: native Rust UI

Branch: `rust-only`. Status: phases 1–5 done; phase 6 next.

## Why

fxfm must not use system resources it does not need. Idle, the Tauri build costs about 180 MB
(after the search index is freed when unused): ~45 MB for fxfm itself and ~135 MB for the three
WebKit processes that draw its windows (Web Content, GPU, Networking). A native Rust UI draws
in-process: no extra processes, faster start, and an estimated 20–60 MB for the UI.

## Goals

- The same file manager: every feature in `docs/MANUAL.md`, same keys (TC is the only design
  reference), same settings and data files (an upgrade keeps everything).
- macOS and Linux, as today; Windows should be possible later (no toolkit or design choice
  may rule it out: platform code stays behind small per-OS modules, as the backend already does).
- Idle: no CPU use, as little memory as the toolkit allows; measured, not assumed.

## Non-goals

- No new features during the migration (new ideas go to the ROADMAP).
- No visual redesign: it should look like today's fxfm (and so like TC).

## Anti-goals

- A long period where neither build is usable: the Tauri build stays the released one until
  the native build reaches parity.
- Two diverging backends: both shells use the same Rust backend.

## Approaches considered

| Toolkit | For | Against |
|---|---|---|
| Slint | Software renderer (no GPU context), declarative markup close to today's HTML/CSS, virtualized lists | Royalty-free license needs a "Made with Slint" attribution (or GPLv3); custom widgets inside its model |
| egui (eframe) | Fastest to write, repaints only on input, MIT | Immediate mode look, GPU context memory |
| iced | Retained, multi-window | More ceremony for the same result |

Dropped: gpui (unstable API, little documentation), plain AppKit + GTK (two UIs to write).
Phase 1 decides between Slint and egui by measurement.

## The ten phases

Each phase ends with tests passing, a build, and a note in this document.

1. **Toolkit decision.** Throwaway prototypes in `spikes/` (Slint, egui): a window with two
   panels of 100,000 rows each, cursor keys, Tab, PgUp/PgDn, Home/End, TC-like colors and the
   Menlo font. Measured on macOS: idle footprint, footprint after scrolling, CPU idle and while
   scrolling, start time, binary size; built and run on Linux, and compiled for Windows. Decision recorded here.
2. **Backend out of Tauri.** Move everything in `src-tauri` that is not Tauri glue (state,
   jobs, search service, folder watching, SMB, keychain, icons, audio, drag & drop) into a
   crate both shells use; Tauri commands become thin wrappers. The Tauri build keeps working.
3. **UI logic in Rust.** Port `ui/lib.mjs` (pure functions: sorting, key mapping, parsing,
   validation…) and its tests to a toolkit-independent crate (`fxfm-ui-model`), plus the panel,
   selection and command state now held in `panel.js` / `app.js`, tested headless.
4. **Native main window.** Two panels on the model: listing, sorting, navigation, selection,
   keymap dispatch, colors and fonts, header/footer/sort tabs, session restore, automatic
   refresh. Usable daily as `fxfm-native` (not released).
5. **File operations.** F5/F6/F7/F8, conflict and error questions, progress, undo, drag & drop
   in and out, clipboard, open with, editor.
6. **The rest of the main window.** Menus, command line, quick search, drive bar, hotlist,
   folder history, Options, and the About dialog with Slint's `AboutSlint` widget (license
   condition).
7. **Archives and servers.** Browsing, pack and unpack, Ctrl+F servers dialog, passwords,
   mounts.
8. **Secondary windows.** F3 viewer (text, hex, image, audio), Find files, Synchronize
   folders, Multi-rename, Statistics.
9. **Packaging.** macOS bundle, signing and dmg; Linux debs (amd64, arm64); build scripts.
10. **Parity and switch.** Walk `docs/MANUAL.md` item by item in the native build, fix the
    gaps, independent review, switch releases to the native build, remove `ui/` and Tauri.

## Phase 1 results

Prototypes: `spikes/slint-panels`, `spikes/egui-panels` (shared model in `spikes/common`),
measured with `spikes/measure.sh` on an Apple silicon Mac (macOS 15, Retina, window
1400×900 pt). Each run: start, 1 s, 5 s of autoscroll (cursor down every frame), 10 s idle.
Footprint is macOS's physical footprint (Activity Monitor's figure).

Toolkit alone (1,000 rows; the 2 × 100,000 fake entries add ~25 MB to every variant):

| Variant | Idle footprint | CPU while scrolling (one core) | CPU idle | First frame |
|---|---|---|---|---|
| Slint, software renderer | **36 MB** | 96 % | 0 % | 63 ms |
| Slint, Skia software | 37 MB | 96 % | 0 % | 51 ms |
| Slint, Skia (Metal) | 75 MB | 30 % | 0 % | 102 ms |
| Slint, FemtoVG (OpenGL) | 137 MB | 29 % | 0 % | 55 ms |
| egui, wgpu (Metal) | 88 MB | 31 % | 0 % | 116 ms |
| egui, glow (OpenGL) | 150 MB | 16 % | 0 % | 126 ms |

For comparison, today's Tauri build: ~135 MB for the WebKit processes alone.

Where the memory goes: the window's pixel buffers (a 2800×1800 Retina surface is ~20 MB per
buffer; GPU renderers keep several as IOSurfaces), not the toolkit code. The software
renderer's scrolling cost on macOS is mostly the colour conversion when the finished frame is
handed to the system (vImage in the profile), not drawing; key repeat (~30/s) costs about half.

Other platforms: both prototypes build and run on Linux (Ubuntu 22.04 arm64 under Xvfb; every
Slint renderer and egui glow), and both compile for Windows (`cargo check --target
x86_64-pc-windows-msvc`; linking needs a Windows machine or cargo-xwin, not tried).

Binary size (release, stripped): Slint with all renderers 15 MB, software + FemtoVG 9 MB; egui
glow 4.4 MB, wgpu 7.6 MB.

**Decision: Slint.** Its software renderer is the leanest option measured (about a quarter of
the WebKit cost), the renderer is picked at start without code changes (software by default; a
setting can switch to Skia on the GPU for smoother scrolling at ~75 MB), its markup is close to
today's HTML/CSS, and it runs on macOS, Linux and Windows. License: Slint's royalty-free
license for desktop apps (fxfm stays MIT). Its condition: show Slint's `AboutSlint` widget in an
"About" dialog reachable from the top-level menu (or the "Made with Slint" badge on the download
page). The native build gets an About dialog with that widget (phase 6, Help menu), and the
README on GitHub carries the badge from the first native release. The Slint prototype already
shows it (F1, or `SPIKE_ABOUT=1` at start).
To check in phase 4: the softbuffer colour-space cost on macOS, input-method text entry, and
multiple windows.

## Phase 2 results

`crates/backend` (`fxfm-backend`) now holds everything from `src-tauri` that is not Tauri
glue: state, jobs, the search service, folder and volume watching, servers, passwords, audio
output, icons, fonts, clipboard, open with, sync compare, branch view, statistics. The UI
commands are plain functions on `AppState` (`api.rs` and the modules' own); they block, and a
shell runs them off its UI thread. The backend reaches the UI only through `host::Host`
(`emit`, `emit_to`, `run_on_main`, `keys_changed`), set once the shell has started.

`src-tauri` keeps the shell: `main.rs` (`TauriHost`), the menu, quitting, the Fn key monitor,
drag and drop out of the webview, and `commands.rs` with one thin `#[tauri::command]` per
invoke name (same names and arguments as before, so `ui/` is unchanged). Windows, the asset
protocol scope and the opener plugin stay there; `quick_look` and `reveal_file` return what the
shell still has to open.

Checks: the same 234 Rust tests (moved, none lost) pass on macOS; the backend's tests and
`clippy -D warnings` pass on Linux (arm64 container). On Linux the backend still links GTK
(gio, gdk-pixbuf) for icons, SMB and open-with; the native shell will need GTK's main loop or
a replacement there (phase 4 decides).

## Phase 3 results

`crates/ui-model` (`fxfm-ui-model`) holds the UI logic without a toolkit: everything in
`ui/lib.mjs` (sorting, filters, key names and the keymap, command line parsing, locations,
archives, servers, search results, multi-rename, sync, viewer, pack, dialogs, layout…) and,
in `panel.rs`, one panel's state from `ui/panel.js`: location and rows, cursor and cursor keys,
marks (Space, ranges, masks, invert), quick filter, sort, hidden items, folder history
(Back/Forward/jump), quick search, and what Enter does. Listing stays the shell's job:
`start_nav` / `finish_nav` let a shell list off its UI thread, and a newer navigation wins.
It depends on `fxfm-core` only, not on the backend.

Tests: 263 headless tests (the `lib.test.mjs` cases ported, plus new ones for the panel,
which had none). Known differences from the JS, documented in the modules: name collation is
an approximation of `Intl.Collator`, text offsets count chars instead of UTF-16 units, dates
take a UTC offset instead of an IANA zone. Webview-only pieces (CSS strings, the find-files
and sync window bridges) were not ported. The Tauri build is unchanged and still uses `ui/`.

## Phase 4 results

`crates/native` (`fxfm-native`) is the native main window: `ui/main.slint` draws, `app.rs`
holds the state on the UI thread (two `fxfm_ui_model::panel::Panel`s, settings, keymap),
listing and folder sizes run on worker threads and come back through Slint's event loop
(`NativeHost` implements the backend's `Host` the same way). It has the two panels with the
drive bar, header (volume, free space, path), sort tabs, rows with colors by file type and
drawn icons, status line and F-key bar, each shown or hidden by the same settings; keys
through the keymap (TC commands for panels, marking, sorting, hidden files, history, swap and
target = source, refresh, exit), cursor keys, quick search, mouse (click, Ctrl/Shift+click,
double-click, wheel, sort tabs, drives, splitter); session restore and save (folders, cursor,
sort, active side, hidden files, split, window place and size); automatic refresh on folder
changes and on mounted or removed volumes. Commands of later phases say so in a message line.

Keys: Slint reports the text a key types, not the key, and Option text depends on the layout.
On macOS an AppKit event monitor (`physical.rs`) records each key-down's virtual key code (and
the Fn key) before the window sees it, so combos use the physical key as the webview did
(`KeyboardEvent.code`); elsewhere the key is told from its text. Modifier keys pressed alone
also come as key events; they are ignored.

Measured (release build, macOS, Retina, 1259×764 pt window, two folders listed, idle):
physical footprint 76 MB for the whole app (backend included; the search index service is not
started in the native build yet), 0 % CPU idle, binary 11 MB. The Tauri build: ~45 MB for
fxfm plus ~135 MB for WebKit.

Linux: the native crate builds, passes its tests and `clippy -D warnings` (arm64 container).
The GTK question from phase 2 waits for the features that need it (icons, open with, SMB:
phases 5–7); the window itself needs no GTK.

Not yet, by plan: Finder icons (drawn icons only), the drive dropdown and the quick filter
box (phase 6), file operations (phase 5), the search service.

## Phase 5 results

File operations in `crates/native`, with the same texts and flow as the webview's
`ui/dialogs.js`:

- `dialog.rs`: one modal dialog at a time, later ones queue in order. A dialog has lines, an
  optional text field with a selection, buttons with an Enter default, and a key per button
  (F2 Queue). Its answer goes to the continuation it was opened with. Keys follow TC: Enter,
  Escape, Tab / Shift+Tab, Left/Right over the buttons. The questions of a job close when the
  job ends.
- `ops.rs`:
  - F5/F6 with the target filled in and F2 Queue (queued transfers run one after the other in
    the background).
  - F8 / Shift+F8 with the backend's confirmation text (archives, network shares).
  - F7 (nested names, undo removes new folders while they are empty) and Shift+F4.
  - Rename (F2 / Shift+F6, a path moves the entry) and F4 edit.
  - Ctrl+Z undo of the last local move, Trash delete, rename or new folder.
  - Clipboard: copy and cut files (Finder can paste them), paste (copies into the same folder
    get Finder's "name copy"), copy names and full names.
  - Mark and unmark by mask.
  - Exit asks while operations run.
  - Jobs: the progress window shows after 300 ms (F2 Background, Cancel). The conflict
    question has seven answers; Rename suggests "name (2).ext". The error question offers
    Retry, Skip, Skip all and Cancel, plus Delete permanently when the Trash refused. Background
    jobs and the queue appear in a strip above the F-keys (a click brings the window back,
    × drops the queue).
- `dnd.rs`: a drag out of a panel is the backend's native drag (the drag code moved from
  `src-tauri` to `fxfm_backend::dragdrop` and both shells call it). Files dropped on the window
  (from Finder or the other panel) open the Copy question (Shift: Move) for the panel or the
  folder row under the pointer. Drops come through Slint's winit event hook
  (`unstable-winit-030`), and the pointer position through AppKit.

Not yet:
- Open with: needs the context menu (phase 6).
- Server targets: the message says so (phase 7).
- Dragging out on Linux: the backend's GTK drag needs a GTK widget, and the native window is
  winit.
- Dropping fxfm's own archive or server entries back on a panel: file promises carry no paths.

## Phase 6 results

The rest of the main window in `crates/native`, with the webview's texts and keys:

- `popup.rs`: one popup menu with up to four levels of submenus. Keys: Up/Down/Home/End,
  Enter or Right opens a submenu, Left/Escape close a level, accelerator letters pick.
- `menus.rs`: the drive menu (Alt+F1/F2, a click on the drive combo), folder history
  (Alt+Down) and the right-click menu (Shift+F10, right click), including Open with (apps
  listed off the UI thread), Quick Look and Show in Finder. Items switched off in Options stay
  hidden.
- `menubar.rs`: the menu bar from the keymap (`fxfm_ui_model::menubar`, shared with the Tauri
  shell), with each command's keys. On macOS it is the native menu bar with About and Quit
  in the app menu. Rebuilt when keys or the Alt/Ctrl mapping change.
- `fields.rs`: the quick filter (Ctrl+S, "n of m") and the command line (Enter runs the
  command in Terminal in the active folder; keys the line does not use go to the panel).
- `hotlist.rs`, `hotcfg.rs`: Ctrl+D with submenus, Add current dir and Configure… (the TC
  "Change directory menu": tree list, ↑/↓ and Alt+Up/Down, Add Item/Add submenu/Delete/Change
  Title, Command with a folder picker, Target path, the hide character and double click).
- `kbcfg.rs`: Configuration > Keyboard (keys per command with ×, Add key… waits for a key and
  asks before taking one from another command, Alt/Ctrl keys, quick search keys, conflicts
  with macOS, Reset to TC defaults); saved at once.
- `optcfg.rs`, `colorcfg.rs`: Configuration > Options: Editor (F4), Colors (wells, Example
  box, "Define colors by file type" with Add/Edit/Delete/Move), View, Right-click menu and
  Audio output. OK saves and applies.
- Help > Keyboard shortcuts as a table dialog; About with `AboutSlint`.
- `pickers.rs`: the system's pickers. macOS: `rfd` for folders and apps (already in the tree
  through the Tauri dialog plugin) and the shared color panel, whose changes apply at once as
  the webview's color well does. Linux: GTK's file chooser and color dialog on one GTK thread
  of our own (GTK must stay on the thread that initialized it, and rfd's GTK thread is
  private).

Not yet:
- Options > Storage: moving saved passwords needs the master password dialogs (phase 7).
- Options > Search: with Find files (phase 8).
- Dragging rows in the hotlist and file type dialogs (the keys and buttons reorder).

## Phase 7 results

Archives and servers in `crates/native`, with the webview's texts and keys:

- `archive.rs`: the password question for encrypted archives. A listing or a job (copy out,
  F3, F4) that needs a password asks, then runs again; a wrong one asks again. Alt+F5 Pack
  files: target name, format, ZIP encryption (AES-256 or ZipCrypto, the password typed
  twice), "already exists" with Add to archive / Overwrite / Cancel; afterwards the cursor
  is on the new archive. F4 on a file in an archive or on a server: a changed copy is offered
  for upload, with the conflict question. At start: edited copies a previous session did not
  upload (Keep / Show / Discard).
- `connect.rs`: the connect flow (busy note with Cancel after 250 ms, host key question,
  password or passphrase with Save password, master password). It also has the password form
  that these questions, Encrypt… and Storage use: up to three hidden fields and an error
  line that keeps the form open.
- `srvcfg.rs`, `srvedit.rs`: Ctrl+F Connect to server. Groups up to three levels: ←/→ close
  and open a group, Alt+arrows move the entry and change its group, Delete deletes it. The
  side buttons are Connect, Disconnect (a mounted share), New connection…, New URL…,
  Duplicate entry…, New group…, Edit…, Delete, Encrypt… and Help. The entry editor shows
  only the fields the protocol uses. For SMB it has Browse… and Shares…, for SFTP/SCP
  Choose…/Import… of a key file. The typed password goes to the keychain or the vault after
  the list is saved.
- `servers.rs`: SMB shares marked "Connect at startup" are mounted at start. Disconnect and
  Ctrl+Shift+F send the panels home or to the server's local folder. "Connection lost" offers
  Reconnect. Servers are connected before a job or a hotlist item uses them. The drive bar
  and menu list the saved shares, mounted or not; the drive menu also has Network (computers
  sharing files, their saved shares, or a new one) and the saved servers. On a server the
  drive box shows its name and address.
- `storage.rs`: Options > Storage (Portable / System, Apply with the master password the
  move needs).

Verified on screen against a throwaway SFTP server on 127.0.0.1 (Docker): connecting from
Ctrl+F and from the drive menu, the host key and password questions, copying to the server,
Ctrl+Shift+F, Pack files with and without encryption, and the archive password.

Not yet:
- Enter on an archive that is on a server (the webview downloads it first).
- The connection buttons in the drive bar (Change attributes came in phase 8).
- Delete on a mounted share in the drive menu; dragging rows in Ctrl+F; resizing Ctrl+F.
- SMB mounting, Browse… and Shares… are written but not tried against a real share.

## Phase 8 results

The secondary windows in `crates/native`, with the webview's texts and keys. With them every
command of the keymap runs in the native shell; none answers "Not in the native build yet".

- `viewer.rs`, `ui/viewer.slint`: the F3 viewer as its own window. Text (tabs expanded,
  1/2/3 for UTF-8, windows-1250, ISO-8859-2), hex for binary files, images (HEIC through
  `sips` on macOS), PDF with an Open in Quick Look button. Ctrl+F find with Enter / Shift+Enter,
  scrolling both ways, Escape / F3 / Ctrl+W close. Files in archives and on servers are viewed
  from a copy, with a password question when one is needed.
- `player.rs`: F3 on an audio file plays it in a strip above the job strip (pause, seek,
  volume, close); F3 on the playing file and Escape stop it.
- `tools.rs`, `ui/tools.slint`: Statistics (the processes' memory and CPU, refreshed every
  second), Background operations (running and queued jobs: Show, Cancel, Remove, Up, Down) and
  Change attributes (octal field and the 3×3 boxes; servers through `remote::chmod`).
- `results.rs`: a panel can show a results list (`search:results`). Enter goes to an item's
  folder with the cursor on it, Backspace back to the folder the list came from, a refresh
  drops the items that are gone, commands that need a folder say so. Ctrl+B Branch view lists
  every file below the folder; Ctrl+B again (or Escape while reading) stops or goes back.
- `menus.rs`: Copy network path (Windows / Mac) for files on SMB shares.
- `mrename.rs`: Multi-rename (Ctrl+M) with masks, search and replace, case, counter, names
  from a file, presets (the webview's format), the live preview and Undo last rename.
- `find.rs`, `ui/find.slint`: Find files (Alt+F7) as its own window, with the first-run index
  question, name search over the index or the current folder, containing text with TC's
  options, sortable columns and Shift/Cmd selection. Enter goes to a result (a vanished one
  is dropped from the index), F3 views or plays it, Ctrl+Enter feeds the selection to the
  panel; Commands → Feed to listbox takes the open or last window's rows.
- `syncdirs.rs`, `ui/sync.slint`: Synchronize dirs as its own window: modes, per-row
  directions (arrows, Shift+arrows, Space, a click on the symbol), Show filter, sorting; the
  copies and Trash moves run as normal jobs in the main window after a confirmation, with
  "File exists" answered Overwrite all, then the folders are compared again.
- `optsearch.rs`: Options > Search (index on/off, volumes, exclusions, archives, timing,
  blocked folders, Rebuild index).

Learned: calling `show()` on a Slint window that is already shown stops it repainting (winit
backend, macOS). A shown window is brought forward with winit's `focus_window` instead.

Verified on screen in a test instance (temporary HOME): the viewer modes, audio play and stop,
Statistics, Change attributes, Branch view, Multi-rename with Start, Find files (current
folder search, Enter, F3, Feed to listbox), Synchronize dirs (compare, copy both ways with an
overwrite, compare again) and the Options > Search section.

Not yet:
- Find files: resizing and hiding columns, the kept window size and sort, mounting a saved
  SMB share for a result on an unmounted volume (it says the volume is not mounted).
- Synchronize dirs: its options and size are kept for the session only.
- Background operations, Copy network path and the index options that build or rebuild the
  index were not tried with real jobs, shares or a full index.
