#!/usr/bin/env bash
# Disposable hosted runner only. Coherent GUI dependencies, no shader overlays.
set -Eeuo pipefail
trap 'echo "::error::Release container failed at line $LINENO (exit $?)"' ERR
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y sudo gh ca-certificates curl unzip git clang lld llvm file zip
output="$PWD/experiment-results"
DARLING_INSTALL_TOOLS=0 bash -x scripts/apple/install-darling.sh /tmp/darling-install gui nightly
unset GH_TOKEN GITHUB_TOKEN
export LLVM_BIN="$(llvm-config --bindir)"
useradd --create-home --uid 1001 darling-builder
chown -R darling-builder:darling-builder "$output"
runuser -u darling-builder -- bash scripts/apple/build-release-snapshot.sh "$output"
bash scripts/apple/assemble-release.sh "$output"

bash scripts/apple/sign-release.sh "$output"
python3 scripts/apple/audit-release-bundle.py "$output/foss_rdp_client.app" "$output/release-bundle-audit.json"
(cd "$output" && zip -qry foss-rdp-flutter-macos-arm64.zip foss_rdp_client.app)
mkdir "$output/archive-roundtrip"
unzip -q "$output/foss-rdp-flutter-macos-arm64.zip" -d "$output/archive-roundtrip"
python3 scripts/apple/audit-release-bundle.py "$output/archive-roundtrip/foss_rdp_client.app" "$output/release-archive-audit.json"
sha256sum "$output/foss-rdp-flutter-macos-arm64.zip" > "$output/release-archive.sha256"
printf '::notice::Real ARM64 production-entrypoint AOT app, Rust FFI, ad-hoc signing and ZIP round-trip static audits passed on Linux. ARM runtime/rendering/Gatekeeper untested.\n'
