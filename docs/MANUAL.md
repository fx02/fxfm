# fxfm guide

How to install and use fxfm. What it does in short: [README](../README.md).

## Installation

### macOS

Requires macOS 15 (Sequoia) or later; one universal app for Apple Silicon and Intel Macs.
Download `fxfm_<version>_universal.dmg` from the [Releases](https://github.com/fx02/fxfm/releases)
page, open it and drag `fxfm.app` into Applications (or into a folder of its own for the
portable setup below).

The app is signed with a local identity but not notarized, so macOS may block the first
launch. Remove the quarantine flag in Terminal:

```sh
xattr -dr com.apple.quarantine /Applications/fxfm.app
```

or try to open fxfm, then click "Open Anyway" in System Settings → Privacy & Security.

### Linux (Ubuntu, Pop!_OS, Mint, Debian)

Download `fxfm_<version>_amd64.deb` (Intel/AMD PCs) or `fxfm_<version>_arm64.deb` (ARM) and
install it with its dependencies:

```sh
sudo apt install ./fxfm_<version>_amd64.deb
```

It runs on Ubuntu 22.04 or later, Pop!_OS 22.04 or later, Linux Mint 21 or later and Debian 12 or later (built on Ubuntu 22.04: glibc 2.35; X11 or Wayland) and `secret-tool` for saved
passwords (installed with it). Recommended, also installed by `apt` unless turned off:
`gvfs-backends` (mounting SMB shares), `smbclient` (*Shares…* in the server editor),
`avahi-utils` (finding computers on the network) and `fontconfig` (the font list).

What differs from the Mac:

- **Keys**: Alt and Ctrl are the PC keys; Configuration → Keyboard offers Alt, Ctrl and Super
  for TC's Alt and Ctrl (there is no Fn key for programs). Labels read `Alt+F5`, `Ctrl+Q`.
  Quick search is TC's Alt+letters by default. A desktop may keep some keys for itself
  (e.g. Super combinations, Ctrl+Alt+arrows).
- **Passwords** go to the Secret Service (GNOME Keyring, KWallet) instead of the Keychain.
- **SMB shares** are mounted with gvfs, as the file managers do (under
  `/run/user/<uid>/gvfs`); kernel CIFS mounts in the mount table are used as they are.
- **Icons** come from the desktop's icon theme (Options → Display → Icons → *System icons*); the
  macOS folder icon choices are not offered.
- **Show in file manager**, **Open with** and **Quick Look** use the desktop: the file
  manager's own selection (Nautilus, Dolphin, Nemo…), the applications registered for the type,
  and GNOME's previewer (Sushi) when installed (else the default application).
- **Clipboard and drag**: Copy/Cut/Paste work with the file managers (`text/uri-list`); items
  from archives and servers are written to a temporary folder when the receiver asks for them.
  Dragging works between fxfm's panels and from other apps into fxfm, but not yet out of fxfm
  into other apps.
- **Find files**: the live index watches the home folder (inotify); the rest of the disk is
  refreshed by the timer. `/proc`, `/sys`, `/dev`, `/run`, `/tmp`, `/media` and `/mnt` are not
  indexed (other volumes are indexed on their own when enabled).
- **Data**: settings in `~/.local/share/fxfm`, the log in `~/.local/state/fxfm/fxfm.log`,
  temporary files in `~/.cache/fxfm`.

## Where the data lives

Settings are four JSON files: `settings.json`, `session.json`, `keymap.json` and `hotlist.json`. They can be edited by hand (while fxfm is not running).

- **Portable**: an `fxfm-data/` folder next to `fxfm.app`, if it exists and is writable.
- **System** (otherwise): `~/Library/Application Support/fxfm/`.

**Log**: warnings and errors (for example a move that kept a source file because it changed during the copy, or a Trash step that failed) go to `~/Library/Logs/fxfm/fxfm.log` (also in Console.app → Log Reports; on Linux `~/.local/state/fxfm/fxfm.log`); past 2 MB it becomes `fxfm.old.log`, so it stays under about 4 MB. It never holds passwords.

The mode is changed in Configuration → Options → Storage (Apply). fxfm then copies all settings to the new location. When switching from portable to system, the old folder stays as `fxfm-data.old`.

## Portable setup

Create a folder, e.g. on a USB drive:

```
fxfm/
├── fxfm.app
└── fxfm-data/      (empty folder)
```

On first launch fxfm detects `fxfm-data/` and stores everything there; the system folder is left alone.

## Moving to another Mac

Copy the whole `fxfm/` folder (USB, network, zip). macOS adds a *quarantine* attribute to the copied app. Because of this, Gatekeeper may block it, and *App Translocation* runs it from a random read-only path, where `fxfm-data/` is not visible.

fxfm detects this and offers:

- **Fix and restart**: removes the quarantine attribute and relaunches from the real location, with the settings from `fxfm-data/`;
- **Continue without settings**: keeps running, but without the portable settings, and the session (panels) is not saved.

The same by hand, in Terminal, before the first launch:

```sh
xattr -dr com.apple.quarantine /path/to/fxfm/fxfm.app
```

The app is signed with a local identity but not notarized (personal use). If Gatekeeper still rejects it, the simplest fix is to run the `xattr -dr com.apple.quarantine …` command above. Alternatively, try to open fxfm, then click "Open Anyway" in System Settings → Privacy & Security (on macOS 15, right-click → Open no longer bypasses Gatekeeper).

## Archives

Archives open as folders. Supported formats: `.zip`, `.tar`, `.tgz` / `.tar.gz`, `.tbz2` / `.tar.bz2`, `.txz` / `.tar.xz`, `.tzst` / `.tar.zst`, `.7z`, `.rar`, `.iso` and `.cab` (all read-only, see below; a `.img` disc image, as Microsoft ships Office, opens too, other `.img` files with their application), and one compressed file: `.gz`, `.bz2`, `.xz` and `.zst`. Package formats that are plain zip files open as zip too: `.jar`, `.war`, `.ear`, `.apk`, `.aab`, `.ipa`, `.xpi`, `.whl`, `.nupkg`, `.vsix` and `.cbz` (office documents and e-books, also zip inside, open with their application; Ctrl+PgDn enters them). Zip entries may be stored, deflated, Deflate64, bzip2, LZMA, XZ, Zstandard or PPMd. Other formats are opened by Enter with the default application.

- **One compressed file** (`.gz`, `.bz2`, `.xz`, `.zst`) shows as a folder with that one file. A `.gz` names it from its header (or from the archive name without `.gz`); the others keep no name, so the entry is the archive name without its suffix (`dump.sql.xz` → `dump.sql`). F3, F5 out and copying a file of the same name in (new content) work; F7, F8 and a second file are refused. F2 renames the file inside a `.gz`; in the others it says to rename the archive itself. Listing a `.bz2`, `.xz` or `.zst` decompresses it once to learn the size.

- **Wrong extension**: when a file's content is another archive format than its name says (a gzipped tar named `.tar`, a 7z named `.zip`), Enter opens it as what it really is, and changes are written in that format. Content fxfm does not recognize is read by the name, as before.
- **By content (Ctrl+PgDn)**: as in TC, Ctrl+PgDn opens the file under the cursor as an archive whatever its name says, when its content is one of the formats above (also a zip with something in front, such as a self-extracting `.exe`, and zip-based files like `.docx` or `.jar`). A file that is none of them is left alone. It works on local files, on files inside an archive and on files on a server (downloaded first as a tracked copy, as Enter does with an archive there); it holds until fxfm quits.
- **RAR archives** are read with the UnRAR library (every RAR version, solid archives and password-protected entries, whose password is asked as for zip). They are read-only, as in TC without the RAR packer: F3, F5 out and Ctrl+B work; copying into them, F7, F8 and F2 say "RAR archives are read-only". An archive whose file names are encrypted too cannot be listed.
- **CAB archives** (Microsoft cabinets, as in Windows and Office installers): stored, MSZIP and LZX data (Quantum, rare, is not). They are read-only like RAR and ISO. Copying all of a large cabinet out takes a while (each file is unpacked from the start of its block), one file is quick.
- **ISO images** (CD/DVD, ISO 9660 and UDF): Rock Ridge names, permissions and links are used when present, otherwise Joliet names, otherwise the plain ISO 9660 names. They are read-only (F3, F5 out, Ctrl+B); copying into them, F7, F8 and F2 say "ISO images are read-only". When the image also has a UDF file system (DVDs, Windows install images, whose ISO 9660 part is usually only a README) the UDF tree is shown instead: UDF 1.02 to 2.01, physical and sparable partitions; the metadata partition of UDF 2.50+ (Blu-ray) is not read, and such images show their ISO 9660 part.

- **Entering and leaving**: Enter on an archive enters it (archives on a server: see "Servers"); `[..]` at the archive root returns to the folder with the cursor on the archive.
- **Archives inside archives** (`outer.zip/inner.tar.gz/dir`) open as folders too, at any depth, and everything below works in them as in any archive. The inner archive is taken out to a temporary file (reused while the outer archive is unchanged); after each change it is written back into the outer archive, one atomic rewrite per level. If writing back fails, the outer archive stays as it was and the inner one is read again from it. A password-protected inner archive asks for its own password.
- **Working inside an archive**: F3, F4, F5 and F6 (into and out of the archive), F7, F8 and F2. Shift+F4 is not available inside.
- **F8** deletes permanently: "Delete N file(s) from archive? This cannot be undone."
- **Copying into an archive** works like a local copy: a folder merges into an existing folder of the same name without a question, and every file that already exists gets the overwrite question (Overwrite / Overwrite all / Overwrite all older / Skip / Skip all / Rename). The same holds for moving inside one archive.
- **Password**: for a password-protected zip, fxfm asks for it when the file is opened or extracted; a wrong password asks again.
- **F4 (edit)**: the file is edited as a copy in a temporary folder. After each save fxfm asks `"<name>" was changed. Upload it back into the archive?`. If the entry in the archive changed in the meantime, it asks once more before overwriting.
- **Unuploaded changes**: copies that were not uploaded back survive Cmd+Q and crashes. On the next launch fxfm lists them ("Edited copies from a previous session were not uploaded:"): **Show in Finder** opens them, **Keep** (default, and Esc) leaves them so the dialog shows up again on the next launch, and **Discard**, after confirmation ("Move these copies to the Trash?"), moves the copies to the Trash.
- **Writing**: every change writes a temporary archive next to the original, which replaces it only if everything succeeded. **7z** is fully repacked in the process (slower, needs free space next to the archive, the result is not solid).
- **Refusals**: encrypted archives are not modified; encrypted 7z cannot be read; 7z with unsafe entry names is not overwritten; a tar in which a hard link points to an entry being deleted or renamed is not modified; `.gz` has its own limitation (a single file).
- **Temporary files**: `~/Library/Caches/fxfm/tmp/<pid>/`. They are deleted on exit, except for unuploaded changes.

## Pack files (Alt+F5)

**Alt+F5** (Option+F5 with the default keys; Files → Pack files…) packs the marked entries of the active panel, or the entry under the cursor, into an archive: **ZIP**, **TAR**, **TAR.GZ** (`.tgz`), **TAR.BZ2**, **TAR.XZ**, **TAR.ZST**, **7Z**, or **GZ** for a single file. The *Format* list renames the target, and typing a name with another suffix picks its format. Folders go in with everything below them (empty folders and hidden files too); symbolic links are stored as links, and modification times and Unix permissions are kept. Names are stored as UTF-8.

- **Name and place**: one entry gives its name without the last extension (`report.pdf` → `report.zip`, folder `site` → `site.zip`, `.config` → `.config.zip`); several entries give the name of their folder (`web.zip`), or `archive.zip` at the root. Like in TC, the archive goes to the other panel's folder when that is a local folder, otherwise to the active panel's folder. The dialog shows the full path and lets you change it.
- **Password**: *Encrypt with a password* asks for the password twice and the method: **AES-256** (default, secure) or **ZipCrypto** (weak, but opens everywhere). Finder's Archive Utility cannot open AES-256 zips; fxfm, Keka and 7-Zip can. The password is not saved or logged, and is wiped from fxfm's own memory when the job ends (the copy the text field keeps cannot be wiped).
- **Times**: entries carry the local time in the zip's DOS field plus the UTC time in the Info-ZIP extended timestamp, so Finder, `unzip`, 7-Zip, Keka and fxfm show the same times. fxfm reads that timestamp when present, else the DOS field as local time (also for zips from other tools).
- **Not into itself**: an archive cannot be packed onto its own name, nor into a folder being packed ("Cannot pack an archive into itself").
- **Writing**: a new archive is written to a hidden `.<name>.fxfm-<pid>-<n>.part` next to the target and renamed into place at the end; Cancel or an error removes the `.part`. An existing archive of the same name is only replaced after "`<name>` already exists." → **Overwrite**. Unreadable files ask Retry / Skip / Skip all / Cancel, as in a copy.
- **Formats**: only ZIP can be encrypted. TAR, TAR.GZ and 7Z are made through fxfm's archive writer (a 7z is compressed in one pass at the end, so it is slower). A GZ holds exactly one file and keeps its whole name (`report.pdf.gz`).
- **Adding to an archive**: when the target exists, the question also offers **Add to archive** (not for GZ or with a password): the items go into it, replacing entries of the same name.
- **Archives and servers**: items inside an archive or on a server are copied to a temporary folder first, and an archive whose folder is inside an archive or on a server is made in a temporary folder and then copied there (the other panel's folder is the default, as in TC). Temporary folders are removed afterwards. *Add to archive* works for archives in local folders.

## Search (Alt+F7)

**Alt+F7** (Option+F7 with the default keys; Commands → Search) opens *Find files* in its own window, which can be moved, resized, maximized or made full screen like any macOS window (also on another screen); Alt+F7 again brings it to the front and takes the active panel's folder as *Current folder*. It searches by **name**, with words (all must match) and masks (`*`, `?`), and shows results while you type. Folders match too. Searching on SFTP/SCP/FTP servers is not supported.

- **Containing text**: the *Text* field finds files whose **content** has the text, in the active panel's folder and below (always the current folder, also with *Everywhere* picked: reading every indexed file would take hours). The name field narrows which files are read (`*.md`, or empty for every file). As in TC's Find text: *Case sensitive*, *Whole words* (no letter, digit or `_` right before or after the text), *UTF-16* (also look for the text in UTF-16, little and big endian, besides UTF-8), *RegEx* (the text is a regular expression, e.g. `error \d{3}` or `^version:`; `^` and `$` mark the start and end of a line (also with Windows line ends), a match may be at most 4 KB long (2,000 characters in UTF-16; with *UTF-16* on, an expression of only character classes such as `.{50}` also matches binary files, read as UTF-16), and a mistake in the expression is reported under the fields) and *NOT containing* (the files without the text); all off by default. Results come in while the folder is read, and typing or Esc stops it. Files are read as UTF-8 text (binary files are read the same way, so only text stored plainly in them is found; compressed content such as most PDFs is not; UTF-16 with its option); folders, symbolic links, devices and cloud-only placeholders (nothing is downloaded) are skipped. With *Inside archives* checked, files inside the archives in that folder are read too: each archive's matching files are taken out to a temporary folder, read and removed (encrypted entries are skipped).

- **Where**: *Everywhere* uses fxfm's own **index**; *Current folder* walks the active panel's folder directly (also used until an index exists, or when the index is off).
- **What is indexed**: the startup disk, including hidden files and `~/Library`. Skipped as system internals: `/System`, `/private/var`, `/private/tmp`, `/dev`, `/Volumes` (other volumes are separate), `/cores`, `.Spotlight-V100`, `.fseventsd`, `.Trashes`, `.DocumentRevisions-V100` and Time Machine snapshots. More folders can be excluded in Options. Other local volumes are indexed when enabled in Options and are kept current by FSEvents; fxfm also replays what changed while it was closed.
- **First run**: nothing is indexed silently. The first Alt+F7 explains it and offers *Open Privacy settings*, *Build index* and *Not now* (*Not now* searches the current folder). Both stay at the bottom of the Find files window: *Build index* (*Rebuild index* once it exists) and *Open Privacy settings*. Without **Full Disk Access** macOS may ask once per protected folder (Desktop, Documents, Downloads, removable and network volumes); refused folders are skipped, listed in Options → Search, and can be retried after access is granted.
- **Inside archives**: off by default. When *Index files inside archives* is on (Options → Search), the entries of every archive format above are indexed (compressed tars and single compressed files above a size limit, default 500 MB, are skipped) and the Find files window gets an *Inside archives* checkbox. A result shows as `archive ▸ inner path`. Archives are re-read only when their size or date changes; cloud-only placeholders (iCloud, Dropbox, OneDrive) are never opened, so nothing is downloaded; nested archives are not entered.
- **Network volumes** (SMB, AFP, NFS, WebDAV): each is enabled by hand in Options. They have no live updates: they are rescanned every N hours (default 24, 0 = only by hand) while mounted, or with *Refresh now*. An unmounted volume keeps its last index ("last refreshed <date>"); picking one of its results asks to mount it. Archives on network volumes are read only if that option is on.
- **Keys in the window**: Enter goes to the file (the active panel of the main window opens its folder, cursor on it, and the main window comes to the front); F3 views it; Esc (or Ctrl+W, or the red button) closes. Closing fxfm closes it too. A result whose file has disappeared is greyed; picking it says it no longer exists and drops it from the index.
- **The result list**: Name, Folder, Size and Date columns; click a header to sort by it (A→Z, small→large, old→new; click again to reverse, a third time for the best matches first again; folders stay on top; the choice is kept), drag a header edge to resize a column, right-click the header to hide or show Folder, Size and Date. A cut-off name or folder shows in full in its tooltip (otherwise the tooltip is the full path). The window's position, size, maximized state and the columns are kept for the next time. Cmd+click (or Control+click) adds or removes a result from the selection, Shift+click and Shift+Up/Down select a range.
- **Feed to listbox** (Ctrl+Enter, or the button; with several results selected only those go, otherwise all; also Commands → Feed search results to listbox): the results become a "Search results: <query>" list in the active panel. On marked items or the cursor item: **F3**, **F4**, **F5** / **F6** (copy or move into the other panel's folder, all into that one folder; name clashes use the usual conflict dialog), **F8**, and drag & drop out (local files). **Ctrl+PgUp** or **Enter** on a row goes to the item's folder with the cursor on it; **Backspace** or `..` returns to the folder the panel was in before. Entries inside archives allow only F3 and F5 (extract).
- **Options → Search**: *Index while fxfm is running* (turning it off asks first and deletes the index file), the volumes with on/off, state, entry count and *Refresh now*, excluded folders, archive indexing with the gz limit and the network-archives switch, the network refresh interval, how long the index stays in memory, folders macOS refused (*Retry*, and the Full Disk Access hint), and *Rebuild index*.
- **Memory**: the index is in memory only while Find files is open and for a few seconds after it closes (*Free the index memory N seconds after Find files closes*, default 5, 0–60; 0 keeps it loaded all the time). Opening Find files reads it from disk again (about a second for a large index) and catches up with what changed meanwhile, as after a restart. At startup it is loaded once and then freed. On Linux it always stays loaded (inotify cannot replay what changed while it was out of memory).
- **Where the index lives**: in the data folder, as `index/index.bin`: `~/Library/Application Support/fxfm/index/` in system mode, `fxfm-data/index/` in portable mode (it can be large: budget up to about 300 MB for 3 million entries). An unreadable or old index is rebuilt.

## Fonts

Configuration → Options → **Fonts** sets three fonts, as TC's Configuration → Font page does:

- **File list font**: the panel lists and their status lines (default **Microsoft Sans Serif**, 14, as on the Mac it ships with; the system font where it is missing). A fixed-pitch font (Menlo) keeps names, sizes and dates in straight columns; any font works.
- **Main window font**: the drive bar, the paths, the sort tabs, the command line, the message line and the F-key bar.
- **Dialog box font**: the dialogs (Copy, Options, Servers…), the menus inside the window and the Find files, Synchronize dirs and viewer windows.

Each has a family (*System* or any font installed on the computer), a size of 8 to 40 and a preview line in that font. An empty size (*auto*) follows the file list font: the main window font at 88 % of it, the dialog font at the main window font's size. A font that is no longer installed stays in the list under its name, and the system font is used in its place. Bitmap-only fonts (macOS's *GB18030 Bitmap*) cannot be drawn and are not offered.

Drop-down lists work as in TC: the highlighted row follows the mouse and the arrow keys (also Page Up/Down, Home, End) and stays in view; Enter or a click picks it, Esc closes the list. On a closed list, the arrow keys change the choice directly, and Space, F4 or Option+Down open it.

**Install font file…** copies a downloaded `.ttf`, `.otf`, `.ttc` or `.otc` file into your own fonts folder (`~/Library/Fonts` on macOS, `~/.local/share/fonts` on Linux, where `fc-cache` then runs); a file of the same name is never replaced. fxfm reads the installed fonts when it starts, so the new font can be chosen after restarting fxfm. A font installed some other way (Font Book, the file manager) works the same.

Text fields in dialogs are drawn like TC's: a white (in dark mode, dark) box with a thin border, the text set in from it, and the selection in the accent color with white letters.

## Sorting

As in Total Commander's Show menu, each panel has its own sort, kept between sessions:

- **Name** (`Ctrl+F3`), **Extension** (`Ctrl+F4`), **Date/time** (`Ctrl+F5`, newest first), **Size** (`Ctrl+F6`, largest first), **Unsorted** (`Ctrl+F7`, the order the file system lists the folder in; archives and servers are listed by name) and **Reverse order** (Show menu). Each also has `Ctrl+Alt` with the same F key (`Ctrl+Alt+F3` … `Ctrl+Alt+F7`), which macOS leaves to fxfm.
- The tabs above the list (**Name · Ext · Size · Date**) show the current sort with ▲/▼; clicking one sorts by it, clicking it again (or the same `Ctrl+F` key) reverses it.
- Folders always stay above files. When sorting by size, folders count only after their size is known (Space on a folder, or marking it); until then they stay together, by name.
- Swapping the panels (`Ctrl+U`) swaps their sorts too. The tabs can be turned off in Configuration → Options → Layout (*Show sort tabs*); the keys and the Show menu keep working.

## Automatic refresh

As in Total Commander, a panel showing a local folder follows changes made by other programs: a file created, renamed, deleted or written there shows up within about a second, with the cursor and the marks kept. Only the shown folder itself is watched (not its subfolders). Archives and servers still need **Ctrl+R**, and so do changes other computers make on a network share (the Mac is not told about them). While a name is being edited in the panel, the refresh waits until the edit ends.

## Quick filter (Ctrl+S) and folder history

- **Ctrl+S** opens a filter box above the panel's status line: the list shows only the names that contain the typed text, or that match a mask with `*`/`?` (several masks split by `;`, e.g. `*.pdf;*.docx`); the box shows how many items are left. **Enter**, **Tab**, **Up**/**Down** go back to the list and keep the filter; **Escape** clears it. Moving to another folder clears it too. Hidden items lose their marks, so no command acts on what is not shown.
- **Alt+Left** / **Alt+Right** go back / forward through the folders visited in that panel (50 places); **Alt+Down** lists the earlier folders, newest first. Each panel has its own history; it is not kept after quitting.

## Operations in the background and the queue

- **Background**: every progress window (copy, move, delete, pack…) has a *Background* button (**F2**). The window goes and the operation runs on while you keep working; a row above the function keys shows what it is doing (`Copying big.iso 45%`). A click on that row (or Commands → Background operations…) opens the list of operations, as TC's background transfer manager: every running and queued one with its progress; *Show* (Enter, or a double click) brings a running one's progress window back, *Cancel operation* stops it, *Remove* drops a queued one and *Up* / *Down* change the queue's order (Delete = Cancel or Remove). Questions (file exists, errors) still come up when they happen. Several operations can run at the same time.
- **Queue**: the F5/F6 dialog has a *Queue* button (**F2**, as in TC). The copy or move then waits in a queue and runs in the background when the ones queued before it are done, one after the other (start several large copies to a share and let them run in turn). Queuing clears the marks. The row above the function keys counts the queued ones (`· 2 queued`); its × removes the ones still waiting (the running one goes on); the list above removes or reorders single ones.
- **Quitting** (Cmd+Q, Exit, the red button) while operations run asks first: *Quit* cancels them (a cancelled copy removes what it had written), *Keep working* keeps fxfm open. A second Quit within 5 seconds quits without asking. Quitting from the Dock or logging out cancels them without asking.

## Undo (Ctrl+Z)

**Ctrl+Z** (Files → Undo) undoes the last local operation after a confirmation: items moved (F6, Cut/Paste, drag) go back, items moved to the Trash (F8, Synchronize) come back from it, a rename (F2) gets the old name back, and a new folder (F7) is removed while it is still empty. Nothing is ever overwritten: an item whose old place is taken again stays where it is and is listed. Copies are not undone, nor items moved over an existing file (what they replaced is gone), nor anything on servers or inside archives; permanent deletes (Shift+F8) cannot be undone. Only the last operation is kept, for this session.

## Branch view (Ctrl+B)

**Ctrl+B** lists every file below the active panel's folder (all subfolders, local, inside an archive or on a server) as one list, named by the path below the folder (`sub/report.pdf`). It works like the Find files results list: F3, F4, F5, F6, F8, drag out, Copy name/path; inside an archive only viewing and copying. Ctrl+B again (or `..` / Backspace) goes back to the folder. Folders that are symbolic links are not entered and archives stay files; at most 100,000 files are listed and unreadable folders are skipped (the status line says so). Esc (or Ctrl+B) while it is still reading stops it.

## Synchronize dirs

Commands → **Synchronize dirs…** opens its own window (move it, resize it, maximize it or make it full screen; it keeps its place) and compares the folders of the left and right panel (local folders, archives and servers alike). The left half of the list is the left folder, the right half the right folder, the direction is in the middle.

- **Mode** proposes a direction for every row: *Two-way* (newer and missing items go both ways), *Mirror →* / *Mirror ←* (make one side like the other: every difference is copied that way and what the source lacks goes to the Trash), *Update →* / *Update ←* (only new and newer files go that way), *Delete on the right/left what the other side lacks*. Every row can still be changed: **→** / **←** copy that way, **Shift+→** / **Shift+←** move the item on that side to the Trash (`→✕`, `✕←`), **Space** skips it; or click the symbol. *Reset to mode* and *Skip all* set all rows.
- **Options**: *Subfolders* (enter folders present on both sides), *By content* (same-size local files are compared byte by byte; a file only touched counts as equal), *Ignore dates* (equal size = equal file). **Show** → / ← / ≠ / = picks which rows the list holds: copied (or deleted) on the right, on the left, differences that are not copied, equal rows.
- **Several rows**: Shift+↑/↓, Shift-click and ⌘-click pick rows; →, ←, Shift+→/←, Space, *Reset to mode* and *Skip all* then act on the picked rows only (clicking a symbol still changes just its row).
- **Rules**: names match regardless of Unicode form (NFC/NFD) and of case (as on macOS); a side with two names that differ only in case (a case-sensitive server) is listed but never copied; dates within 2 seconds are equal (FAT, SMB and FTP round them); a folder on one side only is one row and is copied or deleted whole; a folder present on both sides is compared inside and never copied or deleted whole; a folder that is a symbolic link is not entered; a file on one side and a folder of the same name on the other is never touched; `.DS_Store` is left out.
- **Sorting**: click a column header to sort by it (again: the other way, a third time: back to the compare order); the middle header sorts by direction: → first (with deletes on the right), then ←, equal, and the not copied differences last. The order is kept.
- **Synchronize** lists what will happen (copies each way, items moved to the Trash) and asks once; deleting on a server, a network share or inside an archive is permanent and says so. The copies and deletes then run in the main window with the normal jobs (progress, Cancel, Retry/Skip): copies first, deletes last; existing files in the chosen direction are overwritten without another question. The folders are compared again afterwards.

## Quick search (Cmd+letters)

In the active panel, Command+letter jumps to the first entry whose name starts with that letter (TC's Alt+letters); more letters typed with Command narrow it (Cmd+F, Cmd+X → first name starting with "fx"). A small box over the status line shows the typed text; a letter that matches nothing is not added. Up/Down go to the previous/next match, Backspace drops a letter, Esc or a 3-second pause closes the box, and any other key closes it and works as usual (Enter opens the found entry). Cmd+Q and Cmd+H stay with macOS, and a key bound in Configuration → Keyboard keeps its command. The keys are set in Configuration → Keyboard → *Quick search*: Command+letters (default), Control+Command+letters, Option+letters, letters alone, or off.

## Multi-rename (Ctrl+M)

**Ctrl+M** (Files → Multi-rename) renames the marked items (or the one under the cursor) in a local folder or in a search results list. The new names come from masks with a live preview of old and new names:

- **Name** and **Ext** masks: `[N]` the name without extension, `[N2-5]` its characters 2 to 5, `[N3]` one character, `[N3-]` from the 3rd on, `[E]` the extension (also `[E1-2]`), `[C]` the counter, `[P]` the folder's name, `[Y]` `[M]` `[D]` `[h]` `[m]` `[s]` the modification date and time, `[[` a literal `[`. An empty Ext mask drops the extension.
- **Search / Replace** on the whole new name: plain text (case-insensitive unless *Match case*) or a *Regular expression* (`$1` in the replacement).
- **Case**: unchanged, lowercase, UPPERCASE, first letter, first letter of each word.
- **Counter** `[C]`: start, step and digits (zero-padded); *per folder* starts it again in each folder (useful in a search results list).
- **Names from file…**: a text file with one new name per line gives the names in the list's order (the masks are off; search/replace and case still apply; rows past the end of the file keep their names). *Use masks* goes back.
- **Presets**: *Save…* keeps the current options under a name (in the settings); picking a preset fills the dialog, *Delete* removes it.

Names that would clash (two items with one name, or a name that another file already has) are shown in red and Start stays disabled; nothing is ever overwritten. Swapping and shifting names inside the batch works (each item goes through a temporary name), and so do case-only changes. *Undo last rename* in the dialog gives the items of the last multi-rename their old names back. The options are kept until fxfm quits.

## Alt and Ctrl keys

Configuration → Keyboard chooses which Mac key acts as TC's **Alt** (default **Option**) and which as TC's **Ctrl** (default **Control**); either can be Option, Control, Command or Fn, but not the same key for both. The key table and `keymap.json` stay in TC terms (`Alt+F5`, `Ctrl+D`), so changing the keys does not change the bindings; the menus, Configuration → Keyboard and the F-key bar show the Mac keys in use (`⌥F5`, or `⌘F5` with Command as Alt). A Mac key chosen for Alt or Ctrl no longer gives `Cmd+` combos, and an unchosen Control or Option key gives no command. Command+Q and Command+H (Quit and Hide in the fxfm menu, also Option+Command+H) stay with macOS whatever is chosen, and in text fields Command+A, C, V, X and Z keep editing the text. **Fn** (globe) can be chosen too: the key events do not say whether Fn is held, so fxfm watches the Fn key itself; the labels then read `fn F5`. On keyboards where the F-keys need Fn, Fn+F5 then means Alt+F5 (or Ctrl+F5), so switch the F-keys to standard function keys in System Settings → Keyboard, and Fn shortcuts macOS uses itself (Fn+E, Fn+F, Fn+Q…) stay with macOS. Open F3 viewer windows take a change at once.

## Servers

**Ctrl+F** (Net → Connect to server) opens the server list: a tree of groups and servers, with the buttons *New connection…* and *New URL…*. **Groups** (*New group…*; *Edit…* renames one) keep many servers in order, up to three levels deep (group → subgroup → subgroup); a new group or connection goes into the selected group. Drag an entry onto a group to put it in, or use **Alt+←** (out of its group) / **Alt+→** (into the group right above it); **Alt+↑/↓** (or Ctrl+↑/↓, which macOS keeps for Mission Control unless turned off) or dragging changes the order. The dialog can be moved by its title, made larger by its right or bottom edge or corner (not smaller than it opens), and maximized to the whole window (double click on the title or the □ button); its size is kept for the next time. Protocols: **SFTP**, **SCP** (default port 22), **FTP** and **FTPS** (21), and **SMB** network shares (445, see below). *New URL…* connects once, without saving, e.g. `sftp://user@host:2222/var/www`; FTP without a user logs in as anonymous.

- **Location** is `<protocol>://<server name>/<path>`, e.g. `sftp://web-1/var/www/html`. The server name must be unique across the whole list. Connected servers appear as drives in the bar above the panels (☁️ name), and their address is in the header. Every saved server is also listed in the drive menu (**Alt+F1 / Alt+F2**, ☁️ name, after the drives and shares, in the order of the server list): picking a connected one goes to the other panel's folder when it is on that server, else to the last folder visited there, else to the root; picking one that is not connected connects it and opens it in that panel. The hotlist accepts the same locations (`cd sftp://<name>/var/www` on the command line connects and opens).
- **Authentication**: password, key, or key + passphrase. A private key is picked from disk or imported (*Import…*): the copy goes to `keys/` in the data folder, with permissions 0600. Per-server options: a local folder that opens in the OTHER panel after connecting, filename encoding on FTP (UTF-8, Windows-1250, Latin-1), older SSH algorithms, FTP active/passive mode.
- **Host key**: on first connection fxfm shows the server's key fingerprint (the certificate for FTPS); accepted ones are remembered in `known_hosts` in the data folder. A changed key is not silently accepted: the dialog offers *Replace and connect* or Cancel.
- **Passwords** never go into `servers.json`.
  - *System mode*: macOS Keychain, service `fxfm`, account `<server id>/password` or `<server id>/passphrase`.
  - *Portable mode*: `secrets.json` in `fxfm-data/`, encrypted with a **master password** (Argon2id 64 MiB, XChaCha20-Poly1305). The master password is asked for once per launch, when needed, and is kept in memory only. Without it, passwords are not saved (a password that was entered but not saved is valid until exit, so reconnecting works).
- **Operations**: F3, F4, F5, F6, F7, F8 and F2 also work on a server, as does **chmod** (Files → Change attributes…, no default key; SFTP and SCP, and local files, not inside archives). F8 deletes permanently: "Delete N file(s) from the server? This cannot be undone.". An upload writes to a temporary `.<name>.fxfm-<pid>-<n>.part` next to the target and then replaces it, so an interruption never leaves a truncated original; on SFTP and SCP the existing file's permissions are kept (FTP and FTPS do not set permissions).
- **Symbolic links**: Enter on a link to a folder enters the folder, and F8 deletes only the link. Some FTP servers show a link to a folder as a plain folder; there, F8 on it deletes the contents of the target folder.
- **F4** on a file on a server edits a temporary copy; after saving, fxfm asks `"<name>" was changed. Upload it back to the server?`.
- **Archives on a server**: Enter on an archive downloads it as an F4 copy and enters it. Changes inside (F5, F8, F2…) modify the copy, so fxfm offers to upload it back to the server. `[..]` at the archive root returns to the folder on the server.
- **Ctrl+Shift+F** (Net → Disconnect) closes the active panel's connection; panels on that server go to the server's local folder or to home. Temporary copies of that server's files (without unuploaded changes) are deleted.
- **Connection lost**: connecting takes at most 15 s (*Cancel* in the "Connecting to …" note stops it at once; a connection that completes afterwards is closed), and a transfer or request with no progress 60 s; SSH sends a keepalive every 30 s, and FTP sends `NOOP` after 30 s of inactivity. A dead connection is reported with the dialog `Connection to <name> lost` with the buttons **Reconnect** (the panels re-list their folders) and **Close**.
- **Data**: `servers.json` (the tree, no passwords), `known_hosts`, `keys/` and (portable) `secrets.json`, in the data folder.

### SMB network shares

A connection of the protocol **SMB (network share)** is a mapped network drive. Its fields are the host (*Browse…* lists the computers that announce file sharing on the local network over Bonjour, and Windows file servers found over NetBIOS, shown with their address), the port (445 is left out of the URL), the **share** (*Shares…* asks the server for its shares with the entered user and lets you pick one; a saved connection uses its saved password, and a typed one is asked once per editor), the user and an optional **folder in the share** that opens after connecting. An empty user logs in as guest; a Windows domain is typed as `DOMAIN\user` or `DOMAIN;user` (if the server rejects that, the mount is tried once more with the domain and user only in the URL).

- fxfm does not speak SMB itself: **macOS mounts the share** (NetFS, the same as Finder's *Connect to Server*) under `/Volumes`, and the panel opens the mount point as an ordinary local folder, so every command works there as on a local disk.
- *Connect* (Ctrl+F) mounts the share if it is not mounted yet and opens `<mount point>/<folder in the share>`. A share that is already mounted (also by Finder) is used as it is, without a new mount or a password. While macOS mounts it, *Cancel* stops waiting (the mount may still finish in the background).
- The password comes from the Keychain or the portable vault like any server password; without a saved one fxfm asks (with *Save password*). It is passed to macOS separately, never in the URL. A rejected login asks again with "Wrong user name or password.".
- **Kerberos**: *Use the Kerberos ticket* mounts with the system's ticket (from `kinit` or Ticket Viewer) instead of a password; fxfm never asks for or stores one for such an entry, and the user field is optional. Without a valid ticket the mount fails with a message saying so.
- *Shares…* runs `smbutil view`. Its password never appears on a command line: smbutil reads it only from a terminal, so fxfm runs it on a pseudo-terminal of its own and types the password there.
- **Connect at startup**: a share with this option (in its connection settings) is mounted when fxfm starts, with its saved password; fxfm never asks at startup, and a share it could not mount is named in the status line.
- **Network** (🖥️ in the drive menu, Alt+F1 / Alt+F2, after the drives): lists the computers sharing files on the local network (Bonjour, and Windows file servers over NetBIOS), as Finder's Network does (not this computer itself). Looking, listing shares and mounting each give up after 10 seconds without an answer. Picking a computer that has saved shares offers them (and *New share…*); otherwise the connection editor opens filled in for it: enter the user, pick the share with *Shares…*, and OK saves the share and mounts it in that panel.
- **Disk images are not drives**: a mounted .dmg or .iso (an app's installer) is left out of the drive menu and the drive bar; a USB disk or card is listed. (macOS tells them apart by the disk's bus, "Disk Image" or "USB"; on Linux, images are loop devices.) An image stays reachable through `/Volumes`.
- **Every saved share is a drive**: it is listed after the volumes in the drive menu (Alt+F1 / Alt+F2) and the drive bar (🌐 name), in the order of the server list. A mounted share is shown once, under its name, with its free space; picking an unmounted one mounts it. A share mounted under another name of the same server (an IP address or an alias that resolves to the same address) counts as mounted.
- **Disconnect**: the button in Ctrl+F for a mounted share, **Ctrl+Shift+F** while the active panel is on it, or **Delete** on it in the drive menu, runs `diskutil unmount` (never forced). If a file on the share is still open, diskutil's message is shown and the share stays mounted. Panels on the share go to the home folder.

## F3 image view

F3 on an image (png, jpg, gif, webp, bmp, tiff, svg; heic on macOS) shows it in a viewer window. Its status line gives the path, the size in pixels, the file size and the creation date, e.g. `/Users/me/Pictures/a.png · 1920 × 1080 px · 2.4 MB · Created 03.12.2026 10:15`. Where the file system keeps no creation date (some Linux file systems) the last change is shown instead. An image from an archive shows its location in the archive and the entry's last change (archives keep no creation date); one from a server shows no date, since the downloaded copy's times are its own.

Zoom: the status line ends with the zoom in percent of the original (one picture pixel per point). The bar at its right, or the keys, change it: **+** / **−** (also Cmd+= / Cmd+−) step the zoom, **0** (Cmd+9) fits the picture into the window (never enlarged) and **1** (Cmd+0) shows it at 100 %. A zoomed picture is moved by dragging or scrolling. The window grows with the zoom, at most to its screen, and stays on the screen. The zoom chosen is remembered: the next picture opens at it, but never larger than the screen. **Center** puts the window in the middle of its screen; **Save position** keeps its place and size as where every viewer window opens (as TC's Lister).

## F3 audio preview

F3 on an audio file plays it immediately, in the main window; focus stays in the panel. The bar above the F-keys shows the name, `m:ss / m:ss` and the codec; clicking the bar seeks to that position. The ⏸ button pauses and ▶ goes on from the same place; the slider sets the volume (kept for the next start). F3 on the same file or Esc stops it. It also works in archives and on servers. Formats: wav (PCM, float, A-law, μ-law, ADPCM, GSM 6.10), mp3, flac, ogg, opus, m4a, aiff.

The output device is chosen in the list beside the volume while a file plays (shown when there is more than one output), or in Options → Audio → *Output device* (default *System default*); both set the same choice, and a change takes effect immediately, including for what is currently playing. If the chosen device is not connected, playback uses the default one, and the bar reports it once.

## Colors

Configuration → Options → *Colors* works like TC's Configuration → Color page: font color, background, *Background 2* (every second row; the same as the background means no striping), mark color, cursor color and cursor font (*use the file's color* keeps the entry's own color on the cursor bar). *Use inverted cursor* draws the cursor as a filled bar; without it the cursor is a frame in the cursor color. In the inactive panel the cursor is always only a dashed frame. The *Example* box shows the choice before it is saved; OK applies it at once, *Reset to defaults* restores the defaults.

*Define colors by file type* (TC's dialog of the same name) colors files and folders by an ordered list of rules: TC masks (`*.zip;*.7z`, separated by `;` or spaces, `*` and `?`, any case) and a color; the first matching rule wins. Add…, Edit… (also Enter, Space or a double click), Delete, Move up / Move down (also Alt+Up / Alt+Down, or Ctrl+Up / Ctrl+Down where macOS leaves them free, or dragging a row). The defaults: text and documents light grey, executables green, images yellow, archives red, video and audio blue. Precedence in a row: marked entries in the mark color (also on the cursor bar), then the cursor font on the cursor bar, then the first matching rule, then the hidden-file color, then the font color. Settings from older versions keep their custom colors (the old archive and video/audio colors go to those rules).

## Drag & drop

- **Out** (macOS; on Linux see Installation): dragging the selected items (or the row under the pointer) from a panel into other applications, e.g. Finder. Local files follow the receiver's rules: Finder moves them on the same disk and copies them to another one (Option copies, Command moves), and the panel refreshes after a move. Items inside archives and on servers (SFTP/SCP/FTP/FTPS) are always copied: they are extracted or downloaded only when the receiver asks for them, straight to the place it names (folders with everything in them); an item that already exists there is not overwritten (the copy is kept beside it as `name 2.ext`), and errors show in the status bar. With more than one item the drag image shows their number.
- **In**: from Finder into a panel.
- **Between panels**: dropping opens the F5 dialog with the target = the folder under the pointer or the panel's folder. **Shift** while dropping gives F6 (move). The dialog also has a *Move instead* / *Copy instead* button, in case you miss Shift.

## Right-click menu and clipboard

- **Right click** on a row (or **Shift+F10** on the cursor row) opens a menu: *Open*, *View*, *Open with…* (the apps macOS offers, default first), *Quick Look*, *Show in Finder*, *Copy name*, *Copy path*, *Copy network path…* (files on an SMB share only), *Cut*, *Copy*, *Paste*, *Pack files…*, *Delete* (Trash), *Rename*, *Change attributes…*. It acts on the marked items when the clicked row is marked, otherwise only on that row (other marks are cleared, as in Finder). On empty space or `..` it offers only *Paste*. Open with and Quick Look on an item inside an archive or on a server open a temporary copy of it, as Enter does; Show in Finder on an archive item shows the archive itself, and is not offered on a server. Every item can be switched off in Configuration → Options → Right-click menu.
- **Copy / Cut** put the items on the macOS clipboard (local files as files, so Finder's Paste copies them; everything also as text). **Paste** copies (or, after Cut, moves) them into the panel's folder without the F5 dialog; existing files are asked about as in F5. Pasted into the folder they came from, copies get Finder's names (`a copy.txt`, `a copy 2.txt`); a Cut pasted there does nothing. Files copied in Finder paste into a panel too. Items in archives and on servers paste only inside fxfm.
- *Copy name* / *Copy path* put the names or full paths (one per line) on the clipboard as text. Cut, Copy and Paste have TC's keys **Ctrl+X**, **Ctrl+C**, **Ctrl+V** (Control on a Mac by default); Copy name / Copy path have no default keys (Mark menu). All keys can be changed in Configuration → Keyboard.
- *Copy network path…* (files on a mounted SMB share) offers the same items as a Windows path (`\\server\share\folder\file.txt`, for Explorer or Windows users), as an `smb://server/share/folder/file.txt` link (Finder → Go → Connect to Server, other Macs), or both, labelled, for a chat or an e-mail. The user name from the mount is never included.

## Notes

- **Marking with the mouse** (as in TC): **Ctrl+click** (also Cmd+click on a Mac) marks or unmarks one entry, **Shift+click** marks everything from the cursor to the clicked entry. On a Mac, Control+click marks instead of opening the right-click menu (the right button still opens it).
- **Moving with F2** (as in TC): typing a path instead of a name moves the item there: `../name` one folder up, `../../name` two up, `sub/name` into the folder `sub`, a trailing `/` keeps the name (`../`), and an absolute path (`/Users/me/x`) on a local disk. It is the same move as F6 (conflicts are asked, Undo works); files and folders alike, also inside archives and on a server (there only within that server).
- **Text fields** (F2 rename, questions, the command line, Find files) on a Mac: **Fn+←/→** (Home/End) and **⌘←/→** go to the start/end, **⌥←/→** one word left/right; with **Shift** they select.
- **Buttons in questions**: **←/→** go from button to button (e.g. *File exists*: → then Enter is *Overwrite all*), as in TC.
- **File exists** also offers *Compare* when both files are local: fxfm compares them byte by byte and asks again with the result (*identical*, or the first byte where they differ).
- **Command line**: Enter runs the text in Terminal in the active panel's folder, with two exceptions, as in TC: `cd <folder>` opens the folder in the active panel (relative to the panel's folder; `..`, `~` and server locations work), and an internal command name such as `cm_copy` or `cm_view` runs that command (Configuration → Keyboard shows each command's name in brackets). Commands → **Command browser…** (or `cm_command_browser`) lists every command with its menu, name and keys: type part of any of them to narrow the list, Enter or a double click runs the chosen one.
- **Folder tabs** (as in TC): **Ctrl+T** opens a new tab on the active panel's folder, **Ctrl+W** closes the active tab, **Ctrl+Tab** / **Ctrl+Shift+Tab** go to the next / previous tab. While a panel has more than one tab a row of tabs shows above it: a click opens a tab, a double click closes it, and the pointer shows its full path. Each tab keeps its folder, cursor and sort; the tabs are restored at the next start.
- **Thumbnails** (as in TC): Show → **Thumbnails** (**Ctrl+Shift+F1**) shows the active panel as a grid of tiles, a picture of each image file (JPEG, PNG, GIF, WebP, TIFF, BMP…, HEIC on macOS) and the icon of everything else; Show → **Full (columns)** (**Ctrl+F2**) goes back. The arrows move by one tile, Up and Down by a row. Pictures are made for files up to 64 MB in local folders and in archives on this computer (each picture of an archive is extracted to a temporary copy, removed at once; a password-protected archive shows icons until its password was typed, e.g. for F3, and compressed tar and solid 7z archives are slower, as each picture reads the archive from its start), not on servers, and each panel remembers its view at the next start. Configuration → Options → Display → **Thumbnail size** sets the picture's side (64 to 256 pt, or six times the file list font, the default).
- **Options** is split into pages as TC's Configuration is: Layout, Display, Fonts, Colors, Right-click menu, Editor, Audio, Search and Storage. Click a page on the left, or turn pages with **Ctrl+Tab** / **Ctrl+Shift+Tab** (also **Ctrl+PgDn** / **Ctrl+PgUp**); while fxfm runs, Options opens again on the last page shown.
- **Help → Statistics…**: memory and CPU of fxfm, refreshed every second, the search index (entries, size on disk), the operations and how long fxfm has run. CPU 100 % is one core fully busy, as in Activity Monitor. On macOS memory is the physical footprint (Activity Monitor's figure), on Linux the resident set.
- **Panel widths**: drag the bar between the two panels to give one more room (from 10/90 to 90/10, as in TC); a double click on it returns to 50/50, and a right click offers 20/80 to 80/20 in steps of ten. The split is kept for the next start.
- **Dark mode**: the menus, dialogs and window chrome follow the macOS appearance (light or dark); the panel colors are set in Configuration → Options → Colors.
- **Icons**: Configuration → Options → Display → *Icons* chooses the row icons: *Finder* uses the icons macOS shows in Finder — the folder icon, each file type's icon and an application's own icon — with the special folders (Desktop, Documents, Downloads, Applications, Library, the home folder…) in their own Finder icons and, under *Folder icon*, a choice of macOS's own folder icons for the other folders (Smart, Burn, Group, System, Library, Developer… and one-color sidebar glyphs drawn in the panel's font color; they are read from the Mac, not shipped with fxfm); *Classic* (default) fxfm's own drawn icons with yellow folders (TC style), *Outline* the same shapes as plain lines in the panel's font color, and *Emoji* the older emoji icons.
- **What the window shows**: Configuration → Options → Layout turns on or off the command line, the function key bar, the drive button bar, each panel’s header (drive dropdown, free space, path), the sort tabs and each panel’s status line. By default only the headers and status lines are on (the drive dropdown and Alt+F1 / Alt+F2 stay). With all of them off only the file lists are left; Alt+F1 / Alt+F2 then opens the drive menu at the panel's corner, and quick search still shows its box while typing.
- **Trash (F8)**: fxfm moves items to the Trash via `NSFileManager`, not via Finder. It is faster and does not need Automation permission, but Finder's "Put Back" does not work for items deleted by fxfm. A network share (SMB, AFP, NFS, WebDAV) has no Trash: F8 there deletes permanently, and the question says so before anything happens (in a search results list it counts the items on a share).
- **PDF in the F3 viewer**: on macOS fxfm draws the pages itself, with an "Open in Quick Look" button always visible: one under the other, the window's width (at most 1400 points), each drawn as it scrolls into view and dropped again when it is two pages away, so a long PDF does not fill the memory; the status line shows the page count, and Up/Down, PageUp/PageDown, Space, Home and End scroll. On Linux the viewer shows only that button (GNOME's previewer, or the default application).
- **Full Disk Access**: for some folders (Mail, Messages, Safari…) you need to enable fxfm in System Settings → Privacy & Security → Full Disk Access. fxfm explains this the first time it hits a denial.
- **Keys macOS takes**: Control+arrows (Mission Control, Spaces) and Control+Space (input source) are intercepted by macOS before fxfm. The keyboard-navigation shortcuts Control+F1–F8 (Ctrl+F2: focus the menu bar) are on by default too: turn them off under System Settings → Keyboard → Keyboard Shortcuts → Keyboard to use TC's Ctrl+F2 (Full) and the sort keys Ctrl+F3–F7. Without changing that, use Ctrl+Alt+F2 (Full) and Ctrl+Alt+F3–F7 (sort), which work as they are. Configuration → Keyboard warns if a binding lands on such keys with the Alt/Ctrl keys in use and offers to open System Settings → Keyboard → Keyboard Shortcuts.
- With the default keys Command is not used for TC commands; the exceptions are Cmd+Q and Cmd+C/V/X/A in text fields. See "Alt and Ctrl keys" for Command as Alt or Ctrl.

## Default keys

The table is generated from the command registry (`COMMANDS` in `crates/core/src/keymap.rs`); the test `manual_key_table_matches_commands` fails if it goes stale and prints the new one. Keys are changed in Configuration → Keyboard ("Reset to TC defaults" restores these). The table is in TC terms: Alt and Ctrl are the Mac keys chosen for them (by default Option and Control). When fxfm gains a command, its default keys are added to an existing `keymap.json` once at startup, unless another command already uses them (`keymapCommands` in `settings.json` records which commands the keymap has seen, so a key you removed is not added back).

<!-- keys:start -->
| Menu | Command | Keys |
|---|---|---|
| Files | View | `F3` |
| Files | Edit | `F4` |
| Files | Edit new file | `Shift+F4` |
| Files | Copy | `F5` |
| Files | Move | `F6` |
| Files | Pack files… | `Alt+F5` |
| Files | Rename | `F2`, `Shift+F6` |
| Files | New folder | `F7` |
| Files | Delete | `F8`, `Delete` |
| Files | Delete permanently | `Shift+F8`, `Shift+Delete` |
| Files | Exit | `Alt+F4` |
| Mark | Mark/unmark | `Space`, `Insert` |
| Mark | Select group | `NumAdd`, `Ctrl+=` |
| Mark | Unselect group | `NumSubtract`, `Ctrl+-` |
| Mark | Invert selection | `NumMultiply`, `Ctrl+8` |
| Mark | Select all | `Ctrl+A` |
| Mark | Copy names to clipboard | — |
| Mark | Copy names with path to clipboard | — |
| Mark | Copy network path (Windows / Mac)… | — |
| Commands | Switch panel | `Tab` |
| Commands | Command browser… | — |
| Commands | Open new folder tab | `Ctrl+T` |
| Commands | Close folder tab | `Ctrl+W` |
| Commands | Next folder tab | `Ctrl+Tab` |
| Commands | Previous folder tab | `Ctrl+Shift+Tab` |
| Commands | Directory hotlist | `Ctrl+D` |
| Commands | Parent directory | `Backspace`, `Ctrl+PageUp` |
| Commands | Open directory/archive | `Ctrl+PageDown` |
| Commands | Root directory | `Ctrl+\` |
| Commands | Swap panels | `Ctrl+U` |
| Commands | Target = Source | — |
| Commands | Search | `Alt+F7` |
| Commands | Feed search results to listbox | — |
| Commands | Quick filter | `Ctrl+S` |
| Commands | Back | `Alt+Left` |
| Commands | Forward | `Alt+Right` |
| Commands | Folder history | `Alt+Down` |
| Commands | Synchronize dirs… | — |
| Commands | Branch view | `Ctrl+B` |
| Commands | Background operations… | — |
| Files | Multi-rename… | `Ctrl+M` |
| Files | Context menu | `Shift+F10` |
| Files | Cut to clipboard | `Ctrl+X` |
| Files | Copy to clipboard | `Ctrl+C` |
| Files | Paste from clipboard | `Ctrl+V` |
| Files | Undo | `Ctrl+Z` |
| Files | Change attributes… | — |
| Net | Connect to server | `Ctrl+F` |
| Net | Disconnect | `Ctrl+Shift+F` |
| Show | Left drive | `Alt+F1` |
| Show | Right drive | `Alt+F2` |
| Show | Refresh | `Ctrl+R` |
| Show | Show hidden files | `F1`, `Ctrl+H` |
| Show | Full (columns) | `Ctrl+F2`, `Ctrl+Alt+F2` |
| Show | Thumbnails | `Ctrl+Shift+F1` |
| Show | Sort by name | `Ctrl+F3`, `Ctrl+Alt+F3` |
| Show | Sort by extension | `Ctrl+F4`, `Ctrl+Alt+F4` |
| Show | Sort by date/time | `Ctrl+F5`, `Ctrl+Alt+F5` |
| Show | Sort by size | `Ctrl+F6`, `Ctrl+Alt+F6` |
| Show | Unsorted | `Ctrl+F7`, `Ctrl+Alt+F7` |
| Show | Reverse order | — |
| Commands | Command line | `Ctrl+Enter` |
| Configuration | Keyboard… | — |
| Configuration | Options… | — |
| Help | Keyboard shortcuts | — |
| Help | Statistics… | — |
<!-- keys:end -->

Fixed keys in a panel (not remappable): Up/Down, PageUp/PageDown, Home/End, **Left = first visible row in the window**, **Right = last visible row in the window**; if the cursor is already there, the next press moves by a whole window (the first row of the previous window, or the last row of the next one), Enter.
