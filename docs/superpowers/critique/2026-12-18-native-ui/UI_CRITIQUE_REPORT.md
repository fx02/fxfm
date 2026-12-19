# fxfm native UI critique report (2026-12-18)

**Target:** `fxfm-native` (Slint, `crates/native`), branch `rust-only` at `c34aa61`. This is
the shell that is to replace the webview UI in phase 10. The findings of the webview report
`docs/critique/UI_CRITIQUE_REPORT.md` (2026-11-28) are rechecked against it.

**Audience:** one keyboard-first Total Commander user on macOS (and Linux).

**Rule:** Total Commander (TC) is the only design reference. A gap below is either something TC
has, or a safety or accessibility baseline. Other file managers are listed for information only.

**Evidence:**
- **Live walk:** an isolated test instance (temporary HOME). See CRITIQUE_NOTES.md for what was
  seen and the harness limit on modifier keys.
- **Static walk:** label versus handler, vocabulary, states, safety and accessibility
  (CRITIQUE_INTERNAL.md).
- **Benchmark:** TC, Finder, ForkLift 4 and Double Commander, from their documentation
  (CRITIQUE_BENCHMARK.md).

**Scales:** the shared lifecycle scale.
- Severity: blocker / high / medium / nice.
- Effort: trivial / small / medium / large.
- Confidence: high / moderate / low.

## Findings

Sorted by severity, then effort, then confidence.

### Contradictions

| ID | Finding | Evidence | User impact | Sev. | Effort | Conf. | Route |
|---|---|---|---|---|---|---|---|
| C1 | **Errors vanish and look like notes.** Every error goes to one tip-coloured strip that clears after 6 s; a newer message replaces it. "Cannot build the index" is covered at once by the Find window it opens. | I5; `src/app.rs:1069-1075`, `src/find.rs:156` | A failed open, rename, view or drag can go unnoticed, so the user assumes it worked | medium | small | high | polish: an error style, and errors kept until the next key |
| C2 | **"Servers are not in the native build yet"** on Enter on an archive that is on a server. Servers work; only archives on servers are not opened yet. | I1; `src/app.rs` `RemoteArchive` arm | Wrong cause, so the user may think servers are broken | medium | trivial | high | polish: say what is missing ("Archives on servers cannot be opened yet") or implement it (spec phase 7 "Not yet") |
| C3 | **Empty hotlist:** Ctrl+D shows only Add/Configure, while the menu bar's hotlist shows "(empty)" | I6; `src/hotlist.rs:69-82`, `src/menubar.rs:36`; screenshot m7 | Minor: the two surfaces disagree | nice | trivial | high | polish |

### Unjustified overlaps (vocabulary)

| ID | Finding | Evidence | Sev. | Effort | Conf. | Route |
|---|---|---|---|---|---|---|
| O1 | "Not now" has six labels: Later, Not now, Keep working, Continue without settings, Close, Cancel | I2 | nice | small | high | defrag. Mostly the webview's texts, so change both or neither. |
| O2 | Folder / dir / directory are mixed in user-visible text | I3 | nice | small | moderate | defrag. TC itself mixes "directory" and "folder"; settle on one word per surface. |
| O3 | Default-button rules differ: the action for deletes (as TC), the safe button for Quit, the middle button for the first-run index question | I4, D1 | nice | trivial | moderate | polish, only for the index question. Delete and File exists stay as TC. |

### Industry gaps (TC has them, or a baseline)

