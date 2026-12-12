#!/usr/bin/env bash
# Disposable Linux x86_64 runner only. Actual Darwin binaries, not ELF substitutes.
set -Eeuo pipefail
trap 'echo "::error::macOS native acceptance failed at line $LINENO"' ERR
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y sudo gh ca-certificates curl unzip git file python3 clang lld llvm dbus-x11 \
  xvfb xauth x11-xserver-utils xdotool imagemagick libgl1-mesa-dri mesa-vulkan-drivers libvulkan1 vulkan-tools \
  libpipewire-0.3-0 libxkbcommon0 libwayland-client0 pipewire wireplumber sway swaybg \
  xdg-desktop-portal xdg-desktop-portal-wlr libglib2.0-bin
DARLING_INSTALL_TOOLS=0 bash scripts/apple/install-darling.sh /tmp/darling-native gui nightly
unset GH_TOKEN GITHUB_TOKEN
vulkaninfo --summary > macos-native-results/vulkan-summary.txt 2>&1
cat macos-native-results/vulkan-summary.txt
export LLVM_BIN="$(llvm-config --bindir)"
bash scripts/apple/extend-metal.sh "$PWD/macos-native-results"
bash scripts/apple/extend-mps.sh "$PWD/macos-native-results"
useradd --create-home --uid 1001 darling-native
mkdir -p client-reconnect-results
chown -R darling-native:darling-native macos-native-results client-reconnect-results
runuser -u darling-native -- dbus-run-session -- xvfb-run -a -s '-screen 0 640x480x24 -noreset' bash scripts/apple/macos-native-guest.sh "$PWD/macos-native-results"
