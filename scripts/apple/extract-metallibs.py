#!/usr/bin/env python3
"""Extract bounded embedded MTLB records for an independent compiler reproducer.

Layout: the 88-byte Metal library header parsed by pinned Indium AIR::Library.
No shader payloads are committed or published by the workflow.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct


def libraries(data):
    seen = set()
    start = 0
    while True:
        start = data.find(b'MTLB', start)
        if start < 0:
            return
        offset = start
        start += 4
        if len(data) - offset < 88:
            continue
        size = struct.unpack_from('<Q', data, offset + 16)[0]
        if not 88 <= size <= len(data) - offset:
            continue
        sections = [struct.unpack_from('<QQ', data, offset + field)
                    for field in (24, 40, 56, 72)]
        if any(begin < 88 or begin > size or length > size - begin
               for begin, length in sections):
            continue
        if sections[0][1] < 4 or not sections[3][1]:
            continue
        blob = data[offset:offset + size]
        digest = hashlib.sha256(blob).hexdigest()
        if digest in seen:
            continue
        if len(seen) >= 128:
            raise ValueError('too many embedded libraries')
        seen.add(digest)
        yield offset, digest, blob


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('directory', type=Path)
    parser.add_argument('manifest', type=Path)
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    records = []
    for offset, digest, blob in libraries(args.binary.read_bytes()):
        name = digest + '.metallib'
        (args.directory / name).write_bytes(blob)
        records.append({'file': name, 'offset': offset, 'sha256': digest, 'bytes': len(blob)})
    if not records:
        raise SystemExit('No bounded embedded Metal libraries found')
    args.manifest.write_text(json.dumps(records, indent=2) + '\n')
    print(f'Extracted {len(records)} unique bounded Metal libraries')
