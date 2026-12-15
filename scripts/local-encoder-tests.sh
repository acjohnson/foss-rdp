#!/usr/bin/env bash
# Match the qualification order: each report selects the live candidate.
set -euo pipefail
cargo build --locked --release -p foss-rdp-server --example encoder_tuning_audit
for probe in byte-budget tuning parallelism frame-skip; do
    out="encoder-$probe-results"
    mkdir -p "$out"
    options=()
    if [[ "$probe" != tuning ]]; then options+=("--$probe"); fi
    target/release/examples/encoder_tuning_audit "$out/matrix.json" "${options[@]}" 2>&1 | tee "$out/audit.log"
    if [[ "$probe" == byte-budget ]]; then
        target/release/examples/encoder_tuning_audit "$out/matrix-short.json" --byte-budget-short 2>&1 | tee "$out/audit-short.log"
    fi
    python3 "scripts/encoder-$probe-report.py" "$out"
    python3 "scripts/test-encoder-$probe-live.py"
done
