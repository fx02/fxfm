#!/bin/sh
# Runs in the fxfm arm64 build container: build both prototypes and start each under Xvfb.
set -e
export DEBIAN_FRONTEND=noninteractive CARGO_TARGET_DIR=/src/target/spikes-linux
apt-get update -qq >/dev/null
apt-get install -y -qq xvfb libxkbcommon-dev libxkbcommon-x11-0 libfontconfig1-dev libfreetype6-dev \
  libwayland-dev libx11-xcb1 libxcursor1 libxrandr2 libxi6 libgl1-mesa-dri libegl1 libgl1 \
  mesa-vulkan-drivers fonts-dejavu-core >/dev/null
cd /src/spikes/slint-panels && cargo build --release -q 2>&1 | grep -E "^error" -A8 || true
cd /src/spikes/egui-panels && cargo build --release -q 2>&1 | grep -E "^error" -A8 || true
Xvfb :9 -screen 0 1600x1000x24 >/dev/null 2>&1 &
sleep 1
export DISPLAY=:9
run() { label=$1; shift; ( env "$@" SPIKE_AUTOSCROLL=1 timeout 6 /src/target/spikes-linux/release/$bin 2>&1 || true ) | grep -E "spike:|rror|panic" | head -3 | sed "s/^/$label: /"; }
bin=slint-panels; run slint-software SLINT_BACKEND=winit-software; run slint-skia-software SLINT_BACKEND=winit-skia-software; run slint-femtovg SLINT_BACKEND=winit-femtovg
bin=egui-panels; run egui-glow X=1
