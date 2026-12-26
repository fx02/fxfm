# What am I missing — notes (2026-12-25)

Target: fxfm local `rust-only` at `ae733c1` (0.1.41, tag `v0.1.41` plus later commits), focus on the
native Slint shell (`crates/native`) that is about to replace the Tauri/webview build. Public clone
fx02/fxfm `main` at `505fa1e` (0.1.40); latest GitHub release v0.1.37 (Tauri), from `gh release list`.
Previous report: 2026-11-27 (9 gaps, Tauri build), reconciled in the report.

## Sources read

- Plan of record: `docs/superpowers/specs/2026-12-04-rust-native-ui-design.md` (phase 10: parity, review,
  switch releases to native, remove `ui/` and Tauri).
- `README.md`, `docs/MANUAL.md`, `docs/DEVELOPMENT.md`, `docs/ROADMAP.md` (Next and open sections).
- `docs/superpowers/critique/2026-12-18-native-ui/UI_CRITIQUE_REPORT.md` (G1 accessibility).
- Native sources: `crates/native/src/*.rs`, `crates/native/ui/*.slint`.
- Git: commits since the 0.1.40 bump `6a4f0f5` (24), the last review-fix commit `5005b82`.

## Evidence routes per gap

1. Docs describe the webview build: MANUAL.md:32 (WebKitGTK 4.1 requirement), :289 (Statistics lists
   WebKit processes), :295 (PDF in a WKWebView iframe); DEVELOPMENT.md:16-17 ("not released"). Route 2:
   `scripts/linux/native-deb.sh` Depends has no WebKitGTK; `crates/native/src/tools.rs` Statistics
   samples fxfm's own process; `crates/native/src/viewer.rs` draws PDF pages (macOS) itself.
2. Linux drag-out: MANUAL.md:272 promises dragging into other applications with no Linux exception.
   Route 1: `crates/native/src/dnd.rs:9-11` ("Dragging out to other apps is macOS only"). Route 2:
   no GTK drag source in `crates/native` (`grep -n "drag_begin\|gtk" crates/native/src`).
3. Switch not done: spec line 69-70. Route 1: `gh release list` (v0.1.37 Latest, Tauri). Route 2:
   `src-tauri/` and `ui/` still in the tree and still packaged by `scripts/build-macos.sh`.
4. Unreviewed changes: `git log 5005b82..HEAD` = 23 commits after the last review fixes, including a new
   C dependency (`zstd`, d18efe6), GTK init/pump on Linux (9d78f69), archive kind from content (ae733c1).
   Spec phase 10 and the project rule require an independent review before a release or push.
5. Linux unverified: ROADMAP "Linux" (containers only); amd64 smoke cannot run on Apple silicon
   (DEVELOPMENT.md:44); the Linux packages were built before d18efe6 added `zstd-sys` (C).
6. Flaky SFTP tests: earlier session, 3 runs of `cargo test -p fxfm-core`, `sftp_file_ops_roundtrip`
   and `stalled_server_times_out` (crates/core/src/remote/sftp.rs:1214, :1342) failed in two; today's
   run passed (492 passed). Not reproduced on demand.
7. Accessibility: `grep -c accessible- crates/native/ui/*.slint` = 0; ROADMAP Next; critique G1.
8. Linux PDF: MANUAL.md:295 "On Linux the native build shows only the Quick Look button"; the webview
   build showed the PDF (WebKitGTK iframe). Route 2: `crates/backend/src/pdf.rs` is macOS-only
   (CGPDFDocument).
9. Real-server checks: ROADMAP "Servers", "SMB shares", "Drag & drop".
10. RAR / UDF: ROADMAP "Disc images and archives"; RAR decision asked twice, unanswered.
11. UI-flow tests: `crates/ui-model` 268 tests and 31 tests in `crates/native/src`, but `app.rs`
    (key dispatch, dialogs, panels) is covered only by screen tests run by hand.
12. In-app help: native Help has About, Keyboard shortcuts (`cm_help_keys`, app.rs:1199) and Statistics;
    the rest is only in MANUAL.

## Dimensions with no supported gap

- Security / privacy: none found. Checked: no new secret handling since the 0.1.40 publish scan; the new
  `zstd` crate is the crates.io binding; archive content sniffing reads at most 512 bytes plus a 66 KB tail.
- Performance: native idle 103-135 MB measured in smoke tests (was ~400 MB in the webview build).
  Listing a `.bz2/.xz/.zst` decompresses it once (documented in MANUAL, by design).
