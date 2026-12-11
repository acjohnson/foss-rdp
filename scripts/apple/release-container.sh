#!/usr/bin/env bash
# Disposable hosted runner only. No GUI compatibility additions are installed.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y sudo gh ca-certificates curl unzip git clang lld llvm file
output="$PWD/experiment-results"
DARLING_INSTALL_TOOLS=0 bash scripts/apple/install-darling.sh /tmp/darling-install cli nightly
unset GH_TOKEN GITHUB_TOKEN
export LLVM_BIN="$(llvm-config --bindir)"
useradd --create-home --uid 1001 darling-builder
chown -R darling-builder:darling-builder "$output"
runuser -u darling-builder -- bash scripts/apple/build-release-snapshot.sh "$output"
bash scripts/apple/assemble-release.sh "$output"
