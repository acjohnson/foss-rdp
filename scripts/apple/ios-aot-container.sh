#!/usr/bin/env bash
# Disposable hosted Linux runner; coherent Darling dependencies, no shader shims.
set -Eeuo pipefail
trap 'echo "::error::iOS AOT container failed at line $LINENO (exit $?)"' ERR
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y sudo gh ca-certificates curl unzip git file python3 clang lld llvm zip
output="$PWD/ios-aot-results"
DARLING_INSTALL_TOOLS=0 bash scripts/apple/install-darling.sh /tmp/darling-install gui nightly
unset GH_TOKEN GITHUB_TOKEN
useradd --create-home --uid 1001 darling-builder
chown -R darling-builder:darling-builder "$output"
runuser -u darling-builder -- bash scripts/apple/build-ios-aot.sh "$output"
python3 scripts/apple/audit-ios-aot.py "$output"

export LLVM_BIN="$(llvm-config --bindir)"
export IOS_SDKROOT="$output/sdk/iPhoneOS16.5.sdk"
bash scripts/apple/assemble-ios.sh "$output"
python3 scripts/apple/audit-ios-app.py "$output/Payload/foss_rdp_client.app" "$output/app-audit.json"
(cd "$output" && zip -qry foss-rdp-flutter-ios-unsigned.ipa Payload)
mkdir "$output/roundtrip"
unzip -q "$output/foss-rdp-flutter-ios-unsigned.ipa" -d "$output/roundtrip"
python3 scripts/apple/audit-ios-app.py "$output/roundtrip/Payload/foss_rdp_client.app" "$output/archive-audit.json"
sha256sum "$output/foss-rdp-flutter-ios-unsigned.ipa" > "$output/archive.sha256"
