# What am I missing — report (2026-12-31)

Target: fxfm local `rust-only` at `24778da` (0.1.43, unreleased), the native Slint build that GitHub
releases ship since 0.1.42. Evidence routes are in WHATAMIMISSING_NOTES.md. Previous report:
2026-12-25 (12 gaps), reconciled below.

## Gaps

| # | Gap | Why it matters | Impact | Effort | Confidence | Fix via |
|---|---|---|---|---|---|---|
| 1 | **Linux amd64 package never started** (known — 2026-12-25 gap 4). 0.1.42 amd64 was published without a run; Rosetta stops the container. | Most Linux users are on amd64; a package that does not start would be found by them. | high | small | high | prove (run on a real amd64 PC or an amd64 CI runner) |
| 2 | **README screenshots out of date** (new). `servers.png` is from the webview build (2026-11-27); `fonts.png` predates Options as pages. | The front page shows a UI the release no longer has; promised before the next release. | medium | trivial | high | polish |
| 3 | **ROADMAP still describes the webview** (new). ROADMAP.md:26, :38 ("JavaScript strings"), :46 (GTK drag "from the page's mouse press"); native has no JavaScript and no Linux drag-out. | Limits listed are wrong; the real Linux drag limit is missing from the Linux section. | medium | trivial | high | polish |
| 4 | **Tauri shell and `ui/` not removed** (known — 2026-12-25 gap 2, narrowed: releases are switched). Spec phase 10; `src-tauri` is a workspace member; DEVELOPMENT.md:22-24, :42 document it. | Every build and `cargo test --workspace` still compiles a shell nobody ships; docs point developers at it. | medium | medium | high | decide (owner: when), then defrag |
| 5 | **Linux: no drag-out to other apps** (known — gap 5; MANUAL now states the limit). `dnd.rs:9-11`. | Parity loss against the webview build on Linux. | medium | medium | high | evolve |
| 6 | **Linux: PDF in F3 shows only a button** (known — gap 8). MANUAL.md:313; `pdf.rs` macOS only. | Parity loss on Linux. | medium | medium | high | evolve |
| 7 | **VoiceOver never tried** (known — gap 7, narrowed: roles and labels exist). ROADMAP.md:7. | Labels may read wrong or not at all; only a real screen reader shows it. | medium | small | high | prove (manual) |
| 8 | **Checks only possible on real servers** (known — gap 9): Keychain, SMB domain/Kerberos, file-promise names. | Unverified paths on real networks. | medium | small | moderate | prove (manual) |
| 9 | **RAR and UDF ISO cannot be read** (known — gap 10). RAR waits for the owner's choice. | Common archives and Windows install ISOs open elsewhere only. | medium | medium | high | decide (RAR), evolve (UDF) |
| 10 | **Two SFTP tests flaky under load** (known — gap 6). Passed today (15 of 15); not reproduced, unchanged since 0.1.22. | A red run before a release or a hidden timing bug. | medium | small | moderate | polish |
| 11 | **Open ROADMAP items** (known — ROADMAP): server thumbnails; Find text in other code pages, hex, inside archives. | TC has them; listed as next. | nice | medium | high | evolve |
| 12 | **App-level UI flows have no automated tests** (known — gap 11). | Key handling and dialog regressions are found by eye. | nice | large | high | prove |
| 13 | **In-app help covers keys only** (known — gap 12). | Sync, Branch view, Undo, archives, Thumbnails are explained only in MANUAL. | nice | small | high | evolve |

## Dimension results

- Product / feature: gaps 5, 6, 9, 11.
- User journey: gap 13.
- Robustness: gaps 10, 12.
- Security / privacy: none found (see notes).
- Ops / deploy: gap 1.
- Docs / content: gaps 2, 3.
- Accessibility / performance: gap 7; performance none found (idle 100-117 MB).
- Promised-but-undone: gap 4 (spec phase 10); gap 8 (ROADMAP checks).
- Lifecycle drift: none new. 0.1.43's 18 commits had an independent review (fixes in `24778da`); its
  three low findings (regex backtracking limit stops a block, overlapping matches hidden, archive
  thumbnail key without the archive's mtime) are defects, routed to polish, not gaps.

## Closed or changed since 2026-12-25

- Gap 1 (MANUAL/DEVELOPMENT describe the webview): fixed in MANUAL; the rest is gap 3 (ROADMAP) and
  gap 4 (DEVELOPMENT's Tauri sections, which go with the shell).
- Gap 2 (native build not switched): releases switched in 0.1.42; removal is gap 4.
- Gap 3 (commits without review): reviewed before 0.1.42 and again for 0.1.43.
- Gap 4 (Linux unverified): narrowed to amd64 (gap 1); the packages now include `zstd-sys`.
- Gap 7 (no screen-reader surface): roles and labels added; only the VoiceOver check is left (gap 7).

## By design (not gaps)

- Listing a single `.bz2/.xz/.zst` decompresses it once to learn the size.
- Not notarized; English-only UI (owner decisions).

## Totals

Unique gaps: 13.
- By impact: high 1, medium 9, nice 3.
- New 2 (2, 3); known 11.
- Primary dimension: product 4, docs 2, robustness 2, ops 1, accessibility 1, promised 2, journey 1.
