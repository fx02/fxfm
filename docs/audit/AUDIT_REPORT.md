# fxfm audit report (2026-11-26, updated by the polish pass)

Target: `main` after 0.1.13 (`8d569b7`). Source: the whole-repo audit of 2026-11-25 (three
independent reviews: core crate, Tauri layer, UI) plus a lead recheck of findings 1–5 in the code.
Assumed load: one user on one Mac, folders with 50k+ items, multi-GB files, flaky servers/shares.
Scales: shared lifecycle scale (severity, effort, risk).

## Polish pass 2026-12-31 (native UI, 0.1.43 candidate)

Baseline `24778da` (see AUDIT_NOTES.md). Three independent read-only reviews (native core files,
native dialogs, docs against the native build) and one review of the new archive code
(`47712da..2b8eac1`). Findings verified in the code before each fix.

| # | Finding | Severity | Status | Evidence |
|---|---|---|---|---|
| P1 | With both panels in thumbnails, one panel's fetch dropped the other's queued pictures | high | **fixed** | `thumbview.rs` keeps keys the other panel shows (`62d0b53`) |
| P2 | F2 queue started the next item (or went idle) while a server connection was asked for; a refused connection never called back | high | **fixed** | `ops.rs` queue continues only from `then`; refused connect reports back (`da7af6e`) |
| P3 | Master password form (Options → Storage) did not get the keys | high | **fixed** | focus order in `app.rs` (`d8c0cda`) |
| P4 | DEVELOPMENT Build / Linux packages described the Tauri build | high | **fixed** | `6ada8d1` |
| P5 | RAR hard-link / file-copy entries resolved against the process cwd (copy or chmod of user files) | high (security) | **fixed** | `extract_with_base` into a temp tree (`7bb7231`) |
| P6 | UDF: a symlink's extents could request far more memory than the image (abort); directory buffers multiplied with depth | high | **fixed** | `read_extents` limit, recursion after drop (`4cc8761`) |
| P7 | Ctrl+Z undid whichever operation was last when answered | medium | **fixed** | `undo_seq` (`6441239`) |
| P8 | A finished job cleared marks in the folder the panel showed by then | medium | **fixed** | `Job.source_at` (`661ebb7`) |
| P9 | Marking several folders sized only the last | medium | **fixed** | per-panel size queue (`03ccdb3`) |
| P10 | Dragging 50k marked items was O(n·m) on the UI thread | medium | **fixed** | sets in `dnd.rs`, `results.rs` (`2e8dc3a`) |
| P11 | F3 decoded images (and HEIC via sips) on the UI thread | medium | **fixed** | worker decode, test `decode_image_gives_rgba_pixels` (`b231393`) |
| P12 | Shares… reused a typed password for another host and never asked again after a wrong one | medium | **fixed** | keyed by `user@host:port`, forgotten on failure (`b237494`) |
| P13 | Synchronize dirs: Stop did nothing while the jobs ran | medium | **fixed** | `w.job` / `w.stopping` (`b616af6`) |
| P14 | MANUAL listed HEIC for Linux | medium | **fixed** | `6ada8d1` |
| P15 | Unsafe RAR link aborted the whole extraction; DOS attributes read as Unix types | medium | **fixed** | `7bb7231`, test `rar_mode_ignores_dos_attributes` |
| P16 | Ctrl+PgDn inside an archive blocked the UI thread and asked no password; a non-archive server copy stayed tracked | medium | **fixed** | `ed04f9f` (the whole server file is still downloaded before the check) |
| P17 | Archive text search: O(n²) grouping; NOT containing listed unread entries | medium | **fixed** | `9ab4bc2` (one extract pass per duplicate base name remains, `shortcut:` in code) |
| P18 | color() panicked on non-ASCII values | nice | **fixed** | test `color_takes_hex_and_never_panics` (`bacc842`) |
| P19 | Paste-copy names and F7's "new folder" check ignored hidden/filtered items | nice | **fixed** | `raw()` (`1b68020`) |
| P20 | Save password tick reset after a wrong password | nice | **fixed** | `1487ce9` |
| P21 | Webview leftovers in MANUAL/ROADMAP; ISO descriptors after the terminator; embedded UDF sizes; RAR missing-volume message | nice | **fixed** | `df4394a`, `4cc8761`, `92ef233` |
| P22 | F3 on a server file gives no feedback while it downloads | nice | deferred | UX; route: evolve |
| P23 | A tab whose listing failed loses its location | nice | deferred | route: polish |
| P24 | Multi-rename failures are dropped once its window is closed; a partial Undo cannot be retried | nice | deferred | route: polish |
| P25 | OK with an empty mask in the colour rule dialog does nothing visible | nice | deferred | route: polish |
| P26 | `FXFM_KEYLOG` (debug only, opt-in) logs typed characters | nice | deferred | only with the variable set; route: polish |

## Status

