#!/usr/bin/env python3
"""Change only equal-length LC_ID_DYLIB strings, preserving all other bytes.

Experimental unsigned Darling libraries only. Existing code signatures become
invalid; this is NOT a signing tool and must not be used for release artifacts.
LLVM install-name-tool currently rejects the upstream LC_SEGMENT_SPLIT_INFO.
"""
import argparse
from pathlib import Path
import struct


def rename(data, old, new):
    old, new = old.encode(), new.encode()
    if len(old) != len(new) or b'\0' in old + new or not old:
        raise ValueError('nonempty, equal-length, NUL-free IDs required')
    result = bytearray(data)
    def patch_slice(start, length):
        end = start + length
        if start < 0 or end > len(data) or length < 28:
            raise ValueError('invalid slice bounds')
        magic = data[start:start + 4]
        if magic not in (b'\xcf\xfa\xed\xfe', b'\xce\xfa\xed\xfe'):
            raise ValueError('unsupported Mach-O slice')
        header = 32 if magic == b'\xcf\xfa\xed\xfe' else 28
        if length < header:
            raise ValueError('truncated Mach-O header')
        filetype, count, command_bytes = struct.unpack_from('<III', data, start + 12)
        if filetype != 6 or header + command_bytes > length:
            raise ValueError('not a dylib or invalid commands')
        pos = start + header
        commands_end = pos + command_bytes
        found = 0
        for _ in range(count):
            if pos + 8 > commands_end:
                raise ValueError('missing load command')
            command, size = struct.unpack_from('<II', data, pos)
            if size < 8 or pos + size > commands_end:
                raise ValueError('invalid command size')
            if command == 0xd:
                if size < 24:
                    raise ValueError('short dylib ID command')
                name_offset = struct.unpack_from('<I', data, pos + 8)[0]
                if not 24 <= name_offset < size:
                    raise ValueError('invalid dylib name offset')
                name_start = pos + name_offset
                if data[name_start:pos + size].split(b'\0', 1)[0] != old or name_start + len(old) >= pos + size:
                    raise ValueError('unexpected dylib ID')
                result[name_start:name_start + len(old)] = new
                found += 1
            pos += size
        if found != 1 or pos != commands_end:
            raise ValueError('expected exactly one dylib ID and complete commands')
    if data[:4] in (b'\xca\xfe\xba\xbe', b'\xca\xfe\xba\xbf'):
        if len(data) < 8:
            raise ValueError('truncated fat header')
        count = struct.unpack_from('>I', data, 4)[0]
        wide = data[:4] == b'\xca\xfe\xba\xbf'
        entry_size = 32 if wide else 20
        table_end = 8 + count * entry_size
        if not 1 <= count <= 64 or table_end > len(data):
            raise ValueError('invalid fat architecture table')
        ranges = []
        for index in range(count):
            entry = 8 + index * entry_size
            start, length = struct.unpack_from('>QQ' if wide else '>II', data, entry + 8)
            if start < table_end or any(start < b and start + length > a for a, b in ranges):
                raise ValueError('overlapping fat slices/table')
            ranges.append((start, start + length))
            patch_slice(start, length)
    else:
        patch_slice(0, len(data))
    return bytes(result)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path)
    parser.add_argument('old')
    parser.add_argument('new')
    args = parser.parse_args()
    args.file.write_bytes(rename(args.file.read_bytes(), args.old, args.new))
