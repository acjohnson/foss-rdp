#!/usr/bin/env python3
"""Independent device-platform gate, NOT an app/package/runtime certification."""
import argparse
import json
from pathlib import Path
import plistlib
import struct


def audit_binary(data):
    if len(data) < 32:
        raise ValueError('truncated Mach-O header')
    magic, cpu, _, kind, count, size, _, _ = struct.unpack_from('<8I', data)
    if magic != 0xfeedfacf or cpu != 0x100000c or kind != 6:
        raise ValueError('expected thin ARM64 Mach-O dylib')
    end = 32 + size
    if end > len(data):
        raise ValueError('truncated commands')
    position, platforms = 32, []
    for _ in range(count):
        if position + 8 > end:
            raise ValueError('missing command')
        command, length = struct.unpack_from('<2I', data, position)
        if length < 8 or length % 8 or position + length > end:
            raise ValueError('invalid command bounds')
        if command == 0x32:
            if length < 24:
                raise ValueError('truncated build version')
            platform, minimum = struct.unpack_from('<2I', data, position + 8)
            platforms.append(platform)
            if minimum > (17 << 16):
                raise ValueError('requires newer than iOS 17')
        elif command in (0x24, 0x25, 0x2f, 0x30):
            if length < 16:
                raise ValueError('truncated legacy version')
            platforms.append({0x24: 1, 0x25: 2, 0x2f: 3, 0x30: 4}[command])
        position += length
    if position != end or platforms != [2]:
        raise ValueError('expected exactly one iOS device platform (not macOS/simulator)')
    return {'architecture': 'arm64', 'platform': 'ios-device', 'filetype': 'MH_DYLIB'}


def audit(output):
    output = Path(output)
    candidates = []
    # The official archive also includes extension_safe/Flutter.xcframework.
    # This is a normal foreground viewer, not an app extension. Never mix slices
    # from distinct framework variants just because they share an architecture.
    manifest = output / 'engine/Flutter.xcframework/Info.plist'
    info = plistlib.loads(manifest.read_bytes())
    for library in info['AvailableLibraries']:
        if library['SupportedPlatform'] == 'ios' and not library.get('SupportedPlatformVariant'):
            if library['SupportedArchitectures'] != ['arm64']:
                raise ValueError('unexpected device engine architectures')
            identifier, path = library['LibraryIdentifier'], library['LibraryPath']
            if identifier != 'ios-arm64' or path != 'Flutter.framework':
                raise ValueError('unexpected device framework path')
            candidates.append(manifest.parent / identifier / path / 'Flutter')
    if len(candidates) != 1:
        raise ValueError('expected exactly one foreground device Flutter framework slice')
    if not (output / 'app.dill').stat().st_size or not (output / 'flutter_assets/AssetManifest.bin').stat().st_size:
        raise ValueError('missing production kernel/assets')
    if (output / 'flutter_assets/kernel_blob.bin').exists():
        raise ValueError('debug kernel in release assets')
    return {'aot': audit_binary((output / 'App.framework/App').read_bytes()),
            'engine': audit_binary(candidates[0].read_bytes()),
            'engine_revision': (output / 'engine-revision.txt').read_text().strip(),
            'scope': 'production iOS AOT and device engine only; NOT a linked app, IPA, signing or device test'}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    result = audit(args.output)
    (args.output / 'aot-audit.json').write_text(json.dumps(result, indent=2) + '\n')
    print('::notice::iOS AOT gate passed ' + json.dumps(result))
