#!/bin/sh
# Runs in the build container (scripts/build-linux-native.sh): builds the native (Slint) fxfm
# and packs it as fxfm_<version>_<arch>.deb into /out. Same package name, binary, desktop file
# and icons as the Tauri package, so it replaces it; Depends come from dpkg-shlibdeps.
set -eu
cargo build --release -p fxfm-native ${TARGET:+--target "$TARGET"}
BIN=target/${TARGET:+$TARGET/}release/fxfm-native
case "${TARGET:-}" in
  x86_64-*) ARCH=amd64 ;;
  *) ARCH=$(dpkg --print-architecture) ;;
esac
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/native/Cargo.toml | head -1)
PKG=$(mktemp -d)
install -Dm755 "$BIN" "$PKG/usr/bin/fxfm"
install -Dm644 src-tauri/icons/32x32.png "$PKG/usr/share/icons/hicolor/32x32/apps/fxfm.png"
install -Dm644 src-tauri/icons/128x128.png "$PKG/usr/share/icons/hicolor/128x128/apps/fxfm.png"
install -Dm644 src-tauri/icons/128x128@2x.png "$PKG/usr/share/icons/hicolor/256x256@2/apps/fxfm.png"
mkdir -p "$PKG/usr/share/applications"
cat > "$PKG/usr/share/applications/fxfm.desktop" <<DESKTOP
[Desktop Entry]
Categories=Utility;
Comment=Total-Commander-style file manager
Exec=fxfm
StartupWMClass=fxfm
Icon=fxfm
Name=fxfm
Terminal=false
Type=Application
DESKTOP
# The shared libraries the binary links (for amd64 in the cross container: its :amd64 libs).
mkdir -p "$PKG/debian"
printf 'Source: fxfm\n' > "$PKG/debian/control"
LIBS=$(cd "$PKG" && dpkg-shlibdeps -O ${TARGET:+-l/usr/lib/x86_64-linux-gnu} usr/bin/fxfm 2>/dev/null \
  | sed -n 's/^shlibs:Depends=//p')
rm -r "$PKG/debian"
# dpkg-shlibdeps cannot read a cross-built binary everywhere: the libraries it links then.
[ -n "$LIBS" ] || LIBS="libc6 (>= 2.35), libgcc-s1, libgtk-3-0, libglib2.0-0, libfontconfig1, libfreetype6"
# Loaded at run time by winit (not in the binary's NEEDED list).
DLOPEN="libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libwayland-client0, libwayland-cursor0"
mkdir -p "$PKG/DEBIAN"
cat > "$PKG/DEBIAN/control" <<CONTROL
Package: fxfm
Version: $VERSION
Architecture: $ARCH
Installed-Size: $(du -sk "$PKG/usr" | cut -f1)
Maintainer: pvt
Section: utils
Priority: optional
Depends: libsecret-tools, libasound2 | libasound2t64, $LIBS, $DLOPEN
Recommends: gvfs-backends, smbclient, avahi-utils, fontconfig
Description: Total-Commander-style file manager
 Native (Slint) build.
CONTROL
dpkg-deb --root-owner-group --build "$PKG" "/out/fxfm_${VERSION}_${ARCH}.deb" >/dev/null
rm -rf "$PKG"
echo "built fxfm_${VERSION}_${ARCH}.deb"
dpkg-deb -f "/out/fxfm_${VERSION}_${ARCH}.deb" Depends