| # | Finding | Severity | Effort | Status | Evidence |
|---|---|---|---|---|---|
| 1 | F3 rendered any `*.pdf` (HTML too) in a page whose asset protocol could read the whole disk | blocker (security) | small | **fixed** | `viewer.rs` checks `%PDF-`; asset scope empty, `open_viewer` allows only the viewed file; test `pdf_needs_the_pdf_header` |
| 2 | A server-listed name with `/` (`../x`) wrote outside the copy target / deleted outside the folder | blocker (security) | small | **fixed** | `remote/transfer.rs` `unsafe_name` in Downloader and Remover; test `unsafe_listed_names_never_reach_outside` (fails without the fix) |
| 3 | Names differing only in case overwrote each other in staging; a move then deleted both originals; a 7z rewrite swapped content | critical (data loss) | small | **fixed** | `archive/read.rs` Sink refuses an existing file not written under the same name; Downloader refuses an existing target; tests `extract_refuses_names_that_differ_only_in_case`, `names_differing_only_in_case_are_not_written_over_each_other` |
| 4 | SFTP replace without posix-rename removed the target first; a failing rename lost it and the `.part` | critical (data loss) | small | **fixed** | SFTP moves the target to a backup first and restores it; `put_part` keeps the `.part` when the target is gone; `sftp_file_ops_roundtrip` (real local sftp-server) extended |
| 5 | F4 stamp read after the download: a file changing during the copy uploaded over newer data without a conflict | critical (data loss) | trivial | **fixed** | `editwatch.rs` stamps before and after; test `a_file_changed_during_the_copy_is_a_conflict_on_upload` (fails without the fix) |
| 6 | Paste into the own folder ignored hidden/filtered names for "x copy" | high | trivial | **fixed** | `dialogs.js` uses `dst.raw` |
| 7 | Alt+Left twice quickly dropped a history entry (superseded `go` reported ok) | high | trivial | **fixed** | `panel.go` returns `{ok:false, superseded:true}` when overtaken; startup fallback ignores superseded |
| 8 | A refresh-style `go` (after F2/F7/pack/multi-rename) cancelled a navigation the user had started | medium | trivial | **fixed** | `panel.go` with `refresh` does nothing while a user navigation is pending |
| 9 | Disconnect cleanup could delete an edit saved during the hash | medium | small | **fixed** (0.1.17) | `editwatch.rs` rechecks size/mtime under the lock and again right before removing the folder |
| 10 | Cancel while connecting ignored before the attempt is registered | medium | small | **fixed** (0.1.17) | `remote.rs` `connect` registers the attempt for the whole flow and clears it at the end |
| 11 | Moved data not fsynced before the source is deleted | medium | small | **fixed** (0.1.17) | `ops::sync_tree` on staged items before the move out of an archive/server stage |
| 12 | Paste into the own folder ran one job per item and Cancel did not stop it | medium | trivial | **fixed (partly)** | the loop stops on cancel/failure; each job still refreshes both panels |
| 13 | `clipboard_write` / `start_drag` stat files on the main thread (dead share freezes the UI) | medium | small | **fixed** (0.1.17) | both commands async; the checks run on a blocking thread |
| 14 | One watcher thread per F4 copy from an archive, never released | medium | medium | **fixed** (0.1.18) | one shared `notify` watcher for all copies (each copy's folder added and removed), events routed by path |
| 15 | Cross-device move deletes files that appeared in the source during the copy | medium | small | **fixed** (0.1.17) | `ops::remove_moved` deletes only copied names, keeps files changed after the copy and non-empty folders; test `cross_device_move_keeps_what_changed_or_appeared_meanwhile` |
| 16 | Drive menu / Open with menu could open on top of a dialog | medium | trivial | **fixed** | `topModal()` check after the await |
| 17 | Copy name on a results list copied the shown path | nice | trivial | **fixed** (0.1.13) | `dialogs.js` copyNames |
| 18 | Multi-rename preview and drag start are O(n²) with many marked items | medium | small | **fixed** (0.1.17) | per-folder Set of name keys (50k names: ~0.1 s), Map by name in drag start |
| 19 | Archive edits are quadratic on big trees | medium | medium | **fixed** (0.1.18) | `Plan` path index (BTreeSet + file set), runs of deletes in one pass, hard-link check skipped without links; `Planned` sorted set and ranged `merge` in vfs/transfer; tests `batched_deletes_match_one_by_one`, `many_edits_on_a_big_plan_are_fast` (40k edits: 0.4 s debug) |
| 20 | Duplicate UI helpers (`el` ×9, `cycleFocus` ×6, `frame`/`message` ×3, three popup menus) | nice | small | **fixed** (0.1.18) | `ui/dom.js` (`el`, `cycleFocus`, `cycleIn`, `frame`); `message` exported from dialogs.js; the popup menus stay separate (the drive menu has its own keys and start row) |

Also fixed with the Synchronize dirs work (0.1.10): case-insensitive name matching in the
comparison (a server's `README` and a local `readme` copying over each other) and the shared
comparison stop flag.

## Not read in the audit

Search/index (`search/`), audio, NetBIOS/dns-sd in `smb.rs`, the drag image drawing, SFTP/FTP
connect, auth and certificate handling, `config.js`, `colors.js`, the server editor in
`servers.js`, `viewer.js`.

## Polish pass (2026-11-26, after 0.1.16)

Baseline: `fb54db4` (0.1.16), all checks passing (clippy, cargo test 207 + 455, node 237).
Self-review of the newest work found one test-policy defect: the Undo Trash round-trip test
ran by default and touched the user's Trash; it is now `#[ignore]` like the existing Trash test.
Dimensions: correctness, security, tests and performance above; dependencies — `objc2-foundation`
(already in the lock file) added to the core crate for Undo, approved; documentation — README
updated for Undo, clipboard keys, sync Show/picking; dead code — none found beyond item 20;
build/DX — unchanged; UX — see docs/critique.
