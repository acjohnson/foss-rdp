#!/usr/bin/env python3
"""Temporary public screenshot review transport; no credentials or session data."""
import base64
from pathlib import Path
import sys
import zlib

batch = int(sys.argv[1])
chunks = []
for path in sorted(Path('screenshot-results').glob('*.png')):
    data = base64.b64encode(zlib.compress(path.read_bytes(), 9)).decode()
    chunks.extend(f'SCREENSHOT {path.name} {i // 3000:04d} {data[i:i+3000]}'
                  for i in range(0, len(data), 3000))
if len(chunks) > 60:
    raise SystemExit('Public screenshot review exceeds temporary transport budget')
for chunk in chunks[batch * 10:(batch + 1) * 10]:
    print('::notice::' + chunk)
