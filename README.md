# fxfm

A Total Commander-style dual-panel file manager for macOS and Linux: two panels, TC's
keys (F3–F8, Tab, Ctrl+D…) and its way of working, on local disks, inside archives
and on servers. One universal app for Apple Silicon and Intel Macs (macOS 15 or later),
and Debian packages for amd64 and arm64 (Ubuntu 22.04+, Pop!_OS 22.04+, Linux Mint 21+, Debian 12+).

![Main window: two panels, a local website project on the left and music on the right](docs/screenshots/main.png)

| F3 plays audio in place | Ctrl+F: servers |
| --- | --- |
| ![F3 plays a wav file; the player strip sits above the F-key bar](docs/screenshots/audio.png) | ![Connect to server dialog with groups and servers](docs/screenshots/servers.png) |
| **Archives open like folders** | **Fonts as in TC** |
| ![A zip file opened in the left panel like a folder](docs/screenshots/archive.png) | ![Options, Fonts: file list, main window and dialog box fonts with previews](docs/screenshots/fonts.png) |

## What it can do

- **Two panels, the TC way**: copy (F5), move (F6), new folder (F7), delete to
  the Trash (F8), rename in place (F2), mark with Space/Insert, quick search
  (Cmd+letters), a command line, a directory hotlist (Ctrl+D), the drive menu
  (Alt+F1/F2). Every key can be changed, and Option, Control or Command can play
  TC's Alt and Ctrl. Copies and moves can run **in the background** or wait in a
  **queue** while you keep working.
- **Archives as folders**: ZIP (also .jar, .apk, .whl…), 7z, TAR (also .tar.gz,
  .tar.bz2, .tar.xz, .tar.zst), single .gz/.bz2/.xz/.zst files and ISO images
  open like folders, even inside each other; copy in and out, edit, delete and
  rename inside them. Pack files into a new archive (Alt+F5), a ZIP also with a
  password.
- **Servers**: SFTP, SCP, FTP and FTPS in a panel like a local folder, and SMB
  network shares mounted as drives. Saved connections in groups, passwords in
  the macOS Keychain (or encrypted with a master password in portable mode).
  Files from a server open in your editor (F4) and go back when saved.
- **Find files** (Alt+F7) in its own window, over an index of the disk that
  stays current, or by **text inside files** in a folder; results sort by any
  column and can be copied, moved, deleted or dragged.
- **Synchronize dirs**: compare two folders (local, archive or server), see
  what differs on each side, and copy or delete in the chosen directions
  (two-way, mirror, update).
- **Undo** (Ctrl+Z) of the last move, rename, new folder or Trash delete.
- **Quick filter** (Ctrl+S), folder history (Alt+←/→), **branch view** (Ctrl+B:
  every file below a folder in one list), **multi-rename** (Ctrl+M) with a preview.
- **F3 viewer**: text, hex, images and PDF in a window of their own; audio
  (WAV, MP3, FLAC, OGG, Opus, M4A, AIFF) plays in place, with a player strip.
- **Fits into macOS**: drag & drop with Finder and other apps, Copy/Cut/Paste
  that work with Finder, Quick Look, Open with, Show in Finder, Finder's own
  icons, dark mode. A right-click menu with the common actions, and for files on
  an SMB share a Windows (`\\server\share\…`) or `smb://` path to send to others.
- **Your look**: panel colors by file type, three fonts as in TC (file list,
  main window, dialogs) from any font on the computer, with a preview and an
  *Install font file…* button for a downloaded font, icon styles, and what the
  window shows (command line, key bar, drive bar).
- **Portable**: put an `fxfm-data` folder next to the app (e.g. on a USB stick)
  and it carries its own settings and saved servers.

## Download

Builds are on the [Releases](https://github.com/fx02/fxfm/releases) page.
Installation, every feature and the full key list: [docs/MANUAL.md](docs/MANUAL.md).
