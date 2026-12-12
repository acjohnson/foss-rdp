#!/usr/bin/env python3
"""Static linked iOS app audit. Not signing, installability or runtime certification."""
import argparse
import importlib.util
import json
from pathlib import Path
import plistlib
import re
import struct

spec = importlib.util.spec_from_file_location('ios_aot', Path(__file__).with_name('audit-ios-aot.py'))
aot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(aot)


def binary(data, expected_kind):
    # Reuse the strict platform/bounds gate, allowing MH_EXECUTE for the runner.
    if len(data) < 32 or struct.unpack_from('<I', data, 12)[0] != expected_kind:
        raise ValueError('incorrect executable/dylib type')
    probe = bytearray(data)
    struct.pack_into('<I', probe, 12, 6)
    result = aot.audit_binary(probe)
    result['filetype'] = 'MH_EXECUTE' if expected_kind == 2 else 'MH_DYLIB'
    count = struct.unpack_from('<I', data, 16)[0]
    pos, dependencies, rpaths, exports = 32, [], [], set()
    for _ in range(count):
        command, size = struct.unpack_from('<2I', data, pos)
        if command in (0xc, 0x80000018, 0x8000001f, 0x80000023, 0x8000001c):
            offset = struct.unpack_from('<I', data, pos + 8)[0] if size >= 12 else size
            if offset < 12 or offset >= size:
                raise ValueError('invalid load-command string')
            value = data[pos + offset:pos + size]
            if b'\0' not in value:
                raise ValueError('unterminated load-command string')
            text = value.split(b'\0', 1)[0].decode()
            (rpaths if command == 0x8000001c else dependencies).append(text)
        if command == 2:  # LC_SYMTAB: independently check actual executable exports.
            if size < 24:
                raise ValueError('short symbol table command')
            symbols, length, strings, string_size = struct.unpack_from('<4I', data, pos + 8)
            if symbols + length * 16 > len(data) or strings + string_size > len(data):
                raise ValueError('truncated symbol table')
            table = data[strings:strings + string_size]
            for index in range(length):
                name, kind = struct.unpack_from('<IB', data, symbols + index * 16)
                if kind & 0xe0 or not kind & 1 or kind & 0xe != 0xe:
                    continue
                if name >= len(table) or b'\0' not in table[name:]:
                    raise ValueError('invalid symbol name')
                exports.add(table[name:].split(b'\0', 1)[0].decode())
        pos += size
    bundled = {'@rpath/Flutter.framework/Flutter', '@rpath/App.framework/App'}
    for dependency in dependencies:
        if '..' in dependency.split('/') or not (dependency in bundled or
                dependency.startswith('/System/Library/Frameworks/') or dependency.startswith('/usr/lib/')):
            raise ValueError('unbundled/non-system dependency: ' + dependency)
    for rpath in rpaths:
        if rpath not in ('@executable_path/Frameworks', '@loader_path/Frameworks'):
            raise ValueError('unsafe/developer rpath: ' + rpath)
    result.update(dependencies=dependencies, rpaths=rpaths)
    return result, exports


def audit(app, header):
    app = Path(app)
    for path in app.rglob('*'):
        if path.is_symlink():
            raise ValueError('unexpected symlink in flat iOS bundle')
        if path.suffix in ('.a', '.o', '.dill', '.h') or path.name in ('kernel_blob.bin', 'gen_snapshot_arm64', 'embedded.mobileprovision'):
            raise ValueError('build/debug/provisioning artifact in unsigned app: ' + str(path))
    info = plistlib.loads((app / 'Info.plist').read_bytes())
    if (info.get('CFBundleExecutable') != 'foss_rdp_client' or info.get('CFBundlePackageType') != 'APPL'
            or info.get('MinimumOSVersion') != '17.0' or info.get('UIDeviceFamily') != [1, 2]
            or info.get('CFBundleSupportedPlatforms') != ['iPhoneOS'] or not info.get('NSLocalNetworkUsageDescription')):
        raise ValueError('incorrect device app metadata')
    main, exports = binary((app / 'foss_rdp_client').read_bytes(), 2)
    expected = {'_' + name for name in re.findall(r'\b(frdp_\w+)\s*\(', Path(header).read_text())}
    if not expected or not expected <= exports:
        raise ValueError('missing public FFI exports: ' + ','.join(sorted(expected - exports)))
    if '@rpath/Flutter.framework/Flutter' not in main['dependencies'] or '@executable_path/Frameworks' not in main['rpaths']:
        raise ValueError('runner missing Flutter dependency/rpath')
    frameworks = {}
    for name in ('Flutter', 'App'):
        framework = app / 'Frameworks' / (name + '.framework')
        metadata = plistlib.loads((framework / 'Info.plist').read_bytes())
        if metadata.get('CFBundleExecutable') != name or metadata.get('CFBundlePackageType') != 'FMWK':
            raise ValueError('incorrect framework metadata')
        frameworks[name], _ = binary((framework / name).read_bytes(), 6)
    for resource in ('Frameworks/App.framework/flutter_assets/AssetManifest.bin', 'LICENSE',
                     'BUILD-VALIDATION.md', 'AppIcon60x60@2x.png', 'AppIcon60x60@3x.png'):
        if not (app / resource).is_file() or not (app / resource).stat().st_size:
            raise ValueError('missing app resource: ' + resource)
    return {'runner': main, 'frameworks': frameworks, 'public_ffi_exports': len(expected),
            'scope': 'linked device app; static audit only; unsigned/unprovisioned; device runtime untested'}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('app', type=Path)
    parser.add_argument('report', type=Path)
    args = parser.parse_args()
    result = audit(args.app, Path('crates/ffi/include/foss_rdp.h'))
    args.report.write_text(json.dumps(result, indent=2) + '\n')
    print('::notice::Linked iOS app static audit passed ' + json.dumps(result))
