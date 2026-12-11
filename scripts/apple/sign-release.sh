#!/usr/bin/env bash
# Ad-hoc signing only (same trust class as codesign --sign -). Not notarization.
set -euo pipefail
output="${1:?output directory}"
output="$(cd "$output" && pwd)"
tool_archive=apple-codesign-0.29.0-x86_64-unknown-linux-musl.tar.gz
base=https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign/0.29.0
mkdir -p "$output/signing-tool"
curl --fail --location --retry 2 --max-time 120 "$base/$tool_archive" -o "$output/signing-tool/$tool_archive"
curl --fail --location --retry 2 --max-time 120 "$base/$tool_archive.sha256" -o "$output/signing-tool/upstream.sha256"
expected="$(awk 'NR==1 {print $1}' "$output/signing-tool/upstream.sha256")"
[[ "$expected" =~ ^[0-9a-f]{64}$ ]]
printf '%s  %s\n' "$expected" "$output/signing-tool/$tool_archive" | sha256sum --check
sha256sum "$output/signing-tool/$tool_archive" > "$output/release-signing-tool.sha256"
printf '::notice::Pinned-version rcodesign 0.29.0 archive SHA256 %s\n' "$expected"
tar -xzf "$output/signing-tool/$tool_archive" -C "$output/signing-tool"
mapfile -t tools < <(find "$output/signing-tool" -type f -name rcodesign)
test "${#tools[@]}" -eq 1
tool="${tools[0]}"
"$tool" sign "$output/foss_rdp_client.app" > "$output/release-signing.log" 2>&1 || {
  cat "$output/release-signing.log"; exit 1;
}
# rcodesign verify itself warns of misleading results. Do not pass off its output
# as Apple's codesign/Gatekeeper validation; independently audit code-page hashes.
