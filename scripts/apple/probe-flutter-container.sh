#!/usr/bin/env bash
# Disposable Linux research container ONLY; nested Darling needs privileged
# namespace/mount operations. Never run against a persistent/shared host.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y sudo gh ca-certificates curl unzip git clang lld llvm \
  xvfb xauth dbus-x11 libgl1-mesa-dri mesa-vulkan-drivers file
mkdir -p experiment-results
cat /etc/os-release | tee experiment-results/container-os.txt
DARLING_INSTALL_TOOLS=0 bash scripts/apple/install-darling.sh /tmp/darling-install gui nightly
# Do not expose the download token to guest runtime/engine execution.
unset GH_TOKEN GITHUB_TOKEN
export LLVM_BIN="$(llvm-config --bindir)"
bash scripts/apple/extend-metal.sh "$PWD/experiment-results"
bash scripts/apple/extend-mps.sh "$PWD/experiment-results"
# Darling runs as an unprivileged user inside the disposable container.
useradd --create-home --uid 1001 darling-runner
chown -R darling-runner:darling-runner experiment-results
runuser -u darling-runner -- git config --global --add safe.directory "$FLUTTER_ROOT"
runuser -u darling-runner -- env "FLUTTER_ROOT=$FLUTTER_ROOT" "LLVM_BIN=$LLVM_BIN" \
  "FOSS_FLUTTER_APP_PROBE=${FOSS_FLUTTER_APP_PROBE:-0}" \
  "FOSS_FLUTTER_RENDERER=${FOSS_FLUTTER_RENDERER:-impeller}" \
  "PATH=$FLUTTER_ROOT/bin:$PATH" dbus-run-session -- xvfb-run -a \
  bash scripts/apple/probe-flutter-guest.sh "$PWD/experiment-results"
