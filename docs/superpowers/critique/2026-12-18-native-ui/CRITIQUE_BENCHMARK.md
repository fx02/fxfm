# UX critique of the native UI: benchmark (2026-12-18)

This compares documented behaviour, not marketing copy. Total Commander (TC) is the owner's
only design reference; the other three targets are for information. Retrieved 2026-12-18.

## Targets and comparability

| Target | Why comparable | Sources |
|---|---|---|
| Total Commander | The reference: dual pane, keyboard first, the same users | https://www.ghisler.com/history.txt (changelog; the full help ships only as .chm) |
| macOS Finder | The platform convention on the target OS | support.apple.com Mac User Guide pages below |
| ForkLift 4 (4.7.9) | A native macOS dual-pane manager | https://binarynights.com/manual, https://binarynights.com/versionhistory |
| Double Commander | A cross-platform TC-like manager (macOS, Linux) | https://doublecmd.github.io/doc/en/help.html, configuration.html, copymove.html, cmds.html |

## Observed behaviour

| Point | TC | Finder | ForkLift 4 | Double Commander | fxfm-native |
|---|---|---|---|---|---|
| Undo after delete/move | Recycle bin, Shift+Del is permanent, confirmation; no general undo (Multi-rename `<UNDO>`) | Trash + Put Back, Cmd-Z | Trash; "Undoing the Move to Trash" (4.5.1) | Trash by default; no undo command | Trash + Ctrl+Z for deletes and moves; Multi-rename undo. **Ahead of TC.** |
| Run any command by name | `cm_CommandBrowser` with a quick filter (25.06.24); `cm_` on the command line (04.12.24) | Help-menu search | Quick Open runs commands (4.3.3) | `cm_DoAnyCmCommand` (Shift+F12) | **Absent**: the command line does not take `cm_` commands, and there is no command browser |
| Dark mode | Light/auto/dark (since 2019; /M=0/1/2) | System | Light/Dark/Default + themes | Auto/On/Off | Chrome follows the system (`Palette.color-scheme`); panel colours from Colors |
| Accessibility | Ongoing screen-reader fixes (09.06.26, 19.12.25); focus rectangles; high contrast handled | VoiceOver guide | VoiceOver announces the pane (4.2.6) | Not documented | **Absent**: no accessible properties; custom controls not focusable |
| Quick search / filter | Quick search + Ctrl+S quick filter | Not documented | Quick Select (selects) | Both | Both (Cmd+letters, Ctrl+S) |
| Background / queue | F5 → F2 queue, background transfer manager | Not documented | Activities pane; warns on quit | Add To Queue; Operations Viewer | F2 Queue, the strip, Background operations, the quit warning |
| Truncated names | Tooltip only when truncated (22.06.22) | Path bar | Hover expands path segments (4.7.6) | File tooltips, five modes | **Absent** in panels and in Find files (Slint has no tooltip widget in use) |
| Overwrite conflict | Overwrite older, rename older, Compare (19.02.24) | Replace / Stop (folders) | Replace, Replace Older, Keep Both, Skip, Stop | Overwrite/All/Older, Skip, Rename, Merge, Compare | Overwrite, Overwrite all, Skip, Skip all, Overwrite older, Rename, Cancel; **no Compare** |
| Layout persistence | Window position per resolution | Per folder | Pane state | Split %, column widths, window | Main window, split and sort; Synchronize/Find size, place and options (today) |
| PDF / preview | Lister + Explorer preview handlers (PDF) | Quick Look | Preview pane, Quick Look | WLX plugins; MacPreview (Quick Look) | Viewer has an "Open in Quick Look" button for PDF (no inline render) |

## Limits

- **TC:** only its changelog is online, so it shows that a feature exists but not its full UI.
  Not verified: the overwrite dialog's full button set, column and dialog size persistence, and
  the type-to-jump defaults.
- **Finder:** no official pages for the single-file Replace/Keep Both dialog, type-to-select or
  truncated-name tooltips.
- **ForkLift:** the manual is one page; undo, VoiceOver and queue details come from version
  history lines.
- **Double Commander:** no accessibility documentation.
- **Not checked:** Commander One and Marta.
- **Applicability:** no obsolete-and-replaced claim is made. Every gap above is either in TC
  itself (command browser, `cm_` on the command line, truncated-name tooltips, Compare in the
  overwrite dialog) or a baseline (accessibility).