| ID | Finding | Benchmark | Sev. | Effort | Conf. | Route |
|---|---|---|---|---|---|---|
| G1 | **No accessibility surface**: zero `accessible-*` properties, and custom controls with no roles. Known as N2; the native shell has fewer labels than the webview (which had 5). | TC keeps fixing its screen reader support (09.06.26, 19.12.25); ForkLift announces the pane for VoiceOver | medium | large | high | evolve. Already on the ROADMAP ("Screen-reader labels"), so tagged `known — ROADMAP`. Slint exposes AccessKit roles per element. |
| G2 | **Tab cannot reach the buttons and radios of the large forms** (Options, Ctrl+F, Multi-rename, Sync, hotlist config). Their "focused" button is fixed. | I9; TC focus rectangles on Alt/Tab (15.11.23) | medium | medium | moderate (not tried live) | polish: a focusable `DlgBtn`/`Radio` with a visible focus ring |
| G3 | **No truncated-name tooltips**, in the panels and in Find files. The webview had them in Find files, so this is a regression there. | TC: tooltip only when truncated (22.06.22); DC file tooltips; ForkLift hover expands | medium | medium | high | evolve. Needs a small tooltip overlay; the spec lists it under phase 10 "Not yet". |
| G4 | **No "run command by name"**: the command line does not take `cm_` commands, and there is no command browser | TC `cm_CommandBrowser` (25.06.24) and `cm_` on the command line (04.12.24); DC `cm_DoAnyCmCommand`; ForkLift Quick Open | medium | medium | high | evolve. New feature, so it goes on the ROADMAP (owner rule), not built from this report. |
| G5 | **No Compare in "File exists"** (Overwrite, Overwrite all, Skip, Skip all, Overwrite older, Rename, Cancel) | TC "More options → Compare" (19.02.24); DC compare by content | nice | medium | moderate (TC's full button set not verified) | evolve (ROADMAP) |

### Obsolete patterns

None found. No pattern is replaced in two or more comparable targets.

### Missing safety nets

| ID | Finding | Evidence | Sev. | Effort | Conf. | Route |
|---|---|---|---|---|---|---|
| S1 | **A permanent delete looks like a Trash delete.** F8 on a network share and the "Delete permanently" follow-up use the plain Yes/No question; only the text says "permanently". Synchronize dirs and Connect → Replace use the red danger frame. | `src/ops.rs:435`, `:887`; `src/syncdirs.rs` danger | medium | trivial | high | polish: `spec.danger = true` when the delete cannot go to the Trash. TC parity is kept (Yes stays the default). |
| S2 | Cues carried only by colour: Multi-rename conflicts and changes, quick-search misses. Some sizes are fixed (radio 16 px, About version 20 px). | I7, I8 | nice | small | high | polish |
| S3 | A Multi-rename preset is deleted with no question or undo (colour rules ask) | I11; the webview does the same | nice | trivial | high | polish |

### Intentional differences (not findings)

These are kept on purpose; see CRITIQUE_INTERNAL.md D1–D4.
- Enter = Yes on F8 and Enter = Overwrite on "File exists", as TC.
- An empty folder shows only `[..]`.
- No command palette as such (TC's equivalents are in G4).
- No emoji drive icons (a renderer limit).

## Recheck of the 2026-11-28 (webview) findings in the native shell

| ID | Finding | Native status |
|---|---|---|
| K5 | Find: Everywhere stays checked during a Text search | fixed: a Text search forces Current folder (`text_forced`, `src/find.rs:323-328`) |
| K6 | macOS words on Linux | partly fixed: "Show in file manager" on Linux (`ui-model/src/keys.rs:89`). The key glyphs on Linux were not checked. |
| H8 | No list of operations | fixed: Background operations lists running and queued jobs with Cancel, Remove, Up and Down (no pause) |
| H9 | No key for Queue in F5/F6 | fixed: "F2 Queue" in the dialog (screenshot w3). Background in the progress window was not checked. |
| H10 | Content search options | partly fixed: Case, Whole words, UTF-16 and NOT containing are added. Regex, hex, other encodings and inside archives are still open (ROADMAP). |
| H11 | Splitter presets | fixed today: right click → 20/80 … 80/20 |
| H4 | Folder tabs | open (ROADMAP, not a priority) |
| H7 | Thumbnails | open (ROADMAP) |
| N2 | Screen-reader labels | open, now G1 |
| N3 | In-app help stops at the key table | open (not rechecked in depth) |

## UX baseline (local copy)

| Pattern | Status |
|---|---|
| Command palette (Cmd/Ctrl-K) | N/A (TC model). The TC equivalent is ABSENT; see G4. |
| Dark mode | PRESENT: the chrome follows the system; panel colours come from Colors |
| Keyboard navigability for every primary action | PARTIAL: every command has a key; buttons in the large forms cannot be reached by Tab (G2) |
| Empty states with a CTA, not just "Nothing here" | PARTIAL: Sync explains an empty comparison and Find has Build index; an empty folder shows `[..]` (as TC); the hotlist shows no empty line (C3) |
| Inline edit instead of modal-then-save for single fields | PRESENT where TC has it: F2 rename in place, the command line, quick filter |
| Bulk select + bulk action on list views | PRESENT: marks, Num+/−/*, Shift selection; operations take the marked items |
| Optimistic updates with rollback on error | N/A: file operations report real results; there are no optimistic writes |
| Undo for destructive actions, rather than a confirm modal | PRESENT: Trash + Ctrl+Z, plus the confirmation (as TC). The permanent delete cue is weak (S1). |
| Global search across the app, not per-view | PRESENT: Find files over the index |
| Saved views / filters as first-class objects | PARTIAL: hotlist, Multi-rename presets and kept layouts; no saved searches or comparisons |
| API access / webhook surface for automatable data | N/A: a desktop single-user app |
| Audit log for multi-user state changes | N/A: single user |
| OS-level integrations (tray, notifications, file assoc.) where applicable | PARTIAL: Services/Hide menu, Open with, Quick Look, Trash, Keychain; no notifications for long jobs (UNVERIFIED need) |
| Accessibility: keyboard nav, focus rings, ARIA labels, contrast, screen-reader semantics | ABSENT for screen readers (G1), PARTIAL for keys and focus (G2), colour-only cues (S2) |

## Counts

- **Findings:** 14 unique.
  - Contradictions 3.
  - Overlaps 3.
  - Industry gaps 5 (G1 known — ROADMAP).
  - Obsolete patterns 0.
  - Safety nets 3.
- **By severity:** medium 7 (C1, C2, G1, G2, G3, G4, S1); nice 7 (C3, O1, O2, O3, G5, S2, S3).
- **By route:**
  - polish 8 (C1, C2, C3, O3, G2, S1, S2, S3);
  - defrag 2 (O1, O2);
  - evolve 4 (G1, G3, G4, G5). Of these, G4 and G5 are new features for the ROADMAP; G1 and G3
    are already listed.
- **Recheck:** of the 10 earlier findings, 4 are fixed (K5, H8, H9, H11), 2 are partly fixed (K6,
  H10) and 4 are open (H4, H7, N2→G1, N3). H9's Background key was not checked.

## Limits

- **Live walk:**
  - Not seen live: the Ctrl+F servers window, Multi-rename, Find files and Ctrl+S. The run
    stopped when the user came back to the Mac, and Ctrl+F opens its own window.
  - The large forms' Tab focus (G2) was read in the code, not tried.
  - Screen reader behaviour was not tried with VoiceOver.
  - The test data is local only: no shares, no servers.
- **Benchmark:**
  - TC from its changelog only.
  - Finder has no official pages for several dialogs.
  - Commander One and Marta were not checked.

## Next work (evidence-based)

1. **polish:**
   - C1: error style, errors kept until the next key;
   - C2: fix the message;
   - S1: danger frame on permanent deletes;
   - C3, O3, S3.

   All are small and inside the native shell, before the switch.
2. **polish:** G2, a focusable dialog button and radio with a focus ring.
3. **evolve, before the switch:** G3, truncated-name tooltips (the webview had them in Find files).
4. **ROADMAP, owner's decision:** G4 (`cm_` on the command line / command browser), G5 (Compare
   in File exists).
5. **evolve, later:** G1, screen reader roles (known).
