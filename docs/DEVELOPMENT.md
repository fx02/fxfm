# fxfm development

Building and testing fxfm.

## Code layout

- `crates/core` (`fxfm-core`): file system, archives, servers, search index, viewer, settings;
  no UI, no threads of its own beyond what an operation needs.
- `crates/backend` (`fxfm-backend`): what a UI shell needs besides drawing: the application
  state, operations with their questions and progress, search service, folder and volume
  watching, servers and passwords, audio output, icons, clipboard. `api.rs` holds the commands
  the UI calls as plain functions on `AppState`; events reach the UI through the shell's
  `host::Host`.
- `crates/ui-model` (`fxfm-ui-model`): the UI logic without a toolkit (sorting, keys,
  locations, dialogs' rules, one panel's state in `panel.rs`), tested headless.
- `crates/native` (`fxfm-native`): the native Slint shell that replaces the webview (feature
  parity reached; packaged by `scripts/build-macos-native.sh` and `scripts/build-linux-native.sh`;
  GitHub releases ship it from 0.1.42 on; the Tauri shell below is kept in the tree until
  it is removed, see `docs/superpowers/specs/2026-12-04-rust-native-ui-design.md`).
  Run it with `cargo run -p fxfm-native --release`; it uses the same data folder as fxfm, so
  do not run both at once (the last one to quit writes the session).
- `src-tauri` (`fxfm`): the Tauri shell: windows, menu, drag and drop out of the webview, and
  `commands.rs`, thin `#[tauri::command]` wrappers that run backend calls off the UI thread.
- `ui/`: the webview UI (vanilla JS).

## Build

You need Rust (the toolchain from `rust-toolchain.toml`, with the `aarch64-apple-darwin` and `x86_64-apple-darwin` targets) and `tauri-cli` 2 (`cargo install tauri-cli --version "^2"`).

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo tauri build --target universal-apple-darwin
```

Output (universal, runs on Apple Silicon and Intel Macs):

- app: `target/universal-apple-darwin/release/bundle/macos/fxfm.app`
- disk image: `target/universal-apple-darwin/release/bundle/dmg/fxfm_<version>_universal.dmg`

If the `.dmg` step crashes with "Finder is busy" (locked screen, SSH), run the build with `CI=true`: this skips Finder's DMG layout customization.

A plain `cargo tauri build` signs the app ad hoc (`signingIdentity` is `-` in `tauri.conf.json`). `scripts/build-macos.sh` builds with the maintainer's stable local identity "fxfm local signing" instead (kept in `~/.fxfm-signing/`, not in the repo): it unlocks that keychain, sets `APPLE_SIGNING_IDENTITY`, runs the universal build and verifies the signature and architectures. With a stable identity macOS remembers the granted folder access between builds; with an ad hoc signature it asks again after each rebuild.

`scripts/build-macos-native.sh` packages the native (Slint) build the same way: it builds `fxfm-native` for both architectures, joins them with `lipo` into `target/native-macos/fxfm.app` (same name, identifier `hr.pvt.fxfm` and signing identity as the Tauri app, so it replaces it and keeps the folder grants), signs it with the hardened runtime and writes `fxfm-native_<version>_universal.dmg` next to it.

`scripts/build-linux-native.sh [arm64|amd64]` packages the native build for Linux in the same containers as `scripts/build-linux.sh` (`scripts/linux/native-deb.sh` does the packing): `target/linux/fxfm_<version>_<arch>.deb` with the Tauri package's name, binary (`/usr/bin/fxfm`), desktop file and icons, so it replaces it. Depends come from `dpkg-shlibdeps` plus the libraries winit loads at run time (X11, Wayland, xkbcommon). The native shell runs no GTK main loop, so it initialises GTK and handles GLib's events every 20 ms (`fxfm_backend::gtkloop`) for the backend's icons, clipboard, SMB mounts and Open with. `scripts/build-linux.sh smoke arm64` starts the package in a clean Debian 12; the amd64 smoke test does not run on Apple silicon (Rosetta stops the emulated container).

Check: `lipo -archs target/universal-apple-darwin/release/bundle/macos/fxfm.app/Contents/MacOS/fxfm` prints `x86_64 arm64`.

Tests: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `node --test ui/`.


## Linux packages

`scripts/build-linux.sh` builds the Debian packages in Docker (Rancher Desktop on the Mac):

```sh
scripts/build-linux.sh                 # arm64 and amd64 → target/linux/*.deb
scripts/build-linux.sh arm64           # one architecture
scripts/build-linux.sh arm64 -- cargo test --workspace   # any command in the build container
scripts/build-linux.sh smoke arm64     # install the .deb in a clean Debian, start it on Xvfb, screenshot
```

- `scripts/linux/Dockerfile`: Ubuntu 22.04 with WebKitGTK 4.1, the toolchain from
  `rust-toolchain.toml` and the Tauri CLI (arm64, native on Apple silicon). Built against
  glibc 2.35, the packages run on Ubuntu 22.04+, Pop!_OS 22.04+, Mint 21+ and Debian 12+.
- `scripts/linux/Dockerfile.cross-amd64`: amd64 is cross-compiled in an arm64 container with
  Ubuntu's multiarch amd64 libraries. Emulated x86 rustc crashes under QEMU, and Rosetta did
  not work with Rancher's kernel. Four -dev packages that pull gobject-introspection:amd64 are
  unpacked instead of installed.
- **Certificates:** the script passes the certificates the Mac trusts to the container
  (a temporary file, never in the repository or the image), so downloads work behind a
  TLS-inspecting network.
- **Caches:** the cargo registry and the target dirs are Docker volumes per architecture, so
  the macOS build in `target/` is untouched.
