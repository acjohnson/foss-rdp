#!/usr/bin/env bash
# Disposable hosted Linux runner; coherent Darling dependencies, no shader shims.
set -Eeuo pipefail
trap 'echo "::error::iOS AOT container failed at line $LINENO (exit $?)"' ERR
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y sudo gh ca-certificates curl unzip git file python3
output="$PWD/ios-aot-results"
DARLING_INSTALL_TOOLS=0 bash scripts/apple/install-darling.sh /tmp/darling-install gui nightly
unset GH_TOKEN GITHUB_TOKEN
useradd --create-home --uid 1001 darling-builder
chown -R darling-builder:darling-builder "$output"
runuser -u darling-builder -- bash scripts/apple/build-ios-aot.sh "$output"
python3 scripts/apple/audit-ios-aot.py "$output"
