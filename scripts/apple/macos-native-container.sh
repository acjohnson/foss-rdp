#!/usr/bin/env bash
# Disposable Linux x86_64 runner only. Actual Darwin binaries, not ELF substitutes.
set -Eeuo pipefail
failure() {
  python3 - "$LINENO" <<'PYFAIL'
from pathlib import Path
import sys
path=Path('macos-native-results/runtime.log')
text=path.read_text(errors='replace')[-2800:] if path.exists() else 'runtime log unavailable'
print('::error::Native runtime failure '+sys.argv[1]+': '+text.replace('%','%25').replace('\n','%0A').replace('\r','%0D'),flush=True)
PYFAIL
}
trap failure ERR
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y sudo gh ca-certificates curl unzip git file python3 clang lld llvm dbus-x11 \
  xvfb xauth x11-xserver-utils xdotool imagemagick libgl1-mesa-dri mesa-vulkan-drivers libvulkan1 vulkan-tools \
  libpipewire-0.3-0 libxkbcommon0 libwayland-client0 pipewire wireplumber sway swaybg \
  xdg-desktop-portal xdg-desktop-portal-wlr libglib2.0-bin libwayland-dev wayland-protocols pkg-config libpipewire-0.3-dev libdbus-1-dev g++ gdb
DARLING_INSTALL_TOOLS=0 bash scripts/apple/install-darling.sh /tmp/darling-native gui nightly
export LLVM_BIN="$(llvm-config --bindir)"
bash scripts/apple/extend-screen-capture.sh "$PWD/macos-native-results"
unset GH_TOKEN GITHUB_TOKEN
wayland-scanner client-header /usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml macos-native-results/xdg-shell-client.h
wayland-scanner private-code /usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml macos-native-results/xdg-shell-protocol.c
cc -Wall -Wextra -Werror -I macos-native-results scripts/apple/wayland-capture-pattern.c \
  macos-native-results/xdg-shell-protocol.c $(pkg-config --cflags --libs wayland-client) -o macos-native-results/wayland-capture-pattern
vulkaninfo --summary > macos-native-results/vulkan-summary.txt 2>&1
cat macos-native-results/vulkan-summary.txt
export LLVM_BIN="$(llvm-config --bindir)"
bash scripts/apple/extend-metal.sh "$PWD/macos-native-results"
bash scripts/apple/extend-mps.sh "$PWD/macos-native-results"
useradd --create-home --uid 1001 darling-native
mkdir -p client-reconnect-results
chown -R darling-native:darling-native macos-native-results client-reconnect-results
runuser -u darling-native -- dbus-run-session -- xvfb-run -a -s '-screen 0 640x480x24 -noreset' bash scripts/apple/macos-native-guest.sh "$PWD/macos-native-results"
