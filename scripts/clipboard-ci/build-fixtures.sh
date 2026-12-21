#!/usr/bin/env bash
# Build the actual workspace test harnesses on the runner; the desktop
# containers supply only compositors and runtime libraries.
set -euo pipefail
out="${1:?fixture directory required}"
mkdir -p "$out"
cargo test --locked -p foss-rdp-core -p foss-rdp-server --lib --bins \
    --no-run --message-format=json > "$out/build.jsonl"
python3 - "$out" <<'PY'
import json
from pathlib import Path
import shutil
import sys

out = Path(sys.argv[1])
found = set()
for line in (out / 'build.jsonl').read_text().splitlines():
    value = json.loads(line)
    if value.get('reason') != 'compiler-artifact' or not value.get('profile', {}).get('test'):
        continue
    target = value.get('target', {}).get('name')
    if target in {'foss_rdp_core', 'foss-rdp-server'} and value.get('executable'):
        shutil.copy2(value['executable'], out / target)
        found.add(target)
assert found == {'foss_rdp_core', 'foss-rdp-server'}, found
PY
