#!/usr/bin/env python3
"""Reject wrong-architecture/platform members of experimental Darwin archives.

Static object validation is NOT an executable link, launch, or release test.
"""
import argparse
import json
from pathlib import Path
import struct


def audit(data, expected_platform):
    if not data.startswith(b'!<arch>\n'):
        raise ValueError('not a regular ar archive')
    offset = 8
    objects = 0
    platforms = set()
    while offset < len(data):
        header = data[offset:offset + 60]
        if len(header) != 60 or header[58:] != b'`\n':
            raise ValueError('truncated/invalid archive header')
        length = int(header[48:58].strip())
        offset += 60
        if length < 0 or offset + length + length % 2 > len(data):
            raise ValueError('invalid archive member length or missing padding')
        member = data[offset:offset + length]
        if len(member) != length:
            raise ValueError('truncated archive member')
        name = header[:16].strip()
        if name.startswith(b'#1/'):
            name_length = int(name[3:])
            if name_length > len(member):
                raise ValueError('invalid BSD archive member name')
            name, member = member[:name_length].rstrip(b'\0'), member[name_length:]
        offset += length + length % 2
        if name.startswith((b'__.SYMDEF', b'/')):
            continue
        if len(member) < 32 or member[:4] != b'\xcf\xfa\xed\xfe':
            raise ValueError(f'non-Mach-O object: {name!r}')
        _, cpu, _, filetype, commands, command_bytes, _, _ = struct.unpack_from('<8I', member)
        if cpu != 0x100000c or filetype != 1:
            raise ValueError(f'not an ARM64 MH_OBJECT: {name!r}')
        if 32 + command_bytes > len(member):
            raise ValueError('truncated Mach-O load commands')
        pos = 32
        for _ in range(commands):
            if pos + 8 > 32 + command_bytes:
                raise ValueError('missing Mach-O load command')
            command, size = struct.unpack_from('<2I', member, pos)
            if size < 8 or pos + size > 32 + command_bytes:
                raise ValueError('invalid Mach-O load command size')
            if command == 0x32:
                if size < 24:
                    raise ValueError('short LC_BUILD_VERSION')
                platforms.add(struct.unpack_from('<I', member, pos + 8)[0])
            elif command in (0x24, 0x25):
                platforms.add(1 if command == 0x24 else 2)
            pos += size
        objects += 1
    if objects == 0 or platforms != {expected_platform}:
        raise ValueError(f'no objects or incorrect platform set: {sorted(platforms)}')
    return {'arm64_macho_objects': objects, 'platforms': sorted(platforms),
            'scope': 'static objects only; no executable link, runtime, or Flutter validation'}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('archive', type=Path)
    parser.add_argument('--platform', type=int, choices=(1, 2), required=True)
    args = parser.parse_args()
    print(json.dumps(audit(args.archive.read_bytes(), args.platform), indent=2))
