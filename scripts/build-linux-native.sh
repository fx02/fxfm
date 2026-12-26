#!/bin/bash
# Debian packages of the native (Slint) fxfm for arm64 and amd64, in the same containers as
# scripts/build-linux.sh (scripts/linux/native-deb.sh does the packing). Packages land in
# target/linux/ as fxfm_<version>_<arch>.deb and replace an installed Tauri package.
#
#   scripts/build-linux-native.sh          # both architectures
#   scripts/build-linux-native.sh arm64    # one
#   scripts/build-linux.sh smoke arm64     # install + start it in a clean Debian 12
set -euo pipefail
cd "$(dirname "$0")/.."
ARCHS=("${@:-arm64 amd64}")
# shellcheck disable=SC2206
[ $# -eq 0 ] && ARCHS=(arm64 amd64)
for arch in "${ARCHS[@]}"; do
  scripts/build-linux.sh "$arch" -- sh scripts/linux/native-deb.sh
done
