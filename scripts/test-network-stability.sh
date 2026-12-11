#!/usr/bin/env bash
# Dedicated hosted CI only: netem is limited to loopback and removed on exit.
set -euo pipefail
cleanup() { sudo tc qdisc del dev lo root 2>/dev/null || true; }
# Refuse to replace somebody else's root qdisc configuration.
sudo tc qdisc show dev lo | grep -q '^qdisc noqueue '
trap cleanup EXIT
xvfb-run -a -s '-screen 0 1280x720x24' python3 scripts/test-stream-baseline.py \
  --duration 2 --connections 2 --stability --soak-seconds "${SOAK_SECONDS:-30}" --churn "${CHURN_CONNECTIONS:-12}" --output baseline-results/stability-clean
sudo tc qdisc add dev lo root netem delay 20ms 5ms loss 1% rate 12mbit
sudo tc qdisc show dev lo > /tmp/foss-netem-settings.txt
xvfb-run -a -s '-screen 0 1280x720x24' python3 scripts/test-stream-baseline.py \
  --duration 2 --connections 2 --stability --soak-seconds "${SOAK_SECONDS:-30}" --churn "${CHURN_CONNECTIONS:-12}" --output baseline-results/stability-impaired
cp /tmp/foss-netem-settings.txt baseline-results/stability-impaired/netem.txt
