# What am I missing — report (2026-12-25)

Target: fxfm local `rust-only` at `ae733c1` (0.1.41), the native Slint build that is to replace the
Tauri build. Evidence routes are in WHATAMIMISSING_NOTES.md. Previous report: 2026-11-27 (Tauri
build, 9 gaps), reconciled below.

## Gaps

| # | Gap | Why it matters | Impact | Effort | Confidence | Fix via |
|---|---|---|---|---|---|---|
| 1 | **Docs still describe the webview build** (new). MANUAL names WebKitGTK 4.1 as a Linux requirement (MANUAL.md:32), lists WebKit processes under Help → Statistics (:289) and describes the PDF iframe (:295); DEVELOPMENT calls the native shell "not released" (:16). The native packages carry none of that. | Once the native build is published, the install and help text are wrong for every reader. | high | small | high | polish |
| 2 | **Native build not switched in** (new, promised). Spec phase 10: "switch releases to the native build, remove `ui/` and Tauri". The latest GitHub release is v0.1.37 (Tauri); `src-tauri/` and `ui/` are still built. Absorbs the 2026-11-27 gap 1 (release lag). | Users get a build three weeks behind; two shells must be kept in step (today's archive change had to be mirrored into `ui/lib.mjs`). | high | medium | high | release (owner decides when) |
| 3 | **23 commits since the last independent review** (new, lifecycle drift). After `5005b82`: parity features, Linux packaging with a GTK pump, a new C dependency (`zstd`), archive kind taken from content. | The project requires a review before a push or release; none of these were read by a second reviewer. | high | small | high | prove (independent review) |
| 4 | **Linux native build unverified on a real desktop** (known — ROADMAP "Linux", narrowed). amd64 never ran (Rosetta stops the container); the packages predate the `zstd-sys` C dependency. | A broken amd64 package or a failing cross build would surface only after publishing. | medium | small | high | prove (rebuild, run on a real amd64 PC) |
| 5 | **Linux: no drag-out to other apps** (new). MANUAL.md:272 promises it with no exception; `crates/native/src/dnd.rs:9-11` says macOS only. The webview build had it. | Parity loss on Linux, and the manual over-promises. | medium | medium | high | evolve (or document the limit, see gap 1) |
| 6 | **Two SFTP tests flaky under load** (new). `sftp_file_ops_roundtrip`, `stalled_server_times_out` failed in 2 of 3 runs on 2026-12-23, passed today. | A red run before a release, or a real timing bug hidden as flakiness. | medium | small | moderate | polish |
| 7 | **No screen-reader surface** (known — ROADMAP Next, critique G1). Zero `accessible-*` in the native UI. | VoiceOver/Orca users cannot use fxfm. | medium | large | high | evolve |
| 8 | **Linux: PDF in F3 shows only a Quick Look button** (new). MANUAL.md:295; `pdf.rs` is macOS-only. The webview build rendered PDFs on Linux. | Parity loss on Linux; "Quick Look" means nothing there. | medium | medium | moderate | evolve |
| 9 | **Checks only possible on real servers** (known — ROADMAP): SMB domain, Kerberos, Shares, Keychain, promise drops. | Unverified paths on real networks. | medium | small | moderate | prove (manual) |
| 10 | **RAR and UDF ISO cannot be read** (known — ROADMAP). RAR waits for the owner's choice of library or external tool. | Common archives (RAR, Windows install ISOs) open with another app only. | medium | medium | high | decide (RAR), evolve (UDF) |
| 11 | **App-level UI flows have no automated tests** (known — 2026-11-27 gap 5, narrowed). 268 UI-model and 31 native tests exist; `app.rs` dispatch and dialogs are checked only by hand-run screen tests. | Regressions in key handling or dialogs are found by eye. | nice | large | high | prove |
| 12 | **In-app help covers keys only** (known — 2026-11-27 gap 9). | Sync, Branch view, Undo, archives are explained only in MANUAL. | nice | small | high | evolve |

## Dimension results

- Product / feature: gaps 5, 8, 10.
- User journey: gap 12; first run and error strips were checked in the 2026-12-18 critique fixes.
- Robustness: gaps 6, 11.
- Security / privacy: none found (see notes).
- Ops / deploy: gaps 2, 4.
- Docs / content: gap 1.
- Accessibility / performance: gap 7; performance none found (native idle 103-135 MB).
- Promised-but-undone: gap 2 (spec phase 10); 9 (ROADMAP checks).
- Lifecycle drift: gap 3.

## Closed or changed since 2026-11-27

- Gap 4 (content search): shipped, also in the native Find files.
- Gap 8 (tests share the WebKit storage): not applicable to the native build (no webview).
- Gap 1 (release lag): folded into gap 2.
- Gaps 5, 6, 7, 9: still open, carried as 11, 7, 9, 12.

## By design (not gaps)

- Listing a single `.bz2/.xz/.zst` decompresses it once to learn the size.
- Not notarized; English-only UI (owner decisions).

## Totals

Unique gaps: 12.
- By impact: high 3, medium 7, nice 2.
- New 6 (1, 2, 3, 5, 6, 8); known 6.
- Primary dimension: product 3, ops 2, robustness 2, docs 1, accessibility 1, promised 1, lifecycle 1, journey 1.
