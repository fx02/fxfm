# UX critique of the native UI: internal contradictions and intentional differences

Revision `c34aa61`, branch `rust-only`. Paths are relative to `crates/native/`. "Read" means
confirmed by reading the code; "Live" means seen in the test instance.

## Contradictions and inconsistencies

| # | What | Evidence | Status |
|---|---|---|---|
| I1 | The Enter-on-archive-on-a-server message says "Servers are not in the native build yet", but servers work in the native build | `src/app.rs` `EnterAction::RemoteArchive` arm (about line 764) | Read |
| I2 | The same choice, "not now", has six names: Later (Full Disk Access), Not now (index question), Keep working (Quit), Continue without settings (translocation), Close (Reconnect), Cancel (elsewhere) | `src/app.rs` ~392 and ~427, `src/find.rs:147`, `src/ops.rs` ~1266, `src/servers.rs:146` | Read. Several of these are the webview's texts, kept on purpose (the rule is not to invent copy). The split is inherited, not new. |
| I3 | Folder vocabulary is mixed: "folder" (F7 NewFolder, Synchronize), "dir" (Add current dir, Remote dir:, Local dir:, file(s)/dir(s)) and "directory" (Change directory menu) | `src/app.rs:50`, `src/hotlist.rs:73`, `src/srvedit.rs:623`, `ui/forms.slint:80,88,1441`, `src/tools.rs:367` | Read. TC uses both "directory" (dialogs) and "folder"; the webview has the same split. |
| I4 | Default buttons differ: delete questions default to the action (Yes), Quit defaults to the safe button (Keep working), the first-run index question defaults to the middle one (Build index) | `src/ops.rs:887`, `src/ops.rs` ~1270, `src/find.rs:140` | Read. Delete = Yes and File exists = Overwrite match TC and the webview (see D1). |
| I5 | Errors and notes share one status strip: the same tip-coloured background and normal text, gone after 6 s, and a newer message replaces an older one. "Cannot build the index" is followed at once by the Find window, which covers it | `src/app.rs:1069-1075` (`show_message`), `ui/main.slint` ~1083, `src/find.rs:156` | Read |
| I6 | An empty hotlist (Ctrl+D) shows only "Add current dir" and "Configure…", with no "(empty)" line. The menu-bar hotlist shows "(empty)" | `src/hotlist.rs:69-82`, `src/menubar.rs:36`; screenshot m7 | Read + Live |
| I7 | Some cues are colour only: Multi-rename preview conflicts (red) and changes (blue), and a quick-search miss (red text). Sync arrows are coloured too, but they have distinct shapes | `ui/tools.slint:373`, `ui/main.slint:662`, `ui/sync.slint:202-205` | Read |
| I8 | Some sizes ignore the font-size setting: radio circles are 16 px, the About version text is 20 px | `ui/common.slint:44`, `ui/main.slint:1577` | Read |
| I9 | The custom `DlgBtn` and `Radio` controls are not focusable. The blue "focused" border is hard-coded on one button per form (OK, Connect, Start, Synchronize, Close), so Tab cannot reach the other buttons or the radios in the large forms. Only the queued question dialogs move focus between buttons | `ui/common.slint:20-60`, `ui/forms.slint:169,1282`, `ui/tools.slint:98,388`, `ui/sync.slint:253`, `ui/main.slint:1543-1547` | Read; the keyboard effect is likely, not tried live |
| I10 | No element sets `accessible-role`, `accessible-label` or `accessible-description`; panels and custom controls expose nothing to VoiceOver | `grep accessible- ui/*.slint` → 0 hits | Read |
| I11 | Deleting a Multi-rename preset saves at once, with no question and no undo, while deleting a colour rule asks first | `src/mrename.rs:541-555`, `src/colorcfg.rs:198-204` | Read. The webview deletes presets the same way (`ui/multirename.js:403`). |

## Intentional differences (not findings)

| # | What | Why it stays |
|---|---|---|
| D1 | Enter on F8 Delete deletes, and Enter on "File exists" overwrites (the first button) | TC's defaults, kept by the webview too (`ui/dialogs.js` YES_NO and `Overwrite … default: true`). F8 goes to the Trash with Ctrl+Z undo. Permanent deletes on network shares say "deleted permanently" in the question, but without the red danger title (see R5). |
| D2 | An empty folder shows only `[..]` | As in TC; the status line reads `[..] <DIR>` (screenshot w1). |
| D3 | No command palette | TC has none as such. Its equivalents are the command browser and `cm_` commands on the command line (see the benchmark, R3). |
| D4 | Drive menu rows show no kind icons (emoji are not drawn by Slint's software renderer) | A known renderer limit (spec phase 10 notes). |

## Checked and consistent

- Every menu and keymap command has a native handler.
- Ctrl+Z undoes Trash deletes and moves; Multi-rename has Undo last rename.
- Drops ask before copying, with Move/Copy instead.
- Synchronize dirs explains an empty comparison, warns when deletes are permanent and uses the
  danger frame.
- The Find files hint "Enter: go to file  F3: view  Esc: close" matches its handlers.
- The right-click menu (Shift+F10) and the drive menu (Alt+F1) open at the cursor and panel
  corner (screenshots m5, m6).
