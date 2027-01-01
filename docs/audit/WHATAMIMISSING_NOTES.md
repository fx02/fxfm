# What am I missing — notes (2026-12-31)

Target: fxfm local `rust-only` at `24778da` (0.1.43, unreleased; 18 commits after tag `v0.1.42`).
Since 0.1.42 the GitHub releases ship the native Slint build (`crates/native`). Previous report:
2026-12-25 (12 gaps, at `ae733c1`), reconciled in the report.

## Sources read

- Plan of record: `docs/superpowers/specs/2026-12-04-rust-native-ui-design.md`, phase 10 (lines 69-70:
  switch releases to native, remove `ui/` and Tauri).
- `README.md`, `docs/MANUAL.md`, `docs/DEVELOPMENT.md`, `docs/ROADMAP.md` (Next and open sections).
- `crates/native/src/*.rs` (dnd, viewer, hotcfg, connect, app), `Cargo.toml` workspace members.
- Git: `git log v0.1.42..HEAD`, the last commit of each screenshot, `crates/core/src/remote/sftp.rs` history.
- Independent review of 0.1.43 (`review-0145.md` in the session scratchpad): lows L1, L2, L5 left open.

## Evidence routes per gap

1. ROADMAP still describes the webview: ROADMAP.md:26 and :38 ("the JavaScript strings it passed
   through"), :46 ("Drag out starts a GTK drag from the page's mouse press"). Route 2: the native shell
   has no JavaScript (`grep -rln javascript crates/native/src` finds nothing), and `crates/native/src/dnd.rs:11`
   says dragging out to other apps is macOS only. MANUAL.md:53 already says so for Linux.
2. README screenshots out of date: `docs/screenshots/servers.png` last changed 2026-11-27 (webview build);
   `fonts.png` 2026-12-25, before Options became pages (`bd54305`, forms.slint last changed 2026-12-30).
   Route 2: README.md:12 and :14 show both. The 0.1.42 hand-over promised a native servers shot before the
   next release.
3. Tauri shell not removed: spec lines 69-70. Route 1: `src-tauri/` and `ui/` exist, `Cargo.toml:3` keeps
   `src-tauri` as a workspace member. Route 2: DEVELOPMENT.md:22-24 and :42 still describe the Tauri
   shell and `scripts/build-macos.sh` (`cargo tauri build`).
4. Linux amd64 never run: DEVELOPMENT.md:46 (amd64 smoke does not run on Apple silicon); the 0.1.42
   amd64 package was published without a start. ROADMAP.md:44-45 (containers only).
5. Linux drag-out: `crates/native/src/dnd.rs:9-11`; MANUAL.md:53-54 ("not yet out of fxfm into other apps").
6. Linux PDF: MANUAL.md:313 ("On Linux the viewer shows only that button"); `crates/backend/src/pdf.rs`
   is macOS only. The webview build rendered PDFs on Linux.
7. VoiceOver never tried: ROADMAP.md:7 ("still to do: a check with VoiceOver itself").
8. SFTP tests: no change to `sftp.rs` since 0.1.22; `cargo test -p fxfm-core sftp` passed today (15),
   the two failures of 2026-12-23 were not reproduced.
9. Real-server checks: ROADMAP.md:21 (Keychain), :24 (domain login), :42 (file promise name).
10. RAR / UDF: ROADMAP.md:29, :31.
11. ROADMAP open items: server thumbnails (:6), Find text encodings/hex/inside archives (:16).
12. UI-flow tests: `app.rs` dispatch and dialogs are checked only by hand-run screen tests (48 native
    unit tests, 269 ui-model tests).
13. In-app help: native Help offers About, Keyboard shortcuts (`cm_help_keys`, app.rs:1242) and
    Statistics; Sync, Branch view, Undo, archives, Thumbnails are in MANUAL only.

## Dimensions with no supported gap

- Security / privacy: none found. Passwords in `connect.rs` are `Zeroizing<String>`; no new secret
  handling since the 0.1.42 publish scan; thumbnails of archive entries go through `materialize` and the
  temp copy is removed (`thumbview.rs` test `pictures_come_out_of_archives_and_the_copy_goes`).
- Performance: native idle 100-117 MB in the 0.1.43 smoke tests; the thumbnail cache is bounded
  (48 MB, 4000 entries).
