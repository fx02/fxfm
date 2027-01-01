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

You need Rust (the toolchain from `rust-toolchain.toml`, with the `aarch64-apple-darwin` and `x86_64-apple-darwin` targets).

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
scripts/build-macos-native.sh
```

`scripts/build-macos-native.sh` builds the native (Slint) shell that releases ship: `fxfm-native` for both architectures, joined with `lipo` into `target/native-macos/fxfm.app` (identifier `hr.pvt.fxfm`), signed with the hardened runtime, and `target/native-macos/fxfm-native_<version>_universal.dmg` next to it. It signs with the maintainer's stable local identity "fxfm local signing" (kept in `~/.fxfm-signing/`, not in the repo); with a stable identity macOS remembers the granted folder access between builds, with an ad hoc signature it asks again after each rebuild.

Check: `lipo -archs target/native-macos/fxfm.app/Contents/MacOS/fxfm` prints `x86_64 arm64`.

For a quick local run: `cargo run -p fxfm-native --release`.

Tests: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `node --test ui/` (the webview UI's logic, still in the tree).

### The Tauri shell (kept until removed)

`cargo tauri build --target universal-apple-darwin` (needs `tauri-cli` 2: `cargo install tauri-cli --version "^2"`) still builds the webview app into `target/universal-apple-darwin/release/bundle/`; `scripts/build-macos.sh` does the same with the stable signing identity. If its `.dmg` step crashes with "Finder is busy" (locked screen, SSH), run it with `CI=true`.

## Linux packages

`scripts/build-linux-native.sh` builds the Debian packages of the native shell in Docker (Rancher Desktop on the Mac), in the containers of `scripts/build-linux.sh`:

```sh
scripts/build-linux-native.sh          # arm64 and amd64 → target/linux/fxfm_<version>_<arch>.deb
scripts/build-linux-native.sh arm64    # one architecture
scripts/build-linux.sh arm64 -- cargo test --workspace   # any command in the build container
scripts/build-linux.sh smoke arm64     # install the .deb in a clean Debian 12, start it on Xvfb, screenshot
```

`scripts/linux/native-deb.sh` does the packing: the package keeps the Tauri package's name, binary (`/usr/bin/fxfm`), desktop file and icons, so it replaces it. Depends come from `dpkg-shlibdeps` plus the libraries winit loads at run time (X11, Wayland, xkbcommon). The native shell runs no GTK main loop, so it initialises GTK and handles GLib's events every 20 ms (`fxfm_backend::gtkloop`) for the backend's icons, clipboard, SMB mounts and Open with. The amd64 smoke test does not run on Apple silicon (Rosetta stops the emulated container). `scripts/build-linux.sh` without a command still builds the Tauri packages.

- `scripts/linux/Dockerfile`: Ubuntu 22.04 with the toolchain from `rust-toolchain.toml`
  (and WebKitGTK 4.1 and the Tauri CLI for the Tauri shell; arm64, native on Apple silicon). Built against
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
